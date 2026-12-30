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

## The runtime's profile

`libps2runtime.a` is compiled with a profile of real game runs, `runtime/pgo/ps2runtime.profdata` (#369): names and counters of our own functions, nothing from the disc. `CMakeLists.txt` uses it in every build, the app's engine kit included. It cannot break a build: without the file, or with a compiler that cannot read it, the runtime is built as before, and a function that changed since the profile was taken is compiled without one. So it ages: the gain fades as the hot code changes.

Take it again:

- before a release, when hot code of the runtime (the GS front end, the Metal renderer, VIF, VU, the queue) changed since the last profile;
- before measuring a change to that code, when the gain claimed is near the profile's own (about 0.25 ms per frame of render thread at 2.5x).

```bash
tools/pgo.sh /tmp/pgo      # a folder without spaces; about a minute of game, in a window
```

It builds an instrumented runtime there, runs New York, Tokyo and a prize-car screen from the save states in `GT4-dev/` (windowed, because a plain headless run has no render or VU thread) and writes the merged profile over the old one. Then build, run the frame gate and commit the file. No LTO: whether a pre-linked LTO object works with older linkers on the player's Mac is not verified.

## Tests

```bash
cargo test --manifest-path prep/Cargo.toml
cargo test --manifest-path launcher/Cargo.toml
```

`build/achievements-check` tests the achievements' conditions (#390), the file of what was earned (#376) and which notices wait (#377). `build/options-check` tests the options file (#415).

`tools/build test` runs both and prints only the totals and any failure; `tools/build cpp` does the same for the CMake
build (see [`tools/README.md`](../tools/README.md)).

A change to the runtime or to the renderer is also checked for visible differences with the frame gate, which dumps frames headless and compares their SHA-256 against a local manifest: [`tools/frame-gate`](../tools/frame-gate/README.md). It needs the save states and GS captures that live in your own `~/Library/Application Support/GT4/`, so it only runs on a machine that has prepared the game.

Headless game runs, the save states that exist, the button presses that reach each screen and the frame gate's substitutes are in [`testing.md`](testing.md).

## App and DMG

```bash
cargo run --release --manifest-path package/Cargo.toml
```

Builds the engine kit and the launcher, assembles `Gran Turismo 4.app` (Info.plist, icon and the kit in `Contents/Resources/kit`), signs it ad hoc and builds `Gran Turismo 4 <version>.dmg`, all in `build/package/`. The version comes from `launcher/Cargo.toml` and the build number from the commit count.

## Release

A release issue (label `packaging`) lists what the version brings. Then: the version in `launcher/Cargo.toml` (commit `Release <version>: launcher version`), the app and DMG above, an annotated tag `v<version>` ("Gran Turismo 4 for macOS <version>"), and a GitHub release with the DMG and the release image. Asset names say which file is the game: the DMG is uploaded as `Gran-Turismo-4-macOS-<version>.dmg` and the image as `whats-new.png` (no version, no "release" in its name: a `release-<version>.png` was downloaded more often than the game). The notes open with the image, then a **Download** line naming the DMG and saying to open it and drag the app into Applications. Right after it comes the star line ("**Enjoying it?** A ⭐ on [the repository](https://github.com/claitonllemes/gran-turismo-mac) helps other Mac players find it. One click, nothing else."), and the notes end, before the trademark line, with "If it plays well on your Mac, [star the repository](...) so others find it too; if something breaks, tell us in the [issues](...)." Text, not an image: a star needs the repository page anyway, and another asset would crowd the DMG. No star-count badge while the count is small.

The launcher updates itself from the release (#383), so each one needs: a tag `v<x.y.z>` equal to the version in `launcher/Cargo.toml`; exactly one `.dmg` asset, with `Gran Turismo 4.app` at its root; and a `## What is new` section in the notes, which *What's New* shows up to the next `## ` heading. *What's New* takes no picture from the notes: it shows the `whats-new.png` asset over them, about 960 points wide, so its name stays that and its small texts must be readable at that width (8 MB at most). Publish it only with the DMG already uploaded: a release without one is not offered. Drafts and pre-releases are never offered. From the first release after 0.5.0 that has the updater, "Updating from" says to press *Update* in the launcher, and keeps the manual way for older versions.

The update was tested in /Applications from an unpublished 0.4.9 to the published 0.5.0 (#387). Still to be checked, once, at the first release after the one that brings the updater: update to it from the app of the previous release, downloaded with a browser and dragged into Applications (that one carries `com.apple.quarantine`, the tested one did not). Then this paragraph goes.

Every release has a release image at the top of its notes: a bento grid of what is new, drawn by [`launcher/examples/release_image.rs`](../launcher/examples/release_image.rs) and captured by `tools/release-image.sh <version> <out.png>` (3200 x 1800 on a Retina display; each version's poster is its own function). To check a change, add the changed card's `card()` arguments (`tools/release-image.sh 0.4.0 out.png 0,3,3,3`): the output is only that card, at most 640 px, a fraction of the full image's cost to look at. Agree on a new drawing in one sentence before rendering it. For a new version, add a poster and keep the look:

- Neutral: page `#f5f5f7`, white cards, graphite text. The one warm gradient (orange to pink) marks only the most important things: the hero's highlight and a new effect's light.
- The biggest news gets the biggest card (a dark hero), led by its number: the number is the largest thing on the page, its unit small and grey on the baseline, the title a card title. The others share one shape: label, title, caption, a picture and a quiet closing fact (value and label on one line, no hairline).
- One focus per card, the rest clearly smaller and quieter; equal-weight numbers side by side are out.
- Each card has its own drawing, simple and didactic (a dial, a display, memory bars, pixel tiles), labelled on the picture where it can be instead of a legend. Two cards never share a drawing or a shape.
- Pictures are vectors only (charts, curves, pixels), drawn in the hero chart's language; never frames of the game. The one exception is the launcher's own Home picture (`launcher/assets/home.webp`), when a card shows the launcher. Icons are the launcher's Lucide set in `launcher/assets/icons/` at stroke 1.75; lists use check marks, no dividers. No version or title block: the release page already says it.

The image is never committed. It waits in `GT4-dev/release-<version>/`, is uploaded as the release asset `whats-new.png` and shown in the notes from its download URL (GitHub has no other upload path for it); the folder is deleted once the release is published.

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
