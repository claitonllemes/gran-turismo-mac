# Gran Turismo 4 for macOS

Native Gran Turismo 4 on macOS (Apple Silicon) by static recompilation: the game's code is translated to C++ and compiled on your Mac, and the rest of the PS2 is reimplemented by a C++ runtime that draws with Metal.

> **Work in progress.** The plan and its progress are in the [epic](https://github.com/claitonllemes/gran-turismo-mac/issues/1).

## You need your own game

This repository contains no game code or data. You use an ISO image of **your own** Gran Turismo 4 disc: the US version, SCUS-97328 v2.00. Before preparing, the launcher and `prep` check the image size against its volume and the SHA-256 of `CORE.GT4`, and refuse another region, revision or game, and a cut or modified image (#148). The generated C++ and the builds are translations of the game, they belong to its owners and stay only on your machine: never publish them.

## To play

- A Mac with Apple Silicon and macOS 14 or newer
- Xcode Command Line Tools: `xcode-select --install` (the app offers to install them)
- `Gran Turismo 4.app`, from the DMG

The app ships with the recompiler, the runtime, SDL2 and the rest of the engine ready to use: the preparation translates the game and compiles it with the Command Line Tools' `clang`, with no Homebrew or Rust.

The app is ad hoc signed, not signed by Apple. The first time, macOS refuses to open it: in **System Settings > Privacy & Security**, click **Open Anyway**. Or, in Terminal:

```bash
xattr -dr com.apple.quarantine "/Applications/Gran Turismo 4.app"
```

## To develop

- Xcode Command Line Tools
- Homebrew: `brew install cmake ninja`
- Rust: `curl https://sh.rustup.rs -sSf | sh`

CMake downloads and builds SDL2 and Ninja at the versions pinned in `CMakeLists.txt`. The GS draws with Metal and MetalFX, which come with macOS.

## App and DMG

```bash
cargo run --release --manifest-path package/Cargo.toml
```

Builds the engine kit and the launcher, assembles `Gran Turismo 4.app` (Info.plist, icon and the kit in `Contents/Resources/kit`), signs it ad hoc and builds `Gran Turismo 4 <version>.dmg`, all in `build/package/`. The version comes from `launcher/Cargo.toml` and the build number from the commit count.

## Launcher

```bash
cd launcher && cargo run
```

The launcher, written in Rust with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) (Zed's UI, drawn on the GPU with Metal), does everything without a command line:

- **Home:** picks the ISO, shows the disc's code and region, checks the tools (Command Line Tools; with `cargo run`, also CMake and Ninja) and says whether the game is ready or why it needs to be prepared again. **Play** opens `gt4-run` and hides the launcher until the game closes.
- **Prepare:** runs `prep` as a library, with the progress of each step and the log.
- **Settings:** resolution 1080p, 1440p or 4K, MetalFX, widescreen, filling the screen in races and full screen. 1080p and 1440p are the internal scales whose lines first reach the output's (2.5x and 3.25x), passed to `gt4-run` as `PS2_SCALE`; 4K draws at 3.25x and MetalFX takes it to the window, because native 5x is about 30-40 fps on an M3 Pro (#62). The default is 1080p in widescreen without MetalFX (#62).
- **Controls:** each PS2 button on a key and on a controller button.
- **Memory card:** the card's saves, backup, import and export in PCSX2's format.

Settings live in `~/Library/Application Support/GT4/launcher.json`; a file that cannot be read is kept as `launcher.json.bad` and the launcher says the settings were reset. The log bundle for reporting a problem has the home folder and the user name taken out of every file. At the end of the preparation `prep` writes a `prep.stamp`; when the recompiler, the runtime, the runner or the ISO change (a new app, for example), the launcher asks to prepare again.

## Preparing and playing from the command line

```bash
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"
```

`prep` reads the disc, decompresses `CORE.GT4`, translates the code to C++, runs the game without a window to find functions and VU1 microprograms that static translation missed, and compiles `gt4-run`. Everything lives in `~/Library/Application Support/GT4/` (`--out` changes the folder). At the end it prints the command to play.

The engine comes from a **kit**: `eerecomp`, `vurecomp`, `ninja`, the static libraries of the runtime, the runner, the GT4 hooks and SDL2, the runtime headers and the hook lists. From the repository, `prep` builds the kit with CMake in `engine/` and installs it in `kit/` in the output folder; `--kit <folder>` uses a ready-made kit, such as the app's. The game is compiled by a `build.ninja` that `prep` writes in `build/`. `prep kit <folder>` only builds the kit, in `<folder>/kit`.

The exploration presses start and then X every 300 frames. With a memory card that has a GT4 save, this script reaches a race at the Nürburgring. `prep` looks for the save in `--memcard`, then in `~/Library/Application Support/GT4/memcard.ps2`, and then in the `save.ps2` it generated earlier. With none, the first round starts from an empty card, formats it, types the name and writes the save, and keeps that card as `save.ps2` for the following rounds and preparations. `prep` only uses copies and never changes your `memcard.ps2`.

The exploration does not go through every track and car. When playing through the launcher, `gt4-run` records what was missing: EE functions in `misses.txt` (`--misses`) and VU1 microprograms in `vu1/` (`PS2_VU_RECORD`), one file per new microprogram (about 0.1 ms, once each). The Home screen shows how many were recorded since the preparation and the **Prepare quickly** button, which is `prep gt4 --quick`: it skips the exploration, adds the functions to `entries.txt`, translates again, runs `vurecomp` and rebuilds only what changed. The full preparation also adds `misses.txt`.

To measure speed with a window, `PS2_SPEED_LOG=1` prints the window title's line (fps, CPU, GPU, thread idle time, RAM and queued audio) to stderr once a second, tagged with the emulated frame. With `--press` the same stretch can be compared across runs.

## Native hooks

Changes to the game are C++ in `gt4/`, not memory patches: the EE code is already compiled C++, and writing instructions to memory while the game runs would have no effect. `gt4/hooks/<disc code>.txt` lists `address instruction name`, and `eerecomp --hooks` makes the translated code call `gt4::<name>(c)` before the instruction at that address. The hook sees the EE registers and the memory; it returns `false` to continue with the game or `true` to leave the function with `c.pc` already set. A hook whose instruction does not match the disc (another game version) is left out with a warning. Since `gt4/` goes into the stamp, changing a hook requires preparing again.

- **Widescreen** (`widescreen.cpp`): with `gt4-run --widescreen` (the launcher's Widescreen option), GT4 stays in its own 16:9 mode even with a 4:3 save, so the HUD and menus use the 16:9 layout; the text, which the game leaves stretched in 16:9, comes out at the right aspect ratio. The 3D camera takes the projection ratio from the current video preset (4:3 or 16:9), and loading the save put 4:3 back over 16:9; with `--widescreen` the 16:9 preset comes back after loading and, when saving, the save gets the preset that matches the game's own Aspect Ratio setting, so the race and the 3D screens come out in 16:9 without changing the save. Under `--widescreen` the in-game Aspect Ratio option does not change the picture (it is always 16:9) but is kept in the save. Without `--widescreen` the game's own option applies, and the window shows the picture at 16:9 whenever the game is in its 16:9 mode (#64).
- **Progressive** (`video.cpp`): GT4's Screen Settings has a Video Output option (Normal, Progressive 480p, HDTV 1080i) that applies only while racing. With `gt4-run --progressive` (the launcher's Progressive option, on by default) races run in 480p even when the save says Normal, so each race frame is a full 640x448 picture instead of two line-doubled 224-line fields. Menus stay 480i, as on a PS2. The save does not change. Video Output set to HDTV 1080i is shown whole: GT4 draws a 576x960 picture there.
- **Full trigger range** (`pedals.cpp`, #133): GT4 reaches full throttle at 18% of a pressure-sensitive button's travel and full brake at 33%, a curve made for the DualShock 2's short buttons that leaves most of a trigger dead. Both pedals follow the whole travel in proportion instead, always. A digital press is a full pedal either way.
- **FoV zoom** (`fov.cpp`, #134): in a race, R3 + D-pad up zooms the driving camera in and R3 + D-pad down zooms it out, from half to twice the game's own view in 1/128 steps (about 2 s for the whole range); L3 + R3 puts the game's view back. The hook gives the race camera's projection (0x0037A170) a factor k instead of its 1.0, and the game's own divide does the rest, so with the zoom untouched the game is unchanged. The in-game menu's **Zoom** row sets the same value (#163), which is kept in `options.txt` (`fov <k>`) and comes back on the next start; a change made with the combination is kept once R3 is let go. The start-of-race presentation cameras and the replays do not use it, and the D-pad still reaches the game, so in a menu the combination only moves the cursor.
- **360-degree camera** (`camera.cpp`, #135): with the in-game menu's **Camera 360** row on (off by default, kept in `options.txt` as `camera360 1`), the right stick X turns the chase camera around the car in a race, half a turn at full tilt so it looks at the car from the front, and letting go swings it back with the game's own lag. The hook adds the angle to the camera's heading where the chase camera compares it with the car's (0x0036CC40, called from 0x003456D0); the stick is read from the host in proportion, not as the byte GT4 sees (#149), and from the first controller only. Since the right stick Y is GT4's default analog throttle and brake, with the setting on it no longer works the pedals (a second hook at the pad mapper's 0x004386F0); the buttons keep them (Cross and Square by default, or a trigger bound to them). With the setting off the game is unchanged.
- **Wind volume** (`wind.cpp`, #164): the in-game menu's **Wind** row (100% by default, 50% or 0%, kept in `options.txt` as `wind <percent>`) scales the player's two wind sounds, which grow with speed and can cover the engine: the air-flow wind heard in every view (louder in the roof and bumper views, cut in another car's slipstream) and the wind loop of the roof and bumper views. The hook scales the two volumes the per-car sound update (0x003B5E80) stores in the car sound mixer's parameter block (0x003B64DC and 0x003B649C, `+88` and `+128` of the block handed to 0x00392640); the engine, tyres and other cars are untouched. At 100% the game is unchanged.
- **Races at the screen's shape** (`aspect.cpp`, #136): with the launcher's **Fill the screen in races** (`gt4-run --aspect auto`, off by default, needs widescreen), a race fills a screen that is not 16:9, such as a MacBook's built-in display in full screen (16:10). The race camera's monitor matrix is scaled where `RaceBase::initMonitor` hands it to the camera (0x00388B2C): below 16:9 the 3D keeps the game's horizontal view and shows more above and below. The HUD's canvas (`RaceDisplay::render`, 0x0039F498), the race font's x scale (0x0039F558) and the mirror's rectangle (0x0033EF9C, 0x0033F048) are set so the HUD keeps its 16:9 layout and shape, centred, and the pause menu, pit menu, results and pre-race screens drawn over the race (the ortho function 0x004A5A90 and the text style parser's scales, 0x004903A4) are widened with it. The window stretches the picture to the screen only while the race HUD is drawn; menus, movies, photo mode and split screen keep the 16:9 picture with bars. Auto takes the window's shape, from 16:10 to 16:9, when a race camera is set up, so resizing the window applies from the next race; `--aspect 16:10` (or any `W:H` from 16:10 to 16:9) fixes it, for headless runs. With the setting off, or on a 16:9 screen, nothing changes.

`--json` replaces the text with one JSON event per line (step, build progress, exploration rounds, done or error).

## GS renderer

The GS is drawn by the GPU's own rasteriser through Metal (epic #63): `runtime/src/gs/hw/metal.mm` has its own `MTLDevice`, queue and `CAMetalLayer` and presents, `runtime/src/gs/hw/draw.mm` draws. Render targets per (base, width, format) at an internal scale per axis (`PS2_SCALE`, `2.5` or `6x5`), raw GS vertices in a shared ring converted in the vertex shader, textures decoded and cached on the GPU, blending, masks and the destination alpha test exact through framebuffer fetch. The MSL is compiled at run time (the player's Mac has only the Command Line Tools) on worker threads: an ubershader draws any GS state at once while the pipeline specialised for it compiles, and the pipelines are kept in an `MTLBinaryArchive` under `~/Library/Caches/GT4`. Each game run records the pipeline keys it used next to the archive and builds the recorded ones at start on worker threads, so a new archive after a shader change is filled before the draws need it (#62). Every `gt4-run` uses it; the notes that decide its design are in `runtime/src/gs/hw/CLAUDE.md`.

`raster.cpp`, the CPU rasteriser at 1x, is the reference: `gt4-run --renderer cpu` (or `PS2_GS=cpu`) draws with it alone, and Metal only presents GS memory. `build/gs-replay <capture>` replays a GS capture (`PS2_GS_RECORD`) on it; `--renderer hw` adds the Metal draw path and checks every draw against it at 1x (`--hw-scale 2.5|6x5` for other scales, `--hw-game` to draw as a game run does).

## In-game menu

**Esc** (or the controller's center button, the Guide) opens the menu over the game and pauses the emulation; Esc or B close it from anywhere. It looks like the launcher (#206, #207): the sections on the left, the chosen section's options in a white card, and a line under them that says what the chosen option does. **Q** and **E** (or Tab, and LB and RB on the controller) switch sections, the arrows (the d-pad) choose an option and change it, Enter (A) confirms. The menu opens on Home with Resume chosen. It is in Portuguese or English by the launcher's rule (`GT4_LANG` forces one).

- **Home**: **Resume**; **Slot** (1 to 4), **Save state** and **Load state**: quick states in `~/Library/Application Support/GT4/states/slotN.state`, with the `prep.stamp` of whoever saved them next to it (`slotN.stamp`). A state from another preparation appears as "from another preparation" and does not load, because the runtime and the generated code may have changed. **Back to launcher** closes the game.
- **Display**: **Fullscreen** (F11 switches it too).
- **Sound**: **Volume** (0 to 100%, in steps of 10) and **Wind** (100%, 50% or 0%): the wind sounds of the player's car (Wind volume under Native hooks).
- **Driving**: **Zoom** (0.50x to 2.00x, in steps of 1/16): the race camera's field of view, the same value R3 + D-pad changes in a race (FoV zoom under Native hooks). The menu pauses the game, so the change shows when the race resumes. **360° camera** (off by default): the right stick turns the chase camera around the car and no longer works the throttle and brake (360-degree camera under Native hooks).
- **Controller**: **Steering** (Linear, Curve 1.5 or Curve 2; linear by default): the response curve of the left stick's X, GT4's steering, on every controller. Past the stick's dead zone the travel is raised to that power before it becomes the byte GT4 reads, so with a curve the first half of the stick turns the wheels less and gives finer corrections, while the first step and full lock stay where they are (#165). The other stick axes and the triggers keep their own mapping; the D-pad and the arrow keys still steer fully. **Home button**: whether macOS lets the game keep the controller's center button. On macOS 27 a press of it goes to the system (the Games app, or the Game Overlay) unless the game is allowed in System Settings, Game Controllers; "Allow" there opens that screen, where you add Gran Turismo 4 (the app in Applications) to Home Button Overrides. Allowed once, the button only opens this menu.

A new option is one entry in the option table of `runner/menu.cpp` (its section, texts, control, value and what left/right and Enter do).

`prep` builds `gt4-run` inside an app bundle (`build/GT4.app`) with the launcher's identifier, because macOS stores that setting per identifier and never applies it to a bare executable; the one Overrides entry, Gran Turismo 4, covers both. The hardware renderer keeps its compiled pipelines in its own binary archive (`~/Library/Caches/GT4/hw-draw-*.archive`), written as soon as the ubershaders are built and again when the game ends, and `prep` opens the game once without a window to build it: on a cold cache the ubershaders are minutes of compile, the black screen of a first launch.

With the menu open the PS2 receives nothing from the keyboard or the controller, and whatever was held when it closed stays muted until released, so the Enter of Resume does not become a Start in the game. The menu is drawn by the blit pass: the runner draws an RGBA image with CoreGraphics and CoreText (`runner/menu_draw.cpp`, the launcher's Outfit font embedded) at the size the picture takes in the window, hands it to `ps2::set_overlay`, and the shader blends it over the frame. The launcher passes `--states <folder> --stamp <prep.stamp>`; without `--states`, saving and loading are disabled. The volume, the zoom, the 360-degree camera, the wind and the steering curve are kept in the file given by `--options` (`options.txt` in the GT4 folder, one `name value` per line, such as `volume 80`, `fov 1.25`, `camera360 1`, `wind 50` and `steering 2`); without `--options` they start at 100%, 1.00X, off, 100% and linear and are not kept. Headless runs apply the file too.

`gt4-run --controls <file>` replaces the default keyboard and controller mapping. One line per input, with SDL names: `key cross Z`, `pad cross righttrigger`; a button may have several lines, and any of them holds it. A button without a line is left unmapped. A trigger bound to any button gives that button its pressure, so a trigger on Cross is an analog throttle.

GT4's own default controller setup (Options, DUALSHOCK 2 button config) accelerates with Cross, brakes with Square, shifts a manual gearbox up with R2 and down with L2, and puts the rear view on L1. So the default mapping, in `gt4-run` and in the launcher, puts the triggers on the pedals: RT on Cross and LT on Square, next to A and X. R2 and L2 keep the keys 1 and 2 and have no controller input by default; a manual-gearbox driver gives them one on the launcher's Controls screen, which has a second controller column for this.

GT4 reads every stick axis through its own curve, which treats about 29% of each half around the centre as centre: made for the DualShock 2, on a Mac controller it leaves the steering dead and then too steep. So the runner, always and on all four axes, maps a stick past a small host dead zone (10%) onto the part of the byte outside that band, and the game sees the stick almost in proportion (#149). On top of that the menu's Steering row can bend the left stick's X (linear, 1.5 or 2) for finer corrections (#165).

In a race, R3 + D-pad up and down zoom the camera in and out, and L3 + R3 resets it (the FoV zoom under Native hooks); the menu's Zoom row sets the same value. With Camera 360 on, the right stick X turns the chase camera.

## MetalFX

With `gt4-run --upscale metalfx` (the launcher's MetalFX option), the picture read out at the internal resolution is not stretched up to the window: Apple's `MTLFXSpatialScaler` scales it to the size of the image in the window, on the same command buffer as the read-out, and the game menu is drawn on top. MetalFX only upscales: a picture that already fills the window, or one whose sizes MetalFX rejects, goes out through the linear fit.

## Credits

The recompiler and the runtime come from Samir Nuri's [ps2-web-recomp](https://github.com/snuri00/ps2-web-recomp) (MIT). The MPEG decoder's VLC tables come from [Play!](https://github.com/jpd002/Play-) (BSD 2-clause). Several fixes and much of the GT4 knowledge come from [GT4Recomp](https://github.com/moesuito/gt4-staticrecomp) (MIT, João Alano and GT4Recomp contributors), the Windows recompilation of the same game: the SPU2 release fix, the license demo guard (`gt4/license.cpp`), the FoV zoom's site and rule (`gt4/fov.cpp`), the 360-degree camera's sites and rule (`gt4/camera.cpp`), the sites, formulas and scene rule for races at the screen's shape (`gt4/aspect.cpp`), the idea of the steering response curve (#165), the idea of the launcher's disc and settings checks (#148) and addresses and findings cited in the issues.

The app includes [SDL2](https://www.libsdl.org) (zlib) and [Ninja](https://ninja-build.org) (Apache 2.0); the licenses go in `Contents/Resources/kit/licenses`.

Gran Turismo and PlayStation are trademarks of Sony Interactive Entertainment. This project is not affiliated with or endorsed by Sony or Polyphony Digital.

## License

MIT, see [LICENSE](LICENSE).
