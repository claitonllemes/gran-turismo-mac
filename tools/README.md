# Tools

- [`frame-gate/`](frame-gate/README.md): did this change alter any frame? Headless SHA-256 of the frames of the save
  states and GS captures against a local manifest (#142). Run it before committing a runtime or renderer change.
- `build/lut-check` (`runtime/tools/lut_check.cpp`): the window pass's colour LUT (#246) on dumped frames, headless.
  `lut-check --write-test-luts <dir>` writes identity, warm and black-and-white 33-point test LUTs (never commit them);
  `lut-check <file.cube> <frame.ppm>... [--size WxH] [--amount percent] [--out dir]` fits each frame with and without
  the LUT and counts the pixels that differ (an identity LUT at 100% must give 0).
