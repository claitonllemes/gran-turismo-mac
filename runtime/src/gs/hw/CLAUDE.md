# GS renderer on Metal: rules a change must keep

Loaded when working in `runtime/src/gs/hw/` (epic #63). Rules only. How each part works is in
`docs/gs-renderer.md`, section "How the hardware renderer works": find a section with
`grep -n "^### " docs/gs-renderer.md` and read only that one. Numbers and reasoning live in the issue named there.

## Where things are (#261)

- `draw.hpp` is the interface. `draw_state.hpp` is private to the `draw*.mm` files. A function another `draw*.mm`
  calls is declared there under its file's heading; everything else stays in its file (`hwdraw::detail`).
- `draw.mm` entry points; `draw_batch.mm` batches, `settle`; `draw_prim.mm` `draw_metal`, `draw_fast`;
  `draw_atlas.mm` atlas schedule; `draw_textures.mm` texture planning; `draw_clut.mm` CLUTs; `draw_texdump.mm`
  texture dump; `draw_targets.mm` target table, page loads, conversions, write-backs; `draw_frame.mm` command
  buffers, encoders, `stage_alloc`, reports; `draw_pipelines.mm` pipelines and archive; `draw_tone.mm` colour-tile
  loop; `draw_flares.mm` lamp visibility loop (#409); `draw_accum.mm` GT4's jittered supersampling drawn once; `draw_shaders.mm` MSL; `metal.mm` presents;
  `replace.mm` replacements; `proto*.mm` the `gs-replay --metal` prototype (#56), shared state in `proto_state.hpp`.

## Invariants

- Metal 3 floor (M1+/Apple7, macOS 14); no Metal 4, no metal-cpp; host code is Objective-C++ (ARC). MSL stays in raw
  strings, compiled at run time (the player's Mac has no `metal` compiler), pipelines cached in the binary archive.
- The drawing thread never compiles: ubershaders exist before the first draw, specialised pipelines build on workers.
- **Bump `kKeyLayout` whenever `PipeKey::pack()` changes.**
- **A new write site must call `wrote()`**, or a write-back may read the target before that write.
- **Anything that records other GPU work flushes the batch first** (`blit_enc`, `pass_enc`, `draw_enc`, `stage_alloc`,
  `submit`).
- Nothing per primitive may allocate or touch kilobytes (~17-20k primitives per race frame): hazards go straight into
  `def_w` / `def_r` / `def_cw` with `rect_hits` / `rect_mark`, never a `BlockSet` per draw; counters use integer keys.
- The CPU rasteriser is out of game runs: CPU work that reads GS memory writes back what it needs first (`Back::Read`).
  A new reader of GS memory also settles the debts on what it reads (`settle_owed*`, #346).
- A texture is made once per key and never written again; texture keys use page versions, never a per-draw hash. A
  `TexEntry *` is good only within its draw: `evict_textures` frees old ones at vblank (#366).
- **Nothing stays autoreleased** (#366): the render thread has no pool around it. A function returning a Metal object is
  `NS_RETURNS_RETAINED`; descriptors and encoders made outside a pool get an `@autoreleasepool`.
- A state save writes every page back first, so a state is 1x GS memory and loads at any scale and renderer.
- Overlapping two-variant (AFAIL) primitives stay pass then fail per primitive; only primitives sharing no sample pair.
- GT4-specific shortcuts (colour-tile loop, Z-less ZBUF decode) must prove themselves against raster.cpp's rules.
  One that departs from the GS picture by the user's choice (jittered supersampling drawn once, #347) stays out of
  checked runs and 1x, and keeps a switch to draw the GS's way.
- Window pass effects run after read-out: dumps, gs-replay and the frame gate never see them.

## Before optimising

- GPU time follows fragment work in scene passes and chains of small dependent passes. Draw calls, command-buffer
  splits and slots in flight were each cut with no GPU gain (#91, #107, #237). A pass costs ~20 us fixed: count passes
  only where they form a chain. A split scene pass costs far more (#298): never end it for a commit.
- Fewer sync points save nothing while one remains: compare ms per frame, not wait counts (#101, #102).
- Headless GPU busy follows the GPU clock (DVFS): compare the same passes' fragment time, not busy (#237). Replay
  medians are noisy; use headless game runs from a state (#129).
- Already tried and not kept: see "Tried and not kept" at the end of `docs/gs-renderer.md`. Read it before proposing
  a speed change.

## Checking a change

- Correctness at 1x: `build/gs-replay <capture> --renderer hw` checks every draw against the CPU renderer. Target:
  within 2 per channel, every pixel beyond that listed with its cause. Options and `PS2_HW_*` diagnostics are listed
  in the doc's "Testing and measuring" section.
- "No visible change": `tools/frame-gate/frame-gate.sh` (`cmp` of dumped frames, sync pipelines). Update its manifest
  when a change is meant. Async pipeline runs are not reproducible; dumps for `cmp` use `sync`.
- Draws left to the CPU (`PS2_HW_STALE=1`) should stay 0.

## Kill switches

A switch that only restores a replaced path is removed once the new path is validated and the frame gate covers it
(#260). A switch stays only with a reason written next to it in the doc.

## Known issue

`MTL_SHADER_VALIDATION=1` crashes in the `metal.mm` worker build (unexplored).
