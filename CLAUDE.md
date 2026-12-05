# Gran Turismo 4 static recompilation: working notes

Native GT4 for macOS (Apple Silicon) by static recompilation: the game's R5900 code is translated to C++ and compiled on
the player's Mac; the rest of the PS2 is a C++ runtime that draws with Metal. Repo: `claitonllemes/gran-turismo-mac`.
Reference numbers and decisions live in issues, not here: epic #132 (gameplay options), epic #63 (hardware GS
renderer), #17 and #45 (speed numbers). Each area has its own CLAUDE.md with its rules, loaded when you work there.

## Workflow

- Solo project: commit straight to `main`. No branches, no PRs, and do not offer one. Push only when asked.
- Language: only the chat replies to the user are in Brazilian Portuguese. Everything else is in English: issues and
  comments, code, commits, docs, CLAUDE.md files. Text still in Portuguese is rewritten in English when touched.
- Every finished change gets a closed GitHub issue (labels by area: `runtime`, `recomp`, `runner`, `prep`, `launcher`,
  `packaging`, `docs`) with the commits and what was verified. If the work had no issue, open one and close it.
- Link sub-issues only through the API (`gh api .../issues/<epic>/sub_issues`), never as a list in a body.
- A change to a file another session is editing waits for that session to commit: check `git status` first.
- The user verifies every change themself. Do not launch the launcher or the game, drive their UI or take
  screenshots unless asked: build it, run the unit tests it touches, and say it is not checked in the app.
- Report outcomes as: improves / does not improve / still undecided. Read the issues that hold numbers before measuring.
- One game window or timing run at a time across all sessions. Take the lock first with
  `mkdir "$HOME/Library/Application Support/GT4/run.lock"`, write your PID to `run.lock/pid`, remove it when the run
  ends; a lock whose PID is dead is stale. While it is held, verify headless or wait. Open a window only when the check
  needs one, and say which configuration each run is before opening it.

## Reading discipline (token cost)

- Locate before reading: `grep -n` for the symbol, then read about 80 lines around it. Read a file's header comment
  before the file. Never print a whole large file, and do not read again a range already read in this session.
- A CLAUDE.md that is already loaded is never read again by hand. `docs/` files are read one section at a time
  (`grep -n "^#" docs/<file>.md`).
- Issues: read the body and only the comments you need (`gh issue view <n> --json body,title`, comments with `jq`
  slicing); never `gh issue list --limit 300` with full JSON, search with `--search` and print number and title.
- Builds and tests: show errors and the final status, not the full log (`2>&1 | tail -30`, or a grep for errors).
- Subagents only for wide searches. Brief them with file:line pointers, and ask for a short answer.

## Engineering rules

- Architecture and performance are decided up front. Before a refactor or a new subsystem, say what it improves
  (performance, correctness, maintenance) and what it does not. Moving code is not an improvement, except a split along
  a real seam (one job per file), which counts as maintenance (#289), never as speed.
- Measure only at decision points or when claiming a gain; otherwise say "expected, not measured". Design for speed by
  sound choices: no per-frame allocation, no CPU readback in the hot path, work batched on the GPU.
- Do not propose rewriting languages or the build system: C++ for recomp/runtime/runner, Objective-C++ only as the
  Metal bridge, Rust for `prep/`, `package/` and the GPUI `launcher/`, CMake for the C++ build.
- Quality target on the user's M3 Pro: 1080p locked 60 fps as the floor (GPU <= 8 ms per frame), 4K60 as the ceiling.
  Nothing above that is a target; do not mention 120 Hz / 120 fps in issues.
- Formatting: C++ / Objective-C++ through `clang-format -i` (`--dry-run --Werror` must pass on touched files), Rust
  through `cargo fmt`. A table whose rows carry meaning goes between `// clang-format off: <why>` and
  `// clang-format on`. A commit that only reformats goes into `.git-blame-ignore-revs`.
- Context files have size caps (root 6 KB, nested CLAUDE.md 8 KB), checked by the pre-commit hook in `tools/hooks/`.

## Layout

- `recomp/`: `eerecomp` (EE/R5900 to C++) and `vurecomp` (VU1 microprograms to C++).
- `runtime/`: the simulated PS2; `runtime/src/gs/hw/` the Metal renderer; `runtime/tools/gs_replay.cpp` is `gs-replay`.
- `runner/`: `gt4-run` window, audio, controller and the in-game menu (SDL2 + CAMetalLayer).
- `gt4/`: native hooks in C++, listed by address in `gt4/hooks/<disc code>.txt`.
- `prep/` (Rust): reads the ISO, translates, explores, compiles the game. `package/` (Rust): `.app` and DMG.
  `launcher/` (Rust, GPUI): the player-facing UI. `docs/`: how each part works, read on demand.

## Build and run

```bash
cmake -S . -B build -G Ninja && cmake --build build      # eerecomp, vurecomp, gs-replay, static libs
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"   # translate + compile, ~3-4 min
cargo test --manifest-path prep/Cargo.toml
cargo deny --manifest-path prep/Cargo.toml check            # also package/, launcher/; policy in deny.toml
cargo run --release --manifest-path package/Cargo.toml   # .app and DMG under build/package/
(cd launcher && cargo run)
```

The installed game lives in `~/Library/Application Support/GT4/` (the player's folder: never write a folder of your
own into it, #276). Development output that must outlive the session goes to `GT4-dev/`; throwaway output to the
scratchpad. `PS2_SPEED_LOG=1` prints fps/CPU/GPU once a second. zsh: write `${f}:cross`, not `$f:cross`.

## Never commit or publish

ISO/CHD images, memory cards, `generated/` C++, builds and anything translated from the game: it belongs to the game's
owners and stays on the user's machine (`.gitignore` covers it; do not work around it). `bloodborne-runtime` (a PS4
Metal renderer, GPL-2.0-or-later) is a source of ideas only; never copy its code into this MIT repo.
