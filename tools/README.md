# Tools

- `issue`: short issue reads (#292). `tools/issue <n> [-c N] [--full]` prints title, state, labels, parent epic,
  body, the last N comments (default 5, each trimmed to 1200 characters) and the open sub-issues;
  `tools/issue list [-s open|closed|all] [-l label] [-n max] [terms]` prints number, state and title.
- `build`: quiet builds and tests (#292). `tools/build [cpp|prep|launcher|package|test|test-prep|test-launcher|fmt]`
  prints one line per step (time, warnings, test totals); a failed step prints its error lines and the path of its
  full log (`$TMPDIR/gt4-build/<step>.log`, or `$GT4_BUILD_LOGS`). `tools/build run <label> -- <command>` for others.
  `fmt` checks clang-format and cargo fmt on the files changed since HEAD.
- `relink.sh`: `tools/relink.sh [--force] <dir>` links the installed game's objects against this checkout's
  `build/lib*.a` into `<dir>/gt4-run` (the dir must have no spaces), refusing when a kit header the game includes
  differs from `runtime/include/ps2` unless `--force` (#142, #292). The frame gate uses it.
- `pgo.sh`: `tools/pgo.sh <dir> [<out.profdata>]` collects the runtime's profile again from three windowed runs (#369);
  when to do it is in [`docs/building.md`](../docs/building.md), "The runtime's profile".
- `token-audit`: where the context of this repo's Claude Code sessions went (#289, #292): fixed cost per session,
  tool results by tool, Bash output by kind, biggest results, files read 3+ times, nested CLAUDE.md loads and
  subagents. Reads only the local transcripts, writes nothing. `tools/token-audit [--since D] [--until D]`.
- Project skills in `.claude/skills/` (loaded only when used): `close-issue` (closing comment and the epic's body),
  `relink` (relink and a headless run under the run lock), `frame-gate` (run it and read the result), `grilling`.
- `context-size.sh`: size caps of the context files (root `CLAUDE.md` 6 KB, nested `CLAUDE.md` 8 KB, Claude's
  memory index 3 KB as a warning), read from the git index (#290). `hooks/pre-commit` runs it; enable it once per clone
  with `git config core.hooksPath tools/hooks`.
- [`frame-gate/`](frame-gate/README.md): did this change alter any frame? Headless SHA-256 of the frames of the save
  states and GS captures against a local manifest (#142). Run it before committing a runtime or renderer change.
- `build/lut-check` (`runtime/tools/lut_check.cpp`): the window pass's colour LUT (#246), saturation (#253) and effects (#252) on dumped frames, headless.
  `lut-check --write-test-luts <dir>` writes identity, warm and black-and-white 33-point test LUTs (never commit them);
  `lut-check <file.cube | off> <frame.ppm>... [--size WxH] [--amount percent] [--saturation percent] [--contrast percent] [--out dir]` fits each
  frame with and without the LUT and the saturation (#253) and counts the pixels that differ (an identity LUT at 100% must give 0).
  `--sharpen`, `--vignette`, `--grain`, `--crt` (0-100) add the effects (#252), `--lines` sets the display's GS lines for the scanlines
  (default 448), and `--time N` prints the GPU time of one plain and one graded pass over N passes. Take the run lock for `--time`.
