# Building and testing

## Requirements

- A Mac with Apple Silicon and macOS 14 or newer
- Xcode Command Line Tools: `xcode-select --install`
- Homebrew: `brew install cmake ninja`
- Rust: `curl https://sh.rustup.rs -sSf | sh`

CMake downloads and builds SDL2 and Ninja at the versions pinned in `CMakeLists.txt`. The GS draws with Metal and MetalFX, which come with macOS.

## Build

```bash
cmake -S . -B build -G Ninja && cmake --build build      # eerecomp, vurecomp, gs-replay, static libs
```

Then translate and compile the game from your own ISO, see [Preparing the game](prep.md):

```bash
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"   # ~3-4 min
```

The launcher does the same without a command line, see [Launcher](launcher.md):

```bash
cd launcher && cargo run
```

## Tests

```bash
cargo test --manifest-path prep/Cargo.toml
cargo test --manifest-path launcher/Cargo.toml
```

`tools/build test` runs both and prints only the totals and any failure; `tools/build cpp` does the same for the CMake
build (see [`tools/README.md`](../tools/README.md)).

A change to the runtime or to the renderer is also checked for visible differences with the frame gate, which dumps frames headless and compares their SHA-256 against a local manifest: [`tools/frame-gate`](../tools/frame-gate/README.md). It needs the save states and GS captures that live in your own `~/Library/Application Support/GT4/`, so it only runs on a machine that has prepared the game.

Headless game runs, the save states that exist, the button presses that reach each screen and the frame gate's substitutes are in [`testing.md`](testing.md).

## App and DMG

```bash
cargo run --release --manifest-path package/Cargo.toml
```

Builds the engine kit and the launcher, assembles `Gran Turismo 4.app` (Info.plist, icon and the kit in `Contents/Resources/kit`), signs it ad hoc and builds `Gran Turismo 4 <version>.dmg`, all in `build/package/`. The version comes from `launcher/Cargo.toml` and the build number from the commit count.

## Repository layout

- `recomp/`: `eerecomp` (EE/R5900 to C++) and `vurecomp` (VU1 microprograms to C++).
- `runtime/`: the simulated PS2. `runtime/src/gs/` is the GS: `raster.cpp` (CPU reference), `hw/` (the Metal hardware renderer, see [GS renderer](gs-renderer.md)). `runtime/tools/gs_replay.cpp` is `gs-replay`.
- `runner/`: the `gt4-run` window, audio, controller and the [in-game menu](in-game-menu.md) (SDL2 + CAMetalLayer).
- `gt4/`: native hooks in C++, listed by address in `gt4/hooks/<disc code>.txt`, see [Native hooks](native-hooks.md).
- `prep/` (Rust): reads the ISO, translates, explores and compiles the game.
- `package/` (Rust): builds the `.app` and the DMG.
- `launcher/` (Rust, GPUI): the player-facing UI.
- `tools/`: helper scripts, see [`tools/README.md`](../tools/README.md).

C++ is used for `recomp/`, `runtime/` and `runner/`, Rust for `prep/`, `package/` and `launcher/`, and CMake builds the C++.
