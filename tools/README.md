# Tools

- `context-size.sh`: size caps of the context files (root `CLAUDE.md` 6 KB, nested `CLAUDE.md` 8 KB, Claude's
  memory index 3 KB as a warning), read from the git index (#290). `hooks/pre-commit` runs it; enable it once per clone
  with `git config core.hooksPath tools/hooks`.
- [`frame-gate/`](frame-gate/README.md): did this change alter any frame? Headless SHA-256 of the frames of the save
  states and GS captures against a local manifest (#142). Run it before committing a runtime or renderer change.
- `build/lut-check` (`runtime/tools/lut_check.cpp`): the window pass's colour LUT (#246), saturation (#253) and effects (#252) on dumped frames, headless.
  `lut-check --write-test-luts <dir>` writes identity, warm and black-and-white 33-point test LUTs (never commit them);
  `lut-check <file.cube | off> <frame.ppm>... [--size WxH] [--amount percent] [--saturation percent] [--out dir]` fits each
  frame with and without the LUT and the saturation (#253) and counts the pixels that differ (an identity LUT at 100% must give 0).
  `--sharpen`, `--vignette`, `--grain`, `--crt` (0-100) add the effects (#252), `--lines` sets the display's GS lines for the scanlines
  (default 448), and `--time N` prints the GPU time of one plain and one graded pass over N passes. Take the run lock for `--time`.
