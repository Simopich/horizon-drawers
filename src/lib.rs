//! Simple Drawers — original pure Rust/WASM bulk storage drawer mod (`MIT`).
//!
//! Designed for Horizon Skyblock and touch/gamepad play with zero extra keybinds:
//! - 4 drawer blocks (`oak_drawer`, `spruce_drawer`, `birch_drawer`, `iron_drawer`)
//! - 3 utility/upgrade items (`drawer_key`, `capacity_upgrade`, `void_upgrade`)
//! - In-world front-face `BlockEntityRenderer` (stored item + count, dimmed when locked empty)
//! - Full `ITEMS` capability (`ResourceHandler<ItemResource>`) for hoppers, pipes, Botany Pots, and Cobble Gen
//! - Comparator output (`0..=15`) proportional to fill ratio
//! - Touch-friendly status & action GUI (`-1`, `-64`, `+All`, `Lock`, `Void`)

use mod_api::{
    AnalogOutputEvent, Block, BlockEntityPart, BlockEntityRef, BlockEntityRenderBoundingBoxEvent,
    BlockEntitySubmitEvent, BlockEntityTickEvent, BlockEntityTicksEvent, BlockEntityUpdateTagEvent,
    BlockPart, BlockState, BlockStateProperty, BlocksEvent, CapabilityOffer, ClientHost, Compound,
    Hand, HasAnalogOutputEvent, Hooks, Host, ITEMS, Identifier, InteractionResult, Item,
    ItemDisplayContext, ItemKey, ItemResource, ItemStack, ItemsEvent, LevelHost, LevelRef,
    MenuButtonEvent, ModContainer, OnDestroyedByPlayerEvent, PlayerRef, Registrar,
    RegistrationContext, ResourceHandler, Screen, ScreenClickEvent, ScreenDrawEvent, ScreenEvent,
    ScreenTooltipEvent, ServerHost, StateForPlacementEvent, Tag, Text, Transaction, UseItemOnEvent,
    UseWithoutItemEvent,
};

pub const MOD_ID: &str = "simple_drawers";

/// `(path, display_name, base_stacks, hardness, resistance)`
pub const DRAWERS: &[(&str, &str, u32, f32, f32)] = &[
    ("oak_drawer", "Oak Drawer", 32, 2.5, 3.0),
    ("spruce_drawer", "Spruce Drawer", 32, 2.5, 3.0),
    ("birch_drawer", "Birch Drawer", 32, 2.5, 3.0),
    ("iron_drawer", "Iron Drawer", 128, 4.5, 6.0),
];

pub const STACK_SIZE: u32 = 64;
pub const UPGRADE_BONUS_STACKS: u32 = 32;
pub const MAX_UPGRADES: u32 = 4;
/// Cap dropped items on break to avoid massive item-entity lag spikes.
pub const MAX_DROP_STACKS: u32 = 32;

pub const ITEM_DRAWER_KEY: &str = "simple_drawers:drawer_key";
pub const ITEM_CAPACITY_UPGRADE: &str = "simple_drawers:capacity_upgrade";
pub const ITEM_VOID_UPGRADE: &str = "simple_drawers:void_upgrade";

pub const NBT_ITEM: &str = "sd_item";
pub const NBT_COUNT: &str = "sd_count";
pub const NBT_LOCKED: &str = "sd_locked";
pub const NBT_VOID: &str = "sd_void";
pub const NBT_VOID_INSTALLED: &str = "sd_void_installed";
pub const NBT_UPGRADES: &str = "sd_upgrades";

// Data slots synced to the client screen (`data/simple_drawers/horizon/menu/drawer.json`).
const DATA_COUNT: usize = 0;
const DATA_CAPACITY: usize = 1;
const DATA_LOCKED: usize = 2;
const DATA_VOID: usize = 3;
const DATA_UPGRADES: usize = 4;
const DATA_TIER: usize = 5;
const DATA_VOID_INSTALLED: usize = 6;
const DATA_LEN: usize = 7;

// GUI button IDs sent from `screen_click` to `menu_button`.
const BTN_EXTRACT_1: i32 = 1;
const BTN_EXTRACT_64: i32 = 2;
const BTN_DEPOSIT_ALL: i32 = 3;
const BTN_TOGGLE_LOCK: i32 = 4;
const BTN_TOGGLE_VOID: i32 = 5;

// GUI layout coordinates (176x138 panel, no backing inventory slots).
const SCREEN_W: f32 = 176.0;
const SCREEN_H: f32 = 138.0;
const BAR_RECT: [f32; 4] = [14.0, 42.0, 148.0, 10.0];
const BTN_EXTRACT_1_RECT: [f32; 4] = [14.0, 82.0, 44.0, 20.0];
const BTN_EXTRACT_64_RECT: [f32; 4] = [66.0, 82.0, 44.0, 20.0];
const BTN_DEPOSIT_ALL_RECT: [f32; 4] = [118.0, 82.0, 44.0, 20.0];
const BTN_LOCK_RECT: [f32; 4] = [14.0, 108.0, 70.0, 20.0];
const BTN_VOID_RECT: [f32; 4] = [92.0, 108.0, 70.0, 20.0];

pub fn drawer_tier(block_id: &str) -> Option<(usize, &'static str, u32)> {
    let short = block_id.strip_prefix("simple_drawers:")?;
    DRAWERS
        .iter()
        .enumerate()
        .find(|(_, (id, _, _, _, _))| *id == short)
        .map(|(idx, (_, name, base_stacks, _, _))| (idx, *name, *base_stacks))
}

// Front-face world renderer layout (authored on the +Z south face, rotated to match `facing`).
const FRONT_ITEM_POS: [f32; 3] = [0.5, 0.54, 1.016];
const FRONT_ITEM_SCALE: [f32; 3] = [0.5, 0.5, 0.04];
const FRONT_TEXT_POS: [f32; 3] = [0.5, 0.22, 1.028];
const FRONT_TEXT_SCALE: f32 = 1.0 / 96.0;
const LOCKED_EMPTY_TINT: u32 = 0x90B0_B0B0;

pub fn facing_from_state_string(state_str: &str) -> &'static str {
    let Some(start) = state_str.find("facing=") else {
        return "north";
    };
    let rest = &state_str[start + "facing=".len()..];
    let val = rest.split([',', ']']).next().unwrap_or("");
    match val {
        "north" => "north",
        "south" => "south",
        "east" => "east",
        "west" => "west",
        _ => "north",
    }
}

pub fn front_face_yaw(facing: &str) -> f32 {
    // Rotate the +Z (south) face counterclockwise about +Y so it faces outward.
    match facing {
        "south" => 0.0,
        "east" => 90.0,
        "north" => 180.0,
        "west" => -90.0,
        _ => 180.0,
    }
}

pub fn format_drawer_count(count: u32) -> String {
    if count < 1_000 {
        count.to_string()
    } else if count < 10_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        format!("{}k", count / 1_000)
    }
}

pub fn facing_from_yaw(yaw: f32) -> &'static str {
    // Facing the player placing the block (opposite of horizontal look direction).
    let norm = yaw.rem_euclid(360.0);
    if !(45.0..315.0).contains(&norm) {
        "north"
    } else if norm < 135.0 {
        "east"
    } else if norm < 225.0 {
        "south"
    } else {
        "west"
    }
}

pub fn capacity_for(base_stacks: u32, upgrades: u32) -> u32 {
    let clamped = upgrades.min(MAX_UPGRADES);
    base_stacks
        .saturating_add(clamped.saturating_mul(UPGRADE_BONUS_STACKS))
        .saturating_mul(STACK_SIZE)
}

pub fn comparator_signal(count: u32, capacity: u32) -> i32 {
    if count == 0 || capacity == 0 {
        0
    } else {
        let scaled = ((count.min(capacity) as u64) * 14) / (capacity as u64);
        (1 + scaled as i32).clamp(1, 15)
    }
}

pub fn drop_batches(total_count: u32, max_stack: u32) -> Vec<u32> {
    let stack_cap = max_stack.max(1);
    let max_items = MAX_DROP_STACKS.saturating_mul(stack_cap);
    let mut remaining = total_count.min(max_items);
    let mut out = Vec::new();
    while remaining > 0 {
        let take = remaining.min(stack_cap);
        out.push(take);
        remaining -= take;
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrawerState {
    pub item_id: Option<String>,
    pub count: u32,
    pub locked: bool,
    pub void_mode: bool,
    pub void_installed: bool,
    pub upgrades: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepositOutcome {
    /// Total items accepted from the caller (stored + voided).
    pub accepted: u32,
    /// Items actually added to storage.
    pub stored: u32,
    /// Excess items destroyed by void mode.
    pub voided: u32,
}

impl DrawerState {
    pub fn capacity(&self, base_stacks: u32) -> u32 {
        capacity_for(base_stacks, self.upgrades)
    }

    pub fn accepts(&self, item_id: &str) -> bool {
        match self.item_id.as_deref() {
            Some(existing) => existing == item_id,
            None => !self.locked,
        }
    }

    pub fn deposit(&mut self, base_stacks: u32, item_id: &str, amount: u32) -> DepositOutcome {
        if amount == 0 || item_id.is_empty() || !self.accepts(item_id) {
            return DepositOutcome {
                accepted: 0,
                stored: 0,
                voided: 0,
            };
        }
        let cap = self.capacity(base_stacks);
        let free = cap.saturating_sub(self.count);
        let stored = amount.min(free);
        let leftover = amount.saturating_sub(stored);
        let voided = if self.void_mode { leftover } else { 0 };
        let accepted = stored.saturating_add(voided);

        if accepted > 0 && self.item_id.is_none() {
            self.item_id = Some(item_id.to_owned());
        }
        self.count = self.count.saturating_add(stored).min(cap);

        DepositOutcome {
            accepted,
            stored,
            voided,
        }
    }

    pub fn extract(&mut self, amount: u32) -> (Option<String>, u32) {
        if amount == 0 || self.count == 0 {
            return (None, 0);
        }
        let Some(id) = self.item_id.clone() else {
            self.count = 0;
            return (None, 0);
        };
        let taken = amount.min(self.count);
        self.count -= taken;
        if self.count == 0 && !self.locked {
            self.item_id = None;
        }
        (Some(id), taken)
    }

    pub fn extract_matching(&mut self, item_id: &str, amount: u32) -> u32 {
        if self.item_id.as_deref() != Some(item_id) {
            return 0;
        }
        self.extract(amount).1
    }

    pub fn toggle_lock(&mut self) -> bool {
        self.locked = !self.locked;
        if !self.locked && self.count == 0 {
            self.item_id = None;
        }
        self.locked
    }

    pub fn apply_capacity_upgrade(&mut self) -> bool {
        if self.upgrades >= MAX_UPGRADES {
            return false;
        }
        self.upgrades += 1;
        true
    }

    /// Returns `(consumed_item, now_enabled)`.
    pub fn apply_void_upgrade(&mut self) -> (bool, bool) {
        if !self.void_installed {
            self.void_installed = true;
            self.void_mode = true;
            (true, true)
        } else {
            self.void_mode = !self.void_mode;
            (false, self.void_mode)
        }
    }

    pub fn toggle_void_if_installed(&mut self) -> Option<bool> {
        if !self.void_installed {
            return None;
        }
        self.void_mode = !self.void_mode;
        Some(self.void_mode)
    }

    pub fn comparator(&self, base_stacks: u32) -> i32 {
        comparator_signal(self.count, self.capacity(base_stacks))
    }

    pub fn from_nbt(nbt: &Compound) -> Self {
        let item_id = match nbt.get(&NBT_ITEM.into()) {
            Some(Tag::String(s)) => {
                let v = s.to_string_lossy();
                if v.is_empty() { None } else { Some(v) }
            }
            _ => None,
        };
        let count = match nbt.get(&NBT_COUNT.into()) {
            Some(Tag::Int(n)) => (*n).max(0) as u32,
            _ => 0,
        };
        let locked = nbt_bool(nbt, NBT_LOCKED);
        let void_mode = nbt_bool(nbt, NBT_VOID);
        let void_installed = nbt_bool(nbt, NBT_VOID_INSTALLED) || void_mode;
        let upgrades = match nbt.get(&NBT_UPGRADES.into()) {
            Some(Tag::Int(n)) => (*n).clamp(0, MAX_UPGRADES as i32) as u32,
            _ => 0,
        };
        let clean_item = if count == 0 && !locked {
            None
        } else {
            item_id
        };
        Self {
            item_id: clean_item,
            count,
            locked,
            void_mode,
            void_installed,
            upgrades,
        }
    }

    pub fn write_to_nbt(&self, nbt: &mut Compound) {
        nbt.insert(
            NBT_ITEM.into(),
            Tag::String(self.item_id.as_deref().unwrap_or("").into()),
        );
        nbt.insert(NBT_COUNT.into(), Tag::Int(self.count as i32));
        nbt.insert(NBT_LOCKED.into(), Tag::Byte(i8::from(self.locked)));
        nbt.insert(NBT_VOID.into(), Tag::Byte(i8::from(self.void_mode)));
        nbt.insert(
            NBT_VOID_INSTALLED.into(),
            Tag::Byte(i8::from(self.void_installed)),
        );
        nbt.insert(NBT_UPGRADES.into(), Tag::Int(self.upgrades as i32));
    }

    pub fn write_open_waila_nbt(&self, nbt: &mut Compound, base_stacks: u32) {
        let cap = self.capacity(base_stacks);
        let mut ow = Compound::new();
        let item_label = self.item_id.as_deref().unwrap_or("Empty");
        ow.insert(
            "lines".into(),
            Tag::List(vec![
                Tag::String(format!("Item: {item_label}").as_str().into()),
                Tag::String(format!("Count: {} / {cap}", self.count).as_str().into()),
            ]),
        );
        let mut details = Vec::new();
        if self.locked {
            details.push(Tag::String("Locked".into()));
        }
        if self.void_installed {
            let status = if self.void_mode { "Void: On" } else { "Void: Off" };
            details.push(Tag::String(status.into()));
        }
        if self.upgrades > 0 {
            details.push(Tag::String(format!("Upgrades: {}/{}", self.upgrades, MAX_UPGRADES).as_str().into()));
        }
        if !details.is_empty() {
            ow.insert("detail_lines".into(), Tag::List(details));
        }
        let mut bar = Compound::new();
        bar.insert("label".into(), Tag::String("Storage".into()));
        bar.insert("value".into(), Tag::Int(self.count.min(cap) as i32));
        bar.insert("max".into(), Tag::Int(cap.max(1) as i32));
        bar.insert("color".into(), Tag::String("#4CAF50".into()));
        ow.insert("bar".into(), Tag::Compound(bar));
        ow.insert("hide_contents".into(), Tag::Byte(1));
        nbt.insert("open_waila".into(), Tag::Compound(ow));
    }

    pub fn data_slots(&self, tier_idx: usize, base_stacks: u32) -> Vec<i32> {
        let mut slots = vec![0i32; DATA_LEN];
        slots[DATA_COUNT] = self.count as i32;
        slots[DATA_CAPACITY] = self.capacity(base_stacks) as i32;
        slots[DATA_LOCKED] = i32::from(self.locked);
        slots[DATA_VOID] = i32::from(self.void_mode);
        slots[DATA_UPGRADES] = self.upgrades as i32;
        slots[DATA_TIER] = tier_idx as i32;
        slots[DATA_VOID_INSTALLED] = i32::from(self.void_installed);
        slots
    }
}

fn nbt_bool(nbt: &Compound, key: &str) -> bool {
    match nbt.get(&key.into()) {
        Some(Tag::Byte(b)) => *b != 0,
        Some(Tag::Int(n)) => *n != 0,
        _ => false,
    }
}

fn in_rect([mx, my]: [f32; 2], [x, y, w, h]: [f32; 4]) -> bool {
    mx >= x && mx <= x + w && my >= y && my <= y + h
}

fn lookup_item_key(host: &dyn Host, id: &str) -> Option<ItemKey> {
    let ident = Identifier::parse(id).ok()?;
    host.item_key(&ident)
}

fn drawer_info_at(host: &dyn Host, level: LevelRef, pos: [i32; 3]) -> Option<(usize, &'static str, u32)> {
    let id = level.block(host, pos)?.id(host);
    drawer_tier(&id)
}

fn load_drawer_state(host: &dyn Host, be: BlockEntityRef) -> DrawerState {
    be.data(host)
        .map(|nbt| DrawerState::from_nbt(&nbt))
        .unwrap_or_default()
}

fn save_drawer_state(
    host: &mut dyn ServerHost,
    be: BlockEntityRef,
    pos: [i32; 3],
    tier_idx: usize,
    base_stacks: u32,
    state: &DrawerState,
) {
    let mut nbt = be.data(host).unwrap_or_default();
    state.write_to_nbt(&mut nbt);
    state.write_open_waila_nbt(&mut nbt, base_stacks);
    let _ = be.replace_data(host, nbt);
    let _ = be.set_data_slots(host, state.data_slots(tier_idx, base_stacks));
    let _ = be.set_changed(host);
    #[cfg(not(test))]
    host.block_entity_sync(pos);
    #[cfg(test)]
    let _ = pos;
}

fn set_player_hand(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    stack: Option<ItemStack>,
) {
    let slot = match hand {
        Hand::Main => player.selected_slot(host),
        Hand::Off => Some(40),
    };
    if let Some(s) = slot {
        let _ = player.set_inventory_slot(host, s as u32, stack);
    }
}

fn send_action_bar(host: &mut dyn ServerHost, player: PlayerRef, msg: &str) {
    let _ = player.action_bar(host, Text::literal(msg));
}

fn player_is_sneaking(host: &dyn Host, entity_id: i32) -> bool {
    if entity_id < 0 {
        return false;
    }
    host.entity(entity_id as u32)
        .and_then(|e| e.is_shift_key_down(host))
        .unwrap_or(false)
}

fn player_slot_map(host: &dyn Host, player: PlayerRef) -> std::collections::BTreeMap<u32, ItemStack> {
    player
        .inventory_slots(host)
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn give_or_drop_items(
    host: &mut dyn ServerHost,
    level: LevelRef,
    player: PlayerRef,
    pos: [i32; 3],
    item_id: &str,
    mut amount: u32,
) -> u32 {
    let Some(key) = lookup_item_key(host, item_id) else {
        return 0;
    };
    let mut delivered = 0u32;
    let mut slots = player_slot_map(host, player);

    // 1. Try filling matching partial stacks in main inventory (0..36).
    for slot in 0..36u32 {
        if amount == 0 {
            break;
        }
        if let Some(existing) = slots.get(&slot).cloned()
            && existing.item().id(host) == item_id
            && existing.count() < STACK_SIZE
        {
            let mut st = existing;
            let room = STACK_SIZE - st.count();
            let add = amount.min(room);
            let _ = st.set_count(st.count() + add);
            if player.set_inventory_slot(host, slot, Some(st.clone())).is_ok() {
                slots.insert(slot, st);
                amount -= add;
                delivered += add;
            }
        }
    }

    // 2. Prefer selected hotbar slot if empty (great on mobile/pad).
    if amount > 0
        && let Some(sel) = player.selected_slot(host)
        && !slots.contains_key(&(sel as u32))
    {
        let add = amount.min(STACK_SIZE);
        if let Some(st) = ItemStack::new(key, add)
            && player.set_inventory_slot(host, sel as u32, Some(st.clone())).is_ok()
        {
            slots.insert(sel as u32, st);
            amount -= add;
            delivered += add;
        }
    }

    // 3. Try other empty slots in main inventory (0..36).
    for slot in 0..36u32 {
        if amount == 0 {
            break;
        }
        if let std::collections::btree_map::Entry::Vacant(e) = slots.entry(slot) {
            let add = amount.min(STACK_SIZE);
            if let Some(st) = ItemStack::new(key, add)
                && player.set_inventory_slot(host, slot, Some(st.clone())).is_ok()
            {
                e.insert(st);
                amount -= add;
                delivered += add;
            }
        }
    }

    // 4. Drop any remainder at the drawer position.
    while amount > 0 {
        let add = amount.min(STACK_SIZE);
        if let Some(st) = ItemStack::new(key, add) {
            let _ = level.pop_resource(host, pos, st);
        }
        amount -= add;
        delivered += add;
    }

    delivered
}

fn sweep_matching_from_inventory(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    base_stacks: u32,
    state: &mut DrawerState,
    item_id: &str,
) -> (u32, u32) {
    let mut total_stored = 0u32;
    let mut total_voided = 0u32;
    let slots = player_slot_map(host, player);

    for slot in 0..36u32 {
        let Some(mut stack) = slots.get(&slot).cloned() else {
            continue;
        };
        if stack.item().id(host) != item_id {
            continue;
        }
        let outcome = state.deposit(base_stacks, item_id, stack.count());
        if outcome.accepted == 0 {
            continue;
        }
        let left = stack.count().saturating_sub(outcome.accepted);
        let new_stack = if left == 0 {
            None
        } else {
            let _ = stack.set_count(left);
            Some(stack)
        };
        let _ = player.set_inventory_slot(host, slot, new_stack);
        total_stored = total_stored.saturating_add(outcome.stored);
        total_voided = total_voided.saturating_add(outcome.voided);
    }

    (total_stored, total_voided)
}

/// Custom `ITEMS` capability handler backed by the drawer's NBT state.
pub struct DrawerItemHandler {
    pos: [i32; 3],
}

impl DrawerItemHandler {
    fn resolve(&self, host: &dyn Host) -> Option<(LevelRef, BlockEntityRef, usize, u32)> {
        let level = host.level(host.dimension())?;
        let (tier_idx, _, base_stacks) = drawer_info_at(host, level, self.pos)?;
        let be = host.block_entity(level, self.pos)?;
        Some((level, be, tier_idx, base_stacks))
    }
}

impl ResourceHandler<ItemResource> for DrawerItemHandler {
    fn size(&self, _host: &mut dyn ServerHost) -> usize {
        1
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        if index != 0 {
            return None;
        }
        let (_, be, _, _) = self.resolve(host)?;
        let state = load_drawer_state(host, be);
        if state.count == 0 {
            return None;
        }
        let item_id = state.item_id?;
        let key = lookup_item_key(host, &item_id)?;
        let stack = ItemStack::new(key, 1)?;
        Some(ItemResource::of(&stack))
    }

    fn amount(&self, host: &mut dyn ServerHost, index: usize) -> u32 {
        if index != 0 {
            return 0;
        }
        let Some((_, be, _, _)) = self.resolve(host) else {
            return 0;
        };
        load_drawer_state(host, be).count
    }

    fn capacity(&self, host: &mut dyn ServerHost, index: usize, _resource: &ItemResource) -> u32 {
        if index != 0 {
            return 0;
        }
        let Some((_, be, _, base_stacks)) = self.resolve(host) else {
            return 0;
        };
        load_drawer_state(host, be).capacity(base_stacks)
    }

    fn is_valid(&self, host: &mut dyn ServerHost, index: usize, resource: &ItemResource) -> bool {
        if index != 0 {
            return false;
        }
        let Some((_, be, _, _)) = self.resolve(host) else {
            return false;
        };
        let state = load_drawer_state(host, be);
        let id = resource.item().id(host);
        state.accepts(&id)
    }

    fn insert(
        &self,
        host: &mut dyn ServerHost,
        _tx: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        if index != 0 || amount == 0 {
            return 0;
        }
        let Some((_, be, tier_idx, base_stacks)) = self.resolve(host) else {
            return 0;
        };
        let mut state = load_drawer_state(host, be);
        let id = resource.item().id(host);
        let outcome = state.deposit(base_stacks, &id, amount);
        if outcome.accepted > 0 {
            save_drawer_state(host, be, self.pos, tier_idx, base_stacks, &state);
        }
        outcome.accepted
    }

    fn extract(
        &self,
        host: &mut dyn ServerHost,
        _tx: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        if index != 0 || amount == 0 {
            return 0;
        }
        let Some((_, be, tier_idx, base_stacks)) = self.resolve(host) else {
            return 0;
        };
        let mut state = load_drawer_state(host, be);
        let id = resource.item().id(host);
        let taken = state.extract_matching(&id, amount);
        if taken > 0 {
            save_drawer_state(host, be, self.pos, tier_idx, base_stacks, &state);
        }
        taken
    }
}

pub struct DrawerPart;

#[mod_api::horizon_part]
impl BlockPart for DrawerPart {
    fn state_for_placement(
        &self,
        level: &dyn LevelHost,
        event: &mut StateForPlacementEvent<'_>,
    ) -> Option<Option<BlockState>> {
        let facing = facing_from_yaw(event.context.yaw);
        let block_id = level.state_block(event.state)?;
        let next = level.block_state_id(&format!("{block_id}[facing={facing}]"))?;
        Some(Some(next))
    }

    fn has_analog_output(&self, _level: &dyn LevelHost, event: &mut HasAnalogOutputEvent) {
        event.output = true;
    }

    fn analog_output(&self, level: &dyn LevelHost, event: &mut AnalogOutputEvent) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let Some(nbt) = level.block_entity_data_at(pos) else {
            event.output = 0;
            return;
        };
        let state = DrawerState::from_nbt(&nbt);
        let base_stacks = level
            .block_state(pos)
            .and_then(|s| level.state_block(s))
            .and_then(drawer_tier)
            .map_or(32, |(_, _, b)| b);
        event.output = state.comparator(base_stacks);
    }

    fn use_without_item(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        let player = host.player(event.click.player)?;
        let level = player.level(host)?;
        let pos = event.click.pos;
        let (tier_idx, name, base_stacks) = drawer_info_at(host, level, pos)?;
        let be = host.block_entity(level, pos)?;

        if player_is_sneaking(host, event.click.player_entity_id) {
            let state = load_drawer_state(host, be);
            let _ = be.set_data_slots(host, state.data_slots(tier_idx, base_stacks));
            let _ = player.open_menu(host, be);
            return Some(InteractionResult::Consume);
        }

        let mut state = load_drawer_state(host, be);
        let (maybe_id, taken) = state.extract(STACK_SIZE);
        if let Some(item_id) = maybe_id
            && taken > 0
        {
            save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
            give_or_drop_items(host, level, player, pos, &item_id, taken);
            send_action_bar(
                host,
                player,
                &format!("Extracted {taken} ({}/{})", state.count, state.capacity(base_stacks)),
            );
        } else {
            let lock_tag = if state.locked { " [LOCKED]" } else { "" };
            send_action_bar(
                host,
                player,
                &format!("{name}: Empty ({}/{}){lock_tag}", state.count, state.capacity(base_stacks)),
            );
        }
        Some(InteractionResult::Consume)
    }

    fn use_item_on(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        let held = event.click.stack?;
        let held_id = held.item().id(host);
        let player = host.player(event.click.player)?;
        let level = player.level(host)?;
        let pos = event.click.pos;
        let (tier_idx, name, base_stacks) = drawer_info_at(host, level, pos)?;
        let be = host.block_entity(level, pos)?;
        let mut state = load_drawer_state(host, be);

        if held_id == ITEM_DRAWER_KEY {
            let locked = state.toggle_lock();
            save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
            let label = if locked { "Locked" } else { "Unlocked" };
            send_action_bar(host, player, &format!("{name}: {label}"));
            return Some(InteractionResult::Consume);
        }

        if held_id == ITEM_CAPACITY_UPGRADE {
            if state.apply_capacity_upgrade() {
                save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
                let new_count = held.count().saturating_sub(1);
                let updated = if new_count == 0 {
                    None
                } else {
                    let mut s = held.clone();
                    let _ = s.set_count(new_count);
                    Some(s)
                };
                set_player_hand(host, player, event.click.hand, updated);
                send_action_bar(
                    host,
                    player,
                    &format!(
                        "{name}: Upgrade {}/{} (cap {})",
                        state.upgrades,
                        MAX_UPGRADES,
                        state.capacity(base_stacks)
                    ),
                );
            } else {
                send_action_bar(host, player, &format!("{name}: Max upgrades ({MAX_UPGRADES})"));
            }
            return Some(InteractionResult::Consume);
        }

        if held_id == ITEM_VOID_UPGRADE {
            let (consumed, enabled) = state.apply_void_upgrade();
            save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
            if consumed {
                let new_count = held.count().saturating_sub(1);
                let updated = if new_count == 0 {
                    None
                } else {
                    let mut s = held.clone();
                    let _ = s.set_count(new_count);
                    Some(s)
                };
                set_player_hand(host, player, event.click.hand, updated);
            }
            let status = if enabled { "ON" } else { "OFF" };
            send_action_bar(host, player, &format!("{name}: Void {status}"));
            return Some(InteractionResult::Consume);
        }

        // Regular item: deposit if accepted, otherwise open the drawer GUI.
        if !state.accepts(&held_id) {
            let _ = be.set_data_slots(host, state.data_slots(tier_idx, base_stacks));
            let _ = player.open_menu(host, be);
            return Some(InteractionResult::Consume);
        }

        let outcome = state.deposit(base_stacks, &held_id, held.count());
        let mut total_stored = outcome.stored;
        let mut total_voided = outcome.voided;

        if outcome.accepted > 0 {
            let left = held.count().saturating_sub(outcome.accepted);
            let updated = if left == 0 {
                None
            } else {
                let mut s = held.clone();
                let _ = s.set_count(left);
                Some(s)
            };
            set_player_hand(host, player, event.click.hand, updated);
        }

        if player_is_sneaking(host, event.click.player_entity_id) {
            let (sw_stored, sw_voided) =
                sweep_matching_from_inventory(host, player, base_stacks, &mut state, &held_id);
            total_stored = total_stored.saturating_add(sw_stored);
            total_voided = total_voided.saturating_add(sw_voided);
        }

        if total_stored > 0 || total_voided > 0 {
            save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
            let void_note = if total_voided > 0 {
                format!(" ({total_voided} voided)")
            } else {
                String::new()
            };
            send_action_bar(
                host,
                player,
                &format!(
                    "Stored {total_stored}{void_note} ({}/{})",
                    state.count,
                    state.capacity(base_stacks)
                ),
            );
        } else {
            send_action_bar(
                host,
                player,
                &format!("{name}: Full ({}/{})", state.count, state.capacity(base_stacks)),
            );
        }

        Some(InteractionResult::Consume)
    }

    fn on_destroyed_by_player(
        &self,
        host: &mut dyn ServerHost,
        event: &mut OnDestroyedByPlayerEvent<'_>,
    ) -> Option<bool> {
        let level = host.level(host.dimension())?;
        let be = host.block_entity(level, event.pos)?;
        let mut state = load_drawer_state(host, be);
        if state.count > 0
            && let Some(item_id) = state.item_id.clone()
            && let Some(key) = lookup_item_key(host, &item_id)
        {
            for batch in drop_batches(state.count, STACK_SIZE) {
                if let Some(stack) = ItemStack::new(key, batch) {
                    let _ = level.pop_resource(host, event.pos, stack);
                }
            }
            state.count = 0;
            state.item_id = None;
            let (tier_idx, _, base_stacks) =
                drawer_info_at(host, level, event.pos).unwrap_or((0, "Oak Drawer", 32));
            save_drawer_state(host, be, event.pos, tier_idx, base_stacks, &state);
        }
        None
    }
}

#[mod_api::horizon_part]
impl BlockEntityPart for DrawerPart {
    fn block_entity_ticks(&self, _host: &dyn Host, event: &mut BlockEntityTicksEvent<'_>) {
        event.ticks = true;
    }

    fn block_entity_tick(&self, _host: &mut dyn ServerHost, event: &mut BlockEntityTickEvent<'_>) {
        let state = DrawerState::from_nbt(&event.entity.nbt);
        let tier_idx = event
            .entity
            .data
            .get(DATA_TIER)
            .copied()
            .unwrap_or(0)
            .clamp(0, (DRAWERS.len() - 1) as i32) as usize;
        let base_stacks = DRAWERS[tier_idx].2;
        event.entity.data = state.data_slots(tier_idx, base_stacks);
    }

    fn block_entity_update_tag(&self, event: &mut BlockEntityUpdateTagEvent<'_>) -> Option<Compound> {
        // Always write every field (empty string / 0 when cleared) because Horizon merges
        // update tags into the client's existing NBT compound rather than replacing it.
        let state = DrawerState::from_nbt(&event.entity.nbt);
        let mut tag = Compound::new();
        state.write_to_nbt(&mut tag);
        Some(tag)
    }

    fn block_entity_render_bounding_box(
        &self,
        _host: &dyn ClientHost,
        event: &mut BlockEntityRenderBoundingBoxEvent<'_>,
    ) {
        // Slightly expand horizontally so the front-face item and count text are never culled.
        *event.bounds = [-0.1, 0.0, -0.1, 1.1, 1.0, 1.1];
    }

    fn block_entity_submit(
        &self,
        host: &dyn ClientHost,
        event: &mut BlockEntitySubmitEvent<'_>,
    ) {
        let state = DrawerState::from_nbt(&event.entity.nbt);
        let should_show = state.count > 0 || state.locked;
        if should_show
            && let Some(item_id) = state.item_id.as_deref()
            && let Some(key) = lookup_item_key(host, item_id)
            && let Some(stack) = ItemStack::new(key, 1)
        {
            let facing = host
                .block_state_string(event.state)
                .map_or("north", |s| facing_from_state_string(&s));
            let yaw = front_face_yaw(facing);

            // Render the stored item flat on the drawer's front panel with anti-Z-fighting offset.
            // Use `unlit(true)` because a full opaque block's own light coordinate is 0 (black).
            event.draw.push();
            event.draw.rotate_about([0.0, 1.0, 0.0], yaw, [0.5, 0.5, 0.5]);
            event.draw.translate(FRONT_ITEM_POS);
            event.draw.scale(FRONT_ITEM_SCALE);
            event.draw.unlit(true);
            if state.count > 0 {
                let _ = event
                    .draw
                    .item(&stack, ItemDisplayContext::Fixed, None, 0);
            } else {
                let _ = event.draw.item_tinted(
                    &stack,
                    ItemDisplayContext::Fixed,
                    None,
                    0,
                    LOCKED_EMPTY_TINT,
                );
            }
            event.draw.unlit(false);
            event.draw.pop();

            // Render compact count neatly below the item with a dark outline for legibility.
            let count_str = format_drawer_count(state.count);
            let label = Text::literal(&count_str);
            let width = event.draw.text_width(&label).unwrap_or(0.0);
            let text_color = if state.count > 0 { 0xFF_FFFF } else { 0xFF_CC55 };

            event.draw.push();
            event.draw.rotate_about([0.0, 1.0, 0.0], yaw, [0.5, 0.5, 0.5]);
            event.draw.translate(FRONT_TEXT_POS);
            event
                .draw
                .scale([FRONT_TEXT_SCALE, -FRONT_TEXT_SCALE, FRONT_TEXT_SCALE]);
            let _ = event
                .draw
                .text(&label, [-width * 0.5, 0.0], text_color, true, Some(0x00_0000));
            event.draw.pop();
        }

        // Cache geometry on the GPU until block state, NBT, or resource packs change.
        event.draw.keep();
    }

    fn screen(&self, _host: &dyn Host, _event: &mut ScreenEvent<'_>) -> Option<Screen> {
        Some(Screen {
            width: SCREEN_W,
            height: SCREEN_H,
            slots: vec![None],
            inventory_x: 8.0,
            inventory_y: SCREEN_H + 10.0,
            own_labels: true,
            own_background: false,
            recipe_book: None,
            recipe_book_toggle: None,
        })
    }

    fn screen_draw(&self, _host: &dyn ClientHost, event: &mut ScreenDrawEvent<'_>) {
        let [ox, oy] = event.origin;
        let tier_idx = event
            .data
            .get(DATA_TIER)
            .copied()
            .unwrap_or(0)
            .clamp(0, (DRAWERS.len() - 1) as i32) as usize;
        let (_, name, base_stacks, _, _) = DRAWERS[tier_idx];
        let count = event.data.get(DATA_COUNT).copied().unwrap_or(0).max(0) as u32;
        let capacity = event
            .data
            .get(DATA_CAPACITY)
            .copied()
            .unwrap_or(capacity_for(base_stacks, 0) as i32)
            .max(1) as u32;
        let locked = event.data.get(DATA_LOCKED).copied().unwrap_or(0) != 0;
        let void_on = event.data.get(DATA_VOID).copied().unwrap_or(0) != 0;
        let void_inst = event.data.get(DATA_VOID_INSTALLED).copied().unwrap_or(0) != 0;
        let upgrades = event.data.get(DATA_UPGRADES).copied().unwrap_or(0).max(0);
        let frac = (count as f32 / capacity as f32).clamp(0.0, 1.0);

        // Title & subtitle
        event.draw.text(name, [ox + 12.0, oy + 10.0], 0xFF40_4040, false);
        event.draw.text(
            &format!("{count} / {capacity}"),
            [ox + 14.0, oy + 28.0],
            0xFF2B_2B2B,
            false,
        );

        // Fill bar
        event
            .draw
            .fill([ox + BAR_RECT[0], oy + BAR_RECT[1], BAR_RECT[2], BAR_RECT[3]], 0xFF37_3737);
        event.draw.fill(
            [ox + BAR_RECT[0] + 1.0, oy + BAR_RECT[1] + 1.0, BAR_RECT[2] - 2.0, BAR_RECT[3] - 2.0],
            0xFF1A_1A1A,
        );
        let pw = ((BAR_RECT[2] - 2.0) * frac).round();
        if pw > 0.0 {
            let color = if void_on && count >= capacity {
                0xFF9C_27B0
            } else {
                0xFF4C_AF50
            };
            event.draw.fill(
                [ox + BAR_RECT[0] + 1.0, oy + BAR_RECT[1] + 1.0, pw, BAR_RECT[3] - 2.0],
                color,
            );
        }

        // Status badges row
        let lock_txt = if locked { "Lock: ON" } else { "Lock: OFF" };
        let void_txt = if !void_inst {
            "Void: --"
        } else if void_on {
            "Void: ON"
        } else {
            "Void: OFF"
        };
        event.draw.text(
            &format!("{lock_txt}   {void_txt}   Up: {upgrades}/{MAX_UPGRADES}"),
            [ox + 14.0, oy + 60.0],
            0xFF40_4040,
            false,
        );

        // Buttons row 1: -1, -64, +All
        draw_button(event, [ox, oy], BTN_EXTRACT_1_RECT, "-1", 0xFF5A_5A5A);
        draw_button(event, [ox, oy], BTN_EXTRACT_64_RECT, "-64", 0xFF5A_5A5A);
        draw_button(event, [ox, oy], BTN_DEPOSIT_ALL_RECT, "+All", 0xFF3E_7B44);

        // Buttons row 2: Lock, Void
        let lock_bg = if locked { 0xFFB8_860B } else { 0xFF5A_5A5A };
        let void_bg = if !void_inst {
            0xFF70_7070
        } else if void_on {
            0xFF7B_1FA2
        } else {
            0xFF5A_5A5A
        };
        draw_button(
            event,
            [ox, oy],
            BTN_LOCK_RECT,
            if locked { "Unlock" } else { "Lock" },
            lock_bg,
        );
        draw_button(
            event,
            [ox, oy],
            BTN_VOID_RECT,
            if !void_inst {
                "No Void"
            } else if void_on {
                "Void ON"
            } else {
                "Void OFF"
            },
            void_bg,
        );
    }

    fn screen_click(&self, _host: &dyn ClientHost, event: &mut ScreenClickEvent<'_>) -> Option<i32> {
        if event.right {
            return None;
        }
        if in_rect(event.at, BTN_EXTRACT_1_RECT) {
            Some(BTN_EXTRACT_1)
        } else if in_rect(event.at, BTN_EXTRACT_64_RECT) {
            Some(BTN_EXTRACT_64)
        } else if in_rect(event.at, BTN_DEPOSIT_ALL_RECT) {
            Some(BTN_DEPOSIT_ALL)
        } else if in_rect(event.at, BTN_LOCK_RECT) {
            Some(BTN_TOGGLE_LOCK)
        } else if in_rect(event.at, BTN_VOID_RECT) {
            Some(BTN_TOGGLE_VOID)
        } else {
            None
        }
    }

    fn screen_tooltip(&self, _host: &dyn ClientHost, event: &mut ScreenTooltipEvent<'_>) {
        if in_rect(event.at, BAR_RECT) {
            let count = event.data.get(DATA_COUNT).copied().unwrap_or(0).max(0);
            let cap = event.data.get(DATA_CAPACITY).copied().unwrap_or(2048).max(1);
            let stacks = count as f32 / STACK_SIZE as f32;
            event.lines.push(format!("{count} / {cap} items ({stacks:.1} stacks)"));
        } else if in_rect(event.at, BTN_VOID_RECT) {
            let inst = event.data.get(DATA_VOID_INSTALLED).copied().unwrap_or(0) != 0;
            if !inst {
                event.lines.push("Right-click drawer with a Void Upgrade".to_owned());
            } else {
                event.lines.push("Toggle destroying excess items".to_owned());
            }
        }
    }

    fn menu_button(&self, host: &mut dyn ServerHost, event: &mut MenuButtonEvent<'_>) {
        let Some(player) = host.player(event.context.player) else {
            return;
        };
        let Some(level) = player.level(host) else {
            return;
        };
        let pos = event.context.pos;
        let Some((tier_idx, name, base_stacks)) = drawer_info_at(host, level, pos) else {
            return;
        };
        let Some(be) = host.block_entity(level, pos) else {
            return;
        };
        let mut state = load_drawer_state(host, be);

        match event.context.id {
            BTN_EXTRACT_1 | BTN_EXTRACT_64 => {
                let want = if event.context.id == BTN_EXTRACT_1 { 1 } else { STACK_SIZE };
                let (maybe_id, taken) = state.extract(want);
                if let Some(item_id) = maybe_id
                    && taken > 0
                {
                    save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
                    give_or_drop_items(host, level, player, pos, &item_id, taken);
                }
            }
            BTN_DEPOSIT_ALL => {
                if let Some(item_id) = state.item_id.clone() {
                    let (stored, voided) =
                        sweep_matching_from_inventory(host, player, base_stacks, &mut state, &item_id);
                    if stored > 0 || voided > 0 {
                        save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
                    }
                }
            }
            BTN_TOGGLE_LOCK => {
                let locked = state.toggle_lock();
                save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
                let label = if locked { "Locked" } else { "Unlocked" };
                send_action_bar(host, player, &format!("{name}: {label}"));
            }
            BTN_TOGGLE_VOID => {
                if let Some(on) = state.toggle_void_if_installed() {
                    save_drawer_state(host, be, pos, tier_idx, base_stacks, &state);
                    let label = if on { "ON" } else { "OFF" };
                    send_action_bar(host, player, &format!("{name}: Void {label}"));
                } else {
                    send_action_bar(host, player, "Install a Void Upgrade first");
                }
            }
            _ => {}
        }
    }
}

fn draw_button(
    event: &mut ScreenDrawEvent<'_>,
    [ox, oy]: [f32; 2],
    [x, y, w, h]: [f32; 4],
    label: &str,
    bg: u32,
) {
    event.draw.fill([ox + x, oy + y, w, h], 0xFF22_2222);
    event
        .draw
        .fill([ox + x + 1.0, oy + y + 1.0, w - 2.0, h - 2.0], bg);
    let tx = ox + x + 6.0;
    let ty = oy + y + 6.0;
    event.draw.text(label, [tx, ty], 0xFFFF_FFFF, true);
}

#[derive(Default)]
pub struct SimpleDrawers;

#[mod_api::horizon_mod]
impl Hooks for SimpleDrawers {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let ids: Vec<String> = DRAWERS
            .iter()
            .map(|(p, _, _, _, _)| format!("{MOD_ID}:{p}"))
            .collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let be = r.block_entity_type("drawer").blocks(&refs).build();
        let _ = r.block_entity_part(&be, DrawerPart);

        // Register custom ITEMS capability BEFORE the game's container handler so
        // hoppers, pipes, Botany Pots, and Cobble Gen see true bulk capacity + lock + void.
        r.block_entity_capability_offer_before_game(
            &ITEMS,
            &be,
            |_level, pos, _side, offer: &mut CapabilityOffer<'_, dyn ResourceHandler<ItemResource>>| {
                offer.offer(move |_host, _at| Box::new(DrawerItemHandler { pos }));
            },
        );

        // Bind the drawer menu ID (menu schema requires slots >= 1; hidden via `slots: vec![None]`).
        for id in &ids {
            let key = r.block_key(id);
            r.block_container(
                &key,
                ModContainer {
                    slots: 1,
                    faces: core::array::from_fn(|_| vec![]),
                    inputs: vec![],
                    outputs: vec![],
                    menu: Some(format!("{MOD_ID}:drawer")),
                },
            );
        }
    }

    fn blocks(&self, _cx: &RegistrationContext, event: &mut BlocksEvent<'_>) {
        for (path, _, _, hardness, resistance) in DRAWERS {
            let base = if *path == "iron_drawer" {
                "minecraft:iron_block"
            } else {
                "minecraft:oak_planks"
            };
            let mut block = Block::new(format!("{MOD_ID}:{path}"), base);
            block.properties.hardness = Some(*hardness);
            block.properties.explosion_resistance = Some(*resistance);
            block.state_properties.insert(
                "facing".to_owned(),
                BlockStateProperty::Enum {
                    values: vec![
                        "north".to_owned(),
                        "south".to_owned(),
                        "west".to_owned(),
                        "east".to_owned(),
                    ],
                },
            );
            block
                .default_state
                .insert("facing".to_owned(), "north".to_owned());
            event.blocks.push(block);
        }
    }

    fn items(&self, _cx: &RegistrationContext, event: &mut ItemsEvent<'_>) {
        let mut key = Item::new(ITEM_DRAWER_KEY, "minecraft:stick");
        key.max_stack_size = Some(1);
        event.items.push(key);

        let mut cap = Item::new(ITEM_CAPACITY_UPGRADE, "minecraft:paper");
        cap.max_stack_size = Some(16);
        event.items.push(cap);

        let mut void_item = Item::new(ITEM_VOID_UPGRADE, "minecraft:paper");
        void_item.max_stack_size = Some(16);
        event.items.push(void_item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_math_matches_tiers_and_upgrades() {
        assert_eq!(capacity_for(32, 0), 2048);
        assert_eq!(capacity_for(32, 1), 4096);
        assert_eq!(capacity_for(32, 4), 10240);
        // Upgrades beyond MAX_UPGRADES are clamped.
        assert_eq!(capacity_for(32, 99), 10240);
        assert_eq!(capacity_for(128, 0), 8192);
        assert_eq!(capacity_for(128, 4), 16384);
    }

    #[test]
    fn deposit_extract_and_lock_behavior() {
        let mut d = DrawerState::default();
        assert!(d.accepts("minecraft:cobblestone"));

        let out = d.deposit(32, "minecraft:cobblestone", 64);
        assert_eq!(
            out,
            DepositOutcome {
                accepted: 64,
                stored: 64,
                voided: 0
            }
        );
        assert_eq!(d.item_id.as_deref(), Some("minecraft:cobblestone"));
        assert_eq!(d.count, 64);
        assert!(!d.accepts("minecraft:oak_planks"));
        assert_eq!(
            d.deposit(32, "minecraft:oak_planks", 10).accepted,
            0
        );

        // Lock keeps remembered item when emptied.
        assert!(d.toggle_lock());
        assert_eq!(d.extract(64), (Some("minecraft:cobblestone".to_owned()), 64));
        assert_eq!(d.count, 0);
        assert_eq!(d.item_id.as_deref(), Some("minecraft:cobblestone"));
        assert!(!d.accepts("minecraft:oak_planks"));
        assert!(d.accepts("minecraft:cobblestone"));

        // Unlocking while empty clears remembered item.
        assert!(!d.toggle_lock());
        assert_eq!(d.item_id, None);
        assert!(d.accepts("minecraft:oak_planks"));
    }

    #[test]
    fn void_mode_destroys_only_overflow() {
        let mut d = DrawerState::default();
        let (consumed, on) = d.apply_void_upgrade();
        assert!(consumed);
        assert!(on);
        assert!(d.void_installed);

        // Fill near capacity.
        assert_eq!(d.deposit(32, "minecraft:stone", 2040).stored, 2040);
        let overflow = d.deposit(32, "minecraft:stone", 64);
        assert_eq!(
            overflow,
            DepositOutcome {
                accepted: 64,
                stored: 8,
                voided: 56
            }
        );
        assert_eq!(d.count, 2048);

        // Subsequent void upgrade toggles without consuming.
        let (consumed2, on2) = d.apply_void_upgrade();
        assert!(!consumed2);
        assert!(!on2);
        let blocked = d.deposit(32, "minecraft:stone", 16);
        assert_eq!(blocked.accepted, 0);
    }

    #[test]
    fn upgrades_cap_at_four() {
        let mut d = DrawerState::default();
        for i in 1..=4 {
            assert!(d.apply_capacity_upgrade());
            assert_eq!(d.upgrades, i);
        }
        assert!(!d.apply_capacity_upgrade());
        assert_eq!(d.upgrades, 4);
        assert_eq!(d.capacity(32), 10240);
    }

    #[test]
    fn comparator_signal_scales_zero_to_fifteen() {
        assert_eq!(comparator_signal(0, 2048), 0);
        assert_eq!(comparator_signal(1, 2048), 1);
        assert_eq!(comparator_signal(1024, 2048), 8);
        assert_eq!(comparator_signal(2048, 2048), 15);
        assert_eq!(comparator_signal(9999, 2048), 15);
    }

    #[test]
    fn nbt_roundtrip_preserves_all_fields() {
        let orig = DrawerState {
            item_id: Some("minecraft:iron_ingot".to_owned()),
            count: 3000,
            locked: true,
            void_mode: true,
            void_installed: true,
            upgrades: 2,
        };
        let mut nbt = Compound::new();
        orig.write_to_nbt(&mut nbt);
        let loaded = DrawerState::from_nbt(&nbt);
        assert_eq!(loaded, orig);
    }

    #[test]
    fn facing_from_yaw_maps_cardinal_directions() {
        assert_eq!(facing_from_yaw(0.0), "north");
        assert_eq!(facing_from_yaw(90.0), "east");
        assert_eq!(facing_from_yaw(180.0), "south");
        assert_eq!(facing_from_yaw(270.0), "west");
        assert_eq!(facing_from_yaw(-90.0), "west");
    }

    #[test]
    fn drop_batches_caps_at_max_drop_stacks() {
        let batches = drop_batches(10_000, 64);
        assert_eq!(batches.len(), MAX_DROP_STACKS as usize);
        assert_eq!(batches.iter().sum::<u32>(), MAX_DROP_STACKS * 64);
        assert_eq!(drop_batches(130, 64), vec![64, 64, 2]);
        assert_eq!(drop_batches(0, 64), Vec::<u32>::new());
    }

    #[test]
    fn front_face_helpers_handle_facing_and_counts() {
        assert_eq!(facing_from_state_string("simple_drawers:oak_drawer[facing=south]"), "south");
        assert_eq!(facing_from_state_string("simple_drawers:iron_drawer[facing=east,waterlogged=false]"), "east");
        assert_eq!(facing_from_state_string("simple_drawers:birch_drawer"), "north");

        assert_eq!(front_face_yaw("south"), 0.0);
        assert_eq!(front_face_yaw("east"), 90.0);
        assert_eq!(front_face_yaw("north"), 180.0);
        assert_eq!(front_face_yaw("west"), -90.0);

        assert_eq!(format_drawer_count(0), "0");
        assert_eq!(format_drawer_count(64), "64");
        assert_eq!(format_drawer_count(999), "999");
        assert_eq!(format_drawer_count(1_000), "1.0k");
        assert_eq!(format_drawer_count(2_048), "2.0k");
        assert_eq!(format_drawer_count(10_240), "10k");
        assert_eq!(format_drawer_count(16_384), "16k");
    }
}
