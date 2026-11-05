# Gran Turismo 4 static recompilation: working notes

## Engineering rules

- Architecture and performance are decided up front, not patched after. Before a refactor or a new subsystem, say what it
  improves (performance, correctness, maintenance) and what it does not. A change that only moves code around is not
  an improvement, and is reported as such.
- Measuring is not a step of every change. Design for performance by sound choices (no per-frame allocation, no CPU
  readback in the hot path, work batched on the GPU) and keep going. Measure only at decision points (an issue whose
  goal is speed, a go/no-go such as #56) or when about to claim a gain. Without a measurement, do not claim a
  gain: say "expected, not measured". Reference numbers live in issues #17 and #45; read them before measuring.
- A change that touches a file another session is editing waits for that session to commit. Check
  `git status` for unknown modifications before editing shared files such as `runtime/src/gs/hw/draw.mm`.
- Every finished change gets a closed GitHub issue with the commits and what was verified.

## GS renderer on Metal: facts that decide design choices

- The host code is Objective-C++ (`.mm`, ARC) because the Metal API only has Objective-C and Swift interfaces. It
  stays C++/Objective-C++; it is not rewritten in Rust.
- Rust is `launcher/` (GPUI), `prep/` and `package/`. It was never the GS compute: the compute renderer is C++
  (`gpu.cpp`) over the prebuilt wgpu-native, with WGSL shaders. wgpu-native, WGSL and the compute renderer are removed
  together in #62; the Rust programs stay.
- Shaders are MSL, compiled at run time with `newLibraryWithSource` on a worker thread, and the pipelines are cached in
  a `MTLBinaryArchive` keyed by the source hash (`runtime/src/gs/hw/metal.mm`), so the compile cost is paid once per
  source change. This is decided in epic #63: the player's Mac needs only the Command Line Tools, which have no
  `metal` compiler, so there is no offline `.metallib`.
- MSL stays in raw strings inside the `.mm` files. Moving it to `.metal` files embedded by CMake (like the WGSL) was
  considered on 2026-11-05 and judged an editing convenience only, with no performance gain. Revisit for `draw.mm`
  once its MSL has grown with textures (#58).
