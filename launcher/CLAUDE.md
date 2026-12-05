# Launcher (Rust, GPUI): rules

Loaded when working in `launcher/`. What the launcher does is in `docs/launcher.md`. Each screen file starts with a
`//!` header saying what it holds: read the header before reading the file.

## Stack

- gpui-component `=0.9.0` on gpui-pre `=0.3.11`. gpui-pre-platform needs the features `font-kit` and
  `runtime_shaders`: the Mac has only the Command Line Tools. Do not propose another UI stack.
- `cargo fmt` keeps every change it makes, also in files the task did not touch. `cargo deny` policy is in `deny.toml`.

## UI rules (asked for by the user)

- No trailing ellipsis in texts or button labels ("Delete", not "Delete…"), even when the button opens a dialog.
  Older labels that still have one are changed only when asked.
- A divider inside a panel spans the panel's full width: padding goes on each section, the divider is a full-width
  `h(1px)` child of the unpadded panel. Never a `border_t` inside a padded panel.
- No focus ring (`focus_ring(false)`); a focused text field shows at most a 1 px border in `p.muted` at 50%.

## Data

- The player's folder is `~/Library/Application Support/GT4/`; the storage bar counts everything in it. Development
  output goes to `GT4-dev/`, never a folder of its own into `GT4/` (#276).
- Settings live in `Backend` and are written to `launcher.json` on each change; the game reads them when it opens.

## Testing

- The user tests launcher flows themself. A clean run: `HOME=<scratchpad>/fresh-home launcher/target/debug/gt4-launcher`
  in the background after `cargo build`, so Install, Uninstall and Delete All Data never touch the real folders. Wipe
  the folder before each relaunch; stop the previous one with `pkill -f target/debug/gt4-launcher`.
- `build/package/Gran Turismo 4.app` may be a stale package with its own kit: opening it re-prepares the install with
  old code (#256). Open the launcher with `cd launcher && cargo run`.
