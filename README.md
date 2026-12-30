# Gran Turismo 4 recomp for Mac

**Play Gran Turismo 4 (PS2) natively on macOS, on Apple Silicon.** A static recompilation (recomp) with its own launcher and a Metal renderer: open the app, pick the ISO of your own disc, let it prepare the game for a few minutes and press Play. No emulator, no command line.

**[Download for Mac](https://github.com/claitonllemes/gran-turismo-mac/releases/latest)** · [How to play](#to-play) · [Questions](#questions) · [What is new](https://github.com/claitonllemes/gran-turismo-mac/releases)

<p align="center">
  <img src="docs/images/launcher.webp" alt="Gran Turismo 4 launcher for Mac: Ready to race, with the Play button" width="100%">
  <img src="docs/images/controls.webp" alt="Gran Turismo 4 for macOS, launcher settings, Controls: the Xbox controller's buttons mapped to PS2 buttons" width="100%">
  <img src="docs/images/game.webp" alt="Gran Turismo 4 for macOS, launcher settings, Game: the installed disc, build and storage in use" width="100%">
</p>

The game's PS2 code is translated to C++ and compiled on your Mac, and the rest of the PS2 is reimplemented by a C++ runtime that draws with Metal. Releases come out often and the launcher updates itself; what is open and what is done lives in the [issues](https://github.com/claitonllemes/gran-turismo-mac/issues).

**Enjoying it?** A ⭐ on this repository helps other Mac players find it. One click, nothing else.

## What you get

- A launcher that picks your ISO, prepares the game and plays it, with no command line.
- A hardware renderer on Metal: Standard (2.5x), High (3.25x) or Ultra (5x, 3200x2240) internal quality, scaled to your screen, with optional MetalFX.
- Widescreen, 480p races, and races that fill a 16:10 screen.
- Sharp text (always on): the menus' and HUD's fonts redrawn at 4x from your own disc, so letters stay sharp on any screen. They are generated on your Mac and never leave it. Settings > Video > Text font picks GT4's own lettering (Original) or Outfit, the launcher's font, set in GT4's spacing.
- Gameplay options the PS2 never had: full trigger range, steering curve, FoV zoom, a 360-degree or looser chase camera, a first view that a crash does not shake, the race HUD piece by piece, the live gap to your best lap, driving aids set once for every car, wind volume, every course in Arcade, the real weight and balance of 13 cars, longer races in GT Mode (or shorter 1,000 Miles! and Formula GT), up to 99 laps in Arcade, classic events up to 1979, any car in a race already won, changing car from an event's page, a mark on the cars you own in the shops and skipping the opening movie.
- An in-game menu with four quick-save slots and a garage to repaint or restore your car (and, if you turn it on, a notice when it needs care), and a memory card manager in the launcher.
- 43 achievements for GT Mode, kept on your Mac: no account, nothing online.
- A Career page in the launcher: the 722 cars and where to get the ones you miss, what is left to win and which of your cars can enter, and your career day by day.

## You need your own game

This repository contains no game code or data. You use an ISO image of **your own** Gran Turismo 4 disc: the US version, SCUS-97328 v2.00. Before preparing, the launcher and `prep` check the image size against its volume and the SHA-256 of `CORE.GT4`, and refuse another region, revision or game, and a cut or modified image (#148). The generated C++ and the builds are translations of the game, they belong to its owners and stay only on your machine: never publish them.

## To play

You need:

- A Mac with Apple Silicon and macOS 14 or newer
- Xcode Command Line Tools: `xcode-select --install` (the app offers to install them)
- `Gran Turismo 4.app`, from the DMG

The app ships with the recompiler, the runtime, SDL2 and the rest of the engine ready to use: the preparation translates the game and compiles it with the Command Line Tools' `clang`, with no Homebrew or Rust.

1. Open `Gran Turismo 4.app` and pick your ISO on **Home**.
2. Let it **Prepare** the game. This translates and compiles it on your Mac and takes a few minutes.
3. Press **Play**.

The app is ad hoc signed, not signed by Apple. The first time, macOS refuses to open it: in **System Settings > Privacy & Security**, click **Open Anyway**. Or, in Terminal:

```bash
xattr -dr com.apple.quarantine "/Applications/Gran Turismo 4.app"
```

## Questions

**Is this an emulator?** No. An emulator such as PCSX2 translates the game's code while it runs. Here the code is translated to C++ and compiled for Apple Silicon before you play; the PS2's graphics, sound and other hardware are reimplemented in the runtime.

**Which Macs does it run on?** Apple Silicon (M1 or newer) with macOS 14 or newer. There is no version for Intel Macs, Windows or Linux.

**Which Gran Turismo 4 disc do I need?** The US version, SCUS-97328 v2.00, as an ISO of your own disc. Other regions, GT4 Online, GT4 Prologue and modified images such as the Spec II mod are not accepted.

**Does it include the game?** No, and please do not ask for it in the issues.

**Can I bring my PCSX2 save?** Yes: the launcher's Memory card page imports and exports saves in PCSX2's format.

**Do controllers work?** Yes. Buttons are mapped in the launcher, on the controller and on the keyboard.

## Documentation

| Page | What is in it |
| --- | --- |
| [Building and testing](docs/building.md) | Requirements, build, tests, the app and DMG, the repository layout |
| [Launcher](docs/launcher.md) | The player-facing app: Home, Achievements, Career, Prepare, Settings, Controls, Memory card |
| [Preparing the game](docs/prep.md) | `prep` from the command line, the kit, the exploration, quick preparation |
| [Native hooks](docs/native-hooks.md) | How changes to the game work, and each hook (widescreen, FoV, 360 camera, looser chase camera, steady first view, race HUD piece by piece, wind, Arcade courses, real car data, race length, event rules, driving aids, skip the intro, and more) |
| [GS renderer and MetalFX](docs/gs-renderer.md) | The Metal hardware renderer, the CPU reference and `gs-replay` |
| [In-game menu and controls](docs/in-game-menu.md) | The Esc menu, controller mapping and stick curves |
| [Tools](tools/README.md) | The frame gate and other helpers |

## Contributing

Bug reports, ideas and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: it covers how to report a problem, how to build, what a good change looks like and the one rule that never bends, no game data in the repository. Everyone taking part follows the [Code of conduct](CODE_OF_CONDUCT.md).

## Credits

The recompiler and the runtime come from Samir Nuri's [ps2-web-recomp](https://github.com/snuri00/ps2-web-recomp) (MIT). The MPEG decoder's VLC tables come from [Play!](https://github.com/jpd002/Play-) (BSD 2-clause). Several fixes and much of the GT4 knowledge come from [GT4Recomp](https://github.com/moesuito/gt4-staticrecomp) (MIT, João Alano and GT4Recomp contributors), the Windows recompilation of the same game: the SPU2 release fix, the license demo guard (`gt4/license.cpp`), the FoV zoom's site and rule (`gt4/fov.cpp`), the 360-degree camera's sites and rule (`gt4/camera.cpp`), the sites, formulas and scene rule for races at the screen's shape (`gt4/aspect.cpp`), the idea of the steering response curve (#165), the idea of the launcher's disc and settings checks (#148) and addresses and findings cited in the issues.

The EE FPU's multiplier, divider and square root (`runtime/include/ps2/fpu.hpp`), bit-exact with the PS2, come from [GT3 Revisited](https://github.com/matt-pulsipher/GT3-revisited)'s `ee_float` (MIT, Matthew Pulsipher and the GT3 Revisited contributors), the engine of [GT4-revisited](https://github.com/matt-pulsipher/GT4-revisited). The launcher's GT4 save editor (`launcher/src/memcard/gt4/`: the save's scrambling, its layout, and the disc's volume index and database tables it reads the license tests from) is adapted from GT4-revisited's save codec and format notes (MIT, Matthew Pulsipher and the GT4 Revisited contributors).

Sharp text reads GT4's font files (`FT01`, `font/*.fnt`) with the help of the format notes of GT3 Revisited (`docs/formats/text.md`) and GT4-revisited (`docs/formats/menu.md`), both MIT. The letters are redrawn from outline fonts that ship with macOS (Helvetica Neue and Times New Roman), which are read from your Mac when the fonts are made; nothing of them is bundled. The Outfit choice draws from Outfit (SIL Open Font License 1.1), which the launcher already bundles.

The app includes [SDL2](https://www.libsdl.org) (zlib) and [Ninja](https://ninja-build.org) (Apache 2.0); the licenses go in `Contents/Resources/kit/licenses`.

The white Ford GT40 behind the launcher's Home and Settings is a render by the London studio [INK](https://www.classicdriver.com/en/article/art/virginal-ford-gt40-low-down-not-yet-dirty), first shown by Classic Driver in 2016. It is used here with credit but without a licence from INK; if you are the author and want it removed, open an issue and it will be taken out. The Gran Turismo logo comes from Wikimedia Commons and remains a trademark of Polyphony Digital and Sony Interactive Entertainment. The launcher icons are [Lucide](https://lucide.dev) (ISC) and the font is Outfit (OFL).

Gran Turismo and PlayStation are trademarks of Sony Interactive Entertainment. This project is not affiliated with or endorsed by Sony or Polyphony Digital.

## License

MIT, see [LICENSE](LICENSE).
