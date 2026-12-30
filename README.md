# Simple Drawers

Original, MIT-licensed pure Rust/WASM bulk storage drawer mod for Horizon (`id = "simple_drawers"`), designed for Skyblock and touch/gamepad play.

## Blocks

| Block ID | Name | Base Capacity | Max Capacity (4 upgrades) |
| --- | --- | --- | --- |
| `simple_drawers:oak_drawer` | Oak Drawer | 32 stacks (2,048 items) | 160 stacks (10,240 items) |
| `simple_drawers:spruce_drawer` | Spruce Drawer | 32 stacks (2,048 items) | 160 stacks (10,240 items) |
| `simple_drawers:birch_drawer` | Birch Drawer | 32 stacks (2,048 items) | 160 stacks (10,240 items) |
| `simple_drawers:iron_drawer` | Iron Drawer | 128 stacks (8,192 items) | 256 stacks (16,384 items) |

All drawers support horizontal `facing` blockstates (`north`, `south`, `west`, `east`) facing the player on placement, **in-world front-face rendering** (stored item icon and compact count such as `64` or `2.0k` centered on the front panel, with dimmed item + amber `0` when locked empty), comparator output (`0..=15`), and full `ITEMS` capability integration for hoppers, pipes, Botany Pots, and Cobble Gen.

## Items

- **`simple_drawers:drawer_key`** — Right-click a drawer to toggle **Lock** (remembers the stored item ID even at count `0`). Reusable (not consumed).
- **`simple_drawers:capacity_upgrade`** — Right-click a drawer to install `+32` stacks (`+2,048` items), up to **4** upgrades per drawer.
- **`simple_drawers:void_upgrade`** — Right-click a drawer to install **Void Mode** (excess items beyond capacity are destroyed instead of blocking hoppers/pipes). Once installed, toggle on/off freely via the item or the drawer GUI.

## Interactions (No Extra Keybinds)

- **Right-click with `drawer_key`**: Toggle Lock.
- **Right-click with `capacity_upgrade`**: Install upgrade (up to 4).
- **Right-click with `void_upgrade`**: Install / toggle Void Mode.
- **Right-click with matching item** (or any item into an empty unlocked drawer): Deposit held stack. **Sneak + Right-click** with matching item also sweeps matching items from your inventory (`0..36`).
- **Right-click with empty hand**: Extract up to 1 stack (`min(count, 64)`) directly into your hand/inventory.
- **Sneak + Right-click with empty hand** (or right-click with non-matching item): Open the touch-friendly drawer GUI showing item ID, `count / capacity`, Lock state, Void state, upgrades installed, and quick buttons (`-1`, `-64`, `+All`, `Lock`, `Void`).
- **Break drawer**: Drops stored items safely, capped at `32` stacks (`2,048` items) per break to avoid entity lag.

> **SDK Note (`horizon-mod-api` 0.2, pin `32847fd8`)**: `Hooks::left_click_block` receives `LeftClickBlockEvent` without a `player` field, so server-side left-click extraction is not safely attributable to a specific player. Empty-hand right-click and GUI `-1`/`-64` buttons provide reliable single-tap extraction across desktop and mobile/pad.

## License

MIT — Copyright (c) 2026 Simopich. All textures are original hand-drawn 16x16 pixel grids.
