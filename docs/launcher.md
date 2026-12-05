# Launcher

```bash
cd launcher && cargo run
```

The launcher, written in Rust with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) (Zed's UI, drawn on the GPU with Metal), does everything without a command line:

- **Home:** picks the ISO, shows the disc's code and region, checks the tools (Command Line Tools; with `cargo run`, also CMake and Ninja) and says whether the game is ready or why it needs to be prepared again. **Play** opens `gt4-run` and hides the launcher until the game closes.
- **Prepare:** runs `prep` as a library, with the progress of each step and the log.
- **Settings:** resolution 1080p, 1440p or 4K, MetalFX, widescreen, filling the screen in races and full screen, and **Sharp text** (epic #243), which is always on with no switch: Play makes the fonts from the disc if the preparation did not (`prep fonts`, seconds), and the game opens with `PS2_HW_REPLACE` pointing at `fonts/`. 1080p and 1440p are the internal scales whose lines first reach the output's (2.5x and 3.25x), passed to `gt4-run` as `PS2_SCALE`; 4K draws at 3.25x and MetalFX takes it to the window, because native 5x is about 30-40 fps on an M3 Pro (#62). The default is 1080p in widescreen without MetalFX (#62).
- **Controls:** each PS2 button on a key and on a controller button.
- **Game:** the game's state and the space its files take; *Gameplay* holds **Skip the intro** (#277) and **Every course in Arcade** (#231), kept in the game's own `options.txt` with the in-game menu's options (the launcher changes only their lines, and only while the game is closed); *Manage data* (#264) lists the save states one by one (slot, date, size, and whether the in-game menu can load it: every game update changes the version and refuses the slots from before) and moves the ones you pick, or all that cannot load, to the Trash (empty the Trash to free the space); it also clears the renderer's old shader files (everything but the newest of each kind), and the whole shader cache (the next start compiles it again, a few minutes), and lists the colour LUTs and what the game recorded without an action; *Advanced* holds the ISO and Uninstall.
- **Memory card:** the card's saves, backup, import and export in PCSX2's format.
  Its *Edit Progress* panel edits the GT4 save on the card while the game is closed: the player's name, the credits, the game day and every license test's medal, by test, by license or all (#227). The license tests and their medal times come from the player's disc (`GT4.VOL`'s `specdb/.../RACE`). Save to Card backs the card up first and rewrites only the two changed files' pages. New games keep GT4's empty player name: a default name set by a game hook was decided against; renaming is done here.

Settings live in `~/Library/Application Support/GT4/launcher.json`; a file that cannot be read is kept as `launcher.json.bad` and the launcher says the settings were reset. The log bundle for reporting a problem has the home folder and the user name taken out of every file. At the end of the preparation `prep` writes a `prep.stamp`; when the recompiler, the runtime, the runner or the ISO change (a new app, for example), the launcher asks to prepare again.

To try the launcher on an empty data folder without touching your real install, point `HOME` at a scratch folder: `HOME=<scratch>/fresh-home gt4-launcher` (details in `docs/testing.md`).
