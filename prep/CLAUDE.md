# prep (Rust): rules

Loaded when working in `prep/`. What prep does, its commands and the kit are in `docs/prep.md`.

- prep reads the player's ISO, translates (eerecomp, vurecomp), explores and compiles the game on the player's Mac
  (`cargo run --release -- gt4 "Gran Turismo 4.iso"`, ~3-4 min). Nothing it produces from the disc is committed or
  published: `generated/`, textures, fonts and map tiles stay on the user's machine.
- Changes to the game's behaviour are hooks in `gt4/` (see `gt4/CLAUDE.md`), picked up by a prep run; `--patches`
  does not affect recompiled code.
- Source files (all but `main.rs`) start with a `//!` header: read it before reading the file.
- Checks: `cargo test`, `cargo fmt` (keep every change it makes), `cargo deny check` (policy in `deny.toml`).
- Output that must outlive the session goes to `~/Library/Application Support/GT4-dev/`; throwaway output to the
  scratchpad. Never write a folder of your own into `GT4/` (#276).
