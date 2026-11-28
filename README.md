# Gran Turismo 4 for macOS

Native Gran Turismo 4 on macOS (Apple Silicon) by static recompilation: the game's code is translated to C++ and compiled on your Mac, and the rest of the PS2 is reimplemented by a C++ runtime that draws with Metal.

> **Work in progress.** What is open and what is done lives in the [issues](https://github.com/claitonllemes/gran-turismo-mac/issues). The original plan is [epic #1](https://github.com/claitonllemes/gran-turismo-mac/issues/1) and the gameplay options are [epic #132](https://github.com/claitonllemes/gran-turismo-mac/issues/132), both closed.

## What you get

- A launcher that picks your ISO, prepares the game and plays it, with no command line.
- A hardware renderer on Metal: 1080p, 1440p or 4K, with optional MetalFX.
- Widescreen, 480p races, and races that fill a 16:10 screen.
- Gameplay options the PS2 never had: full trigger range, steering curve, FoV zoom, a 360-degree chase camera and wind volume.
- An in-game menu with four quick-save slots, and a memory card manager in the launcher.

## The launcher

<table>
  <tr>
    <td width="50%"><img src="docs/images/launcher-home.webp" alt="Home: Ready to race, with the Play button"><br><sub><b>Home</b>: pick the ISO, prepare the game and press Play.</sub></td>
    <td width="50%"><img src="docs/images/launcher-controls.webp" alt="Controls: the Xbox One controller mapped to the PS2 buttons"><br><sub><b>Controls</b>: every button of an Xbox or PS5 controller, with the PS2 button it presses.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/launcher-memory-card.webp" alt="Memory card: slot 1 with its saves, backups and import"><br><sub><b>Memory card</b>: saves, backups, import and export.</sub></td>
    <td width="50%"><img src="docs/images/launcher-game.webp" alt="Game: the installed disc, build and storage in use"><br><sub><b>Game</b>: the installed disc and build, and where the storage goes.</sub></td>
  </tr>
</table>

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

## Documentation

| Page | What is in it |
| --- | --- |
| [Building and testing](docs/building.md) | Requirements, build, tests, the app and DMG, the repository layout |
| [Launcher](docs/launcher.md) | The player-facing app: Home, Prepare, Settings, Controls, Memory card |
| [Preparing the game](docs/prep.md) | `prep` from the command line, the kit, the exploration, quick preparation |
| [Native hooks](docs/native-hooks.md) | How changes to the game work, and each hook (widescreen, FoV, 360 camera, wind, and more) |
| [GS renderer and MetalFX](docs/gs-renderer.md) | The Metal hardware renderer, the CPU reference and `gs-replay` |
| [In-game menu and controls](docs/in-game-menu.md) | The Esc menu, controller mapping and stick curves |
| [Tools](tools/README.md) | The frame gate and other helpers |

## Contributing

Bug reports, ideas and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: it covers how to report a problem, how to build, what a good change looks like and the one rule that never bends, no game data in the repository. Everyone taking part follows the [Code of conduct](CODE_OF_CONDUCT.md).

## Credits

The recompiler and the runtime come from Samir Nuri's [ps2-web-recomp](https://github.com/snuri00/ps2-web-recomp) (MIT). The MPEG decoder's VLC tables come from [Play!](https://github.com/jpd002/Play-) (BSD 2-clause). Several fixes and much of the GT4 knowledge come from [GT4Recomp](https://github.com/moesuito/gt4-staticrecomp) (MIT, João Alano and GT4Recomp contributors), the Windows recompilation of the same game: the SPU2 release fix, the license demo guard (`gt4/license.cpp`), the FoV zoom's site and rule (`gt4/fov.cpp`), the 360-degree camera's sites and rule (`gt4/camera.cpp`), the sites, formulas and scene rule for races at the screen's shape (`gt4/aspect.cpp`), the idea of the steering response curve (#165), the idea of the launcher's disc and settings checks (#148) and addresses and findings cited in the issues.

The app includes [SDL2](https://www.libsdl.org) (zlib) and [Ninja](https://ninja-build.org) (Apache 2.0); the licenses go in `Contents/Resources/kit/licenses`.

Gran Turismo and PlayStation are trademarks of Sony Interactive Entertainment. This project is not affiliated with or endorsed by Sony or Polyphony Digital.

## License

MIT, see [LICENSE](LICENSE).
