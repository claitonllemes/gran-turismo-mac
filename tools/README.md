# Tools

- [`frame-gate/`](frame-gate/README.md): did this change alter any frame? Headless SHA-256 of the frames of the save
  states and GS captures against a local manifest (#142). Run it before committing a runtime or renderer change.
- [`fpu-div-oracle/`](fpu-div-oracle/README.md): rebuilds the EE FPU `div.s` pairs from the user's disc (#78).
- [`controller-cutout/`](controller-cutout/make.swift): cuts a controller photo off its white backdrop into a transparent PNG for the launcher's Controls screen (#218); the build line is in the file's header.
