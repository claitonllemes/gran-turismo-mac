# Tools

- [`frame-gate/`](frame-gate/README.md): did this change alter any frame? Headless SHA-256 of the frames of the save
  states and GS captures against a local manifest (#142). Run it before committing a runtime or renderer change.
- [`fpu-div-oracle/`](fpu-div-oracle/README.md): rebuilds the EE FPU `div.s` pairs from the user's disc (#78).
- [`resolution-line/`](resolution-line/make_line.py): generates the launcher's Video drawing (`launcher/assets/resolution-line.svg`, #215), a line that sharpens from blocks to a vector stroke.
