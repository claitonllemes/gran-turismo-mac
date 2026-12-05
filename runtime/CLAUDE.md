# Runtime (the simulated PS2): rules

Loaded when working in `runtime/`. The GS hardware renderer has its own rules in `runtime/src/gs/hw/CLAUDE.md`.

## Map

- `src/` EE side (kernel, system, memory, DMAC, VIF, VU micro, COP, dispatch, disc); `src/iop/` IOP, SIF and the
  IOP libraries; `src/ipu/` movies; `src/gs/` the GS (`gs.cpp` registers and the render thread, `transfer.cpp` GS memory and transfers, `display.cpp`
  read-out, `raster.cpp` CPU reference, `hw/` Metal renderer);
  `include/ps2/` shared headers (`fpu.hpp`, `vu.hpp`); `tools/` `gs-replay` and other test tools.

## Rules

- EE FPU: `fp::ee_mul` / `ee_div` / `ee_sqrt` / `ee_rsqrt` in `include/ps2/fpu.hpp` are bit-exact (#226; the 592
  license replays pass the game's own check). VU0/VU1 still use `fp::mul/div/sqrt/rsqrt`. Do not revisit FPU
  rounding for replay or license problems unless that check regresses.
- No per-frame allocation and no CPU readback in the hot path; reference speed numbers are in #17 and #45.
- Reverse engineering: `PS2_DUMP`, `PS2_WATCH=hexaddr,hexlen` (inside callees the pc is stale, use ra), the
  recompiler's decoding and temporary diagnostic hooks. REA/Ghidra cannot read R5900: do not suggest them.

## Testing a new runtime

The repo path has a space. Relink the installed game against `build/lib*.a` in the scratchpad with
`tools/relink.sh` (relink skill), never touch the install. Correctness is checked headless on dumped frames
(`--frames-dir` needs an existing directory); `tools/frame-gate/frame-gate.sh` proves "no visible change" (~4.5 min).
Speed: a save state at frame 5300 with `--load-state` (~35 s per run), or headless GPU time per encoder with
`gs-replay <capture> --renderer hw --hw-game` and `PS2_HW_ETIME=1`. Any timing or windowed run takes the run lock
first (root CLAUDE.md).
