# Contributing

Thanks for wanting to help. This project turns Gran Turismo 4 into a native macOS game by static recompilation. It is small and it moves fast, so this page is short on process and long on what actually matters.

## The one rule: no game data

GT4 belongs to Sony Interactive Entertainment and Polyphony Digital. Nothing derived from the game goes into the repository, an issue, a pull request or a comment, ever:

- ISO, CHD and other disc images, and anything extracted from them
- Memory cards (`*.ps2`) and save states
- Generated C++ (`generated/`) and builds of the game
- GS captures and frame dumps of the game, unless they are a small crop that you are sure shows nothing but the bug
- Disassembly or decompilation of game code beyond the addresses, instruction words and short notes a hook needs

`.gitignore` already covers the files above; do not work around it. If a bug needs data to reproduce, describe how to get it from your own disc instead of attaching it. A pull request that adds game data is closed, and the data is removed from the history.

Also do not copy code from projects with an incompatible license. `bloodborne-runtime` (a PS4 Metal renderer, GPL-2.0-or-later) is a source of ideas only; this repository is MIT.

## Ways to help

- **Test and report.** Play the game, break it, and open an issue. Reports that name the exact car, track and screen are the most useful ones.
- **Find the game's secrets.** Many options are a few instructions at a known address (see [Native hooks](docs/native-hooks.md)). Addresses, formulas and how GT4 behaves are valuable even without a patch.
- **Fix or improve the code.** Pick an issue, say so in a comment so nobody duplicates it, and open a pull request.
- **Improve the docs.** Anything in `docs/` or the README that confused you is a bug.

Look at the open [issues](https://github.com/claitonllemes/gran-turismo-mac/issues) first; labels tell the area: `runtime`, `recomp`, `runner`, `prep`, `launcher` and `packaging`.

## Reporting a bug

In the launcher, press **Report a Problem**: it is in Settings, Support, in the app's menu, and on the message that shows when the installation fails or the game stops. It opens the **Bug report** form with your Mac, macOS, compiler, app version, disc, settings and the error already filled in, and shows the logs' `.zip` in Finder. What is left for you:

- Say what you did, what you expected and what happened. Name the car, track and screen if it is in the game
- Drag the `.zip` to the form. Your home folder and user name are taken out of every file; read it before attaching

If the launcher does not open, fill in the [form](https://github.com/claitonllemes/gran-turismo-mac/issues/new?template=bug_report.yml) by hand. For a wrong picture, saying whether it also happens with `PS2_GS=cpu` (the CPU reference renderer) helps, but is not needed.

A crash, a hang, a wrong picture and a sound problem are each worth their own issue.

## Suggesting something

Open an issue with the **Feature request** form. Say what you want to be able to do, not only how to build it, and say whether the game already has it somewhere (an option, a hidden code, another version). Changes that touch the game's behaviour are off by default or behind a launcher or in-game menu option, and with the option off the game must be unchanged.

## Setting up

Follow [Building and testing](docs/building.md). In short, you need a Mac with Apple Silicon, macOS 14 or newer, the Xcode Command Line Tools, CMake, Ninja and Rust, and a US GT4 ISO (SCUS-97328 v2.00) of your own.

```bash
cmake -S . -B build -G Ninja && cmake --build build
cargo test --manifest-path prep/Cargo.toml
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"
(cd launcher && cargo run)
```

To try a new runtime without touching your installed game, relink the installed game's objects against copies of the `build/lib*.a` libraries placed in a folder whose path has no spaces (a checkout in a folder with a space in its name trips the link step): `tools/relink.sh <folder>` does it and writes `<folder>/gt4-run`.

## Where things live

| Area                                    | Folder      | Language                       |
| --------------------------------------- | ----------- | ------------------------------ |
| Recompiler (EE and VU1 to C++)          | `recomp/`   | C++                            |
| Simulated PS2 and the GS renderer       | `runtime/`  | C++ and Metal Shading Language |
| Window, audio, controller, in-game menu | `runner/`   | C++ and Objective-C++          |
| Changes to the game                     | `gt4/`      | C++                            |
| Preparation (ISO, translate, compile)   | `prep/`     | Rust                           |
| App and DMG                             | `package/`  | Rust                           |
| Player-facing UI                        | `launcher/` | Rust with GPUI                 |
| Helper scripts                          | `tools/`    | shell and Python               |

Languages and the build system are settled: C++ with CMake for the engine, Rust for `prep/`, `package/` and `launcher/`. A pull request that rewrites one in another language will not be merged.

## Making a change

1. **Open or pick an issue first** for anything bigger than a typo, so the approach is agreed before you spend the time. Say what the change improves (performance, correctness or maintenance) and what it does not. A change that only moves code around is not an improvement.
2. **Fork, then branch** from `main`. Keep one change per pull request.
3. **Build and test.** `cargo test --manifest-path prep/Cargo.toml` for `prep/`. For a change to the runtime or the renderer that should not alter the picture, run the [frame gate](tools/frame-gate/README.md): it must report 0 changed frames. If it should alter the picture, say which frames and why.
4. **Say what you verified**, and what you did not. "Builds, not checked in the app" is an honest and welcome answer; a claim without a check is not.
5. **Open the pull request** against `main` and fill in the template.

### Performance

The target on an M3 Pro is 1080p at a locked 60 fps as the floor (GPU time at most 8 ms per frame) and 4K at 60 fps as the ceiling. Design for it up front: no per-frame allocation, no CPU readback in the hot path, work batched on the GPU. Do not claim a speed-up without a measurement; if you have not measured, write "expected, not measured". Reference numbers are in #17 and #45. Run one timing at a time, since two runs on the same Mac spoil each other's numbers.

### Hooks and the game's code

Changes to the game are hooks in `gt4/`, not memory patches, because the game's code is already compiled C++. A hook is listed in `gt4/hooks/<disc code>.txt` as `address instruction name`, and a changed hook needs a new preparation. Document every new option in [Native hooks](docs/native-hooks.md) and, when it has a menu row, in [In-game menu and controls](docs/in-game-menu.md). Put the addresses you found in the issue.

## Style

- Run `clang-format -i` on the C++ and Objective-C++ files you change (the repository's `.clang-format`); for Rust, `cargo fmt` and no `cargo clippy --all-targets` warnings (each crate's `[lints]` table adds the levels beyond clippy's defaults). Set `git config blame.ignoreRevsFile .git-blame-ignore-revs` so `git blame` skips the formatting-only commits.
- A change to a Rust crate's dependencies passes `cargo deny --manifest-path <crate>/Cargo.toml check` (install with `cargo install --locked cargo-deny`). The policy is in [deny.toml](deny.toml): RustSec advisories, licenses compatible with MIT, crates.io only. An advisory we accept goes into its `ignore` list with the reason.
- English everywhere: code, comments, commit messages, issues, docs.
- Comments say why, not what. Names carry the what.
- Launcher texts and buttons never end in an ellipsis.
- Commit messages: a short subject in the imperative with the area first (`Runtime: ...`, `Launcher: ...`, `Prep: ...`) and the issue number at the end, like `Runner: in-game menu in sections (#207)`. The body says what was verified.

## After you open the pull request

A maintainer reads it, may ask for changes, and merges it when it is ready. Small, focused pull requests with a clear description are reviewed first. If a pull request sits for more than a week without an answer, ping it.

## Conduct

Everyone taking part follows the [Code of conduct](CODE_OF_CONDUCT.md): be kind, be specific, say what you did and did not check, and keep piracy out of the project.

## License

By contributing you agree that your work is licensed under the [MIT License](LICENSE), like the rest of the repository.
