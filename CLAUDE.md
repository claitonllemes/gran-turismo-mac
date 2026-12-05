# Gran Turismo 4 static recompilation: working notes

Native GT4 for macOS (Apple Silicon) by static recompilation: the game's R5900 code is translated to C++ and compiled on
the player's Mac; the rest of the PS2 is a C++ runtime that draws with Metal. The GitHub repo is
`claitonllemes/gran-turismo-mac`. Reference numbers and decisions live in issues, not here: epic #132 (gameplay
options) is the current one, epic #63 (hardware GS renderer, closed 2026-11-20) holds the renderer's decisions and
numbers, #17 and #45 hold the speed numbers.

## Workflow

- Solo project: commit straight to `main`. No branches, no PRs, and do not offer one. Push only when asked.
- Language: only the chat replies to the user are in Brazilian Portuguese. Everything else is in English, with no
  exceptions: GitHub issues and comments, code and comments, commit messages, README and docs, CLAUDE.md files. When
  touching a file or issue that still has Portuguese text, write the new text in English.
- Every finished change gets a closed GitHub issue (labels by area: `runtime`, `recomp`, `runner`, `prep`, `launcher`,
  `packaging`) with the commits and what was verified. If the work had no issue, open one and close it.
- Link sub-issues only through the API (`gh api repos/{owner}/{repo}/issues/<epic>/sub_issues`). Never write a
  "Sub-issues" list in the body of an epic or issue: GitHub already shows it.
- A change that touches a file another session is editing waits for that session to commit. Check `git status` for
  unknown modifications before editing shared files such as `runtime/src/gs/hw/draw_state.hpp`.
- The user verifies every change themself. Do not launch the launcher or the game, drive their UI or take
  screenshots to check a change unless the user asks for it: build it (and run the unit tests it touches), then hand
  it over saying it is not checked in the app.
- Report outcomes as: improves / does not improve / still undecided. Do not run test after test; read the issues that
  already hold numbers before measuring. Before opening a game window on the user's screen, say which configuration
  each run is.
- One game window or timing run at a time across all sessions. Parallel windowed `gt4-run`s, speed measurements and
  `gs-replay` timing runs share the CPU and GPU: they make the Mac stutter and spoil each other's numbers. Take the lock
  first with `mkdir "$HOME/Library/Application Support/GT4/run.lock"` (it fails while another session holds it), write
  your PID to `run.lock/pid`, and remove the directory when the run ends; a lock whose PID is dead is stale. While it
  is held, verify headless (`--frames-dir`, `gs-replay` correctness checks) or wait. Open a window only when the check
  needs one (presentation, pacing, the user asked to see it); correctness is checked on dumped frames.

## Engineering rules

- Architecture and performance are decided up front, not patched after. Before a refactor or a new subsystem, say what it
  improves (performance, correctness, maintenance) and what it does not. A change that only moves code around is not
  an improvement, and is reported as such.
- Measuring is not a step of every change. Design for performance by sound choices (no per-frame allocation, no CPU
  readback in the hot path, work batched on the GPU) and keep going. Measure only at decision points (an issue whose
  goal is speed, a go/no-go such as #56) or when about to claim a gain. Without a measurement, do not claim a
  gain: say "expected, not measured". Reference numbers live in issues #17 and #45; read them before measuring.
- Do not propose rewriting languages or the build system. C++ for recomp/runtime/runner, Rust for `prep/`, `package/`
  and the GPUI `launcher/`, CMake for the C++ build.
- Quality target on the user's M3 Pro: 1080p locked 60 fps as the floor (GPU <= 8 ms per frame), 4K60 as the ceiling.
  Nothing above that is a target; do not mention 120 Hz / 120 fps in issues.
- Formatting: every C++ / Objective-C++ change goes through `clang-format -i` (the root `.clang-format`, #268), the
  same way the Rust crates go through `cargo fmt`. `clang-format --dry-run --Werror` must pass on the files you touch.
  A table whose rows carry meaning goes between `// clang-format off: <why>` and `// clang-format on`. A commit that
  only reformats goes into `.git-blame-ignore-revs`.

## Layout

- `recomp/`: `eerecomp` (EE/R5900 to C++) and `vurecomp` (VU1 microprograms to C++).
- `runtime/`: the simulated PS2. `runtime/src/gs/` is the GS: `raster.cpp` (CPU reference, `PS2_GS=cpu`), `hw/`
  (Metal hardware renderer, the only GPU one since #62; see its own CLAUDE.md). `runtime/tools/gs_replay.cpp`
  is `gs-replay`.
- `runner/`: `gt4-run` window, audio, controller and the in-game menu (SDL2 + CAMetalLayer).
- `gt4/`: native hooks in C++ (`widescreen.cpp`, `video.cpp`) listed by address in `gt4/hooks/<disc code>.txt`.
- `prep/` (Rust): reads the ISO, translates, explores, compiles the game. `package/` (Rust): builds the `.app` and DMG.
  `launcher/` (Rust, GPUI): the player-facing UI.

## Build and run

```bash
cmake -S . -B build -G Ninja && cmake --build build      # eerecomp, vurecomp, gs-replay, static libs
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"   # translate + compile the game, ~3-4 min
cargo test --manifest-path prep/Cargo.toml
cargo deny --manifest-path prep/Cargo.toml check            # also package/, launcher/; policy in deny.toml
cargo run --release --manifest-path package/Cargo.toml   # .app and DMG under build/package/
(cd launcher && cargo run)
```

The installed game lives in `~/Library/Application Support/GT4/` (`build/`, `kit/`, `states/`, `captures/`,
`memcard.ps2`, `launcher.json`). `PS2_SPEED_LOG=1` prints fps/CPU/GPU once a second with a window.
That folder is the player's: the launcher's storage bar counts everything in it. Development output that must outlive
the session (frame-gate references, source pictures such as the GT Mode map in `menu-background/`, evaluation
captures) goes to `~/Library/Application Support/GT4-dev/`; throwaway output goes to the scratchpad. Never write a
folder of your own into `GT4/` (#276).

## Pitfalls that already cost time

- The repo path has a space. To test a new runtime, relink the installed game objects against copies of `build/lib*.a`
  placed in a path without spaces (in the scratchpad), instead of touching the install.
- Changes to the game are hooks in `gt4/` plus a `prep` run. `--patches` does not affect recompiled code (constants are
  baked in). Temporary diagnostic hooks need a rebuild each time; revert them with `git checkout -- gt4/ runtime/` and
  rebuild so the installed game is clean.
- Reverse engineering GT4 code: REA/Ghidra cannot read R5900 (removed 2026-11-05, do not suggest it again). Use the
  recompiler's decoding, `PS2_DUMP`, `PS2_WATCH=hexaddr,hexlen` (inside callees the pc is stale, use ra) and diagnostic
  hooks.
- Speed measurements: a game launched from a shell is not frontmost and runs slow (App Nap, occluded surface skips
  presents), so windowed fps is unreliable. Use a save state at frame 5300 (about 35 s per run) with
  `--load-state`, or headless GPU time per encoder with `gs-replay <capture> --renderer hw --hw-game` and
  `PS2_HW_ETIME=1`. Runs with synchronous pipelines are deterministic, so `cmp` of dumped frames
  proves "no visible change": `tools/frame-gate/frame-gate.sh` does it for all states, captures and the recorded Tsukuba lap in ~4.5 min (#142, #146). `--frames-dir` needs an existing directory.
- `gt4-run` lives in `build/GT4.app/Contents/MacOS/gt4-run`, with the launcher's identifier: macOS 27 keeps the
  controller's Home button unless the app is in System Settings' Home Button Overrides (#120). On a cold cache the hw
  ubershaders take minutes to compile; the renderer's binary archive in `~/Library/Caches/GT4` makes that a 2 s start,
  so do not rely on Metal's per-app shader cache (a second process under one identifier gets an empty one).
  A Home press reaches the system only as a single press; rapid presses do not trigger it, so test with single presses.
- zsh treats `$f:cross` as a modifier: write `${f}:cross`.

## Never commit or publish

ISO/CHD images, memory cards, `generated/` C++, builds and anything translated from the game: it belongs to the game's
owners and stays on the user's machine (`.gitignore` covers it; do not work around it). `bloodborne-runtime` (a PS4
Metal renderer, GPL-2.0-or-later) is a source of ideas only; never copy its code into this MIT repo.
