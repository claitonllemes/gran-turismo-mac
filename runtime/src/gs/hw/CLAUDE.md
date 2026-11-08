# GS renderer on Metal: facts that decide design choices

Loaded when working in `runtime/src/gs/hw/` (epic #63). The renderer is hardware-rasterized: a Metal 3 API floor
(M1+/Apple7, macOS 14), its own `MTLDevice`, queue and `CAMetalLayer`.

- The host code is Objective-C++ (`.mm`, ARC) because the Metal API only has Objective-C and Swift interfaces. It
  stays C++/Objective-C++; it is not rewritten in Rust.
- Rust is `launcher/` (GPUI), `prep/` and `package/`. It was never the GS compute: the compute renderer is C++
  (`gpu.cpp`) over the prebuilt wgpu-native, with WGSL shaders. wgpu-native, WGSL and the compute renderer are removed
  together in #62; the Rust programs stay. Until then the compute renderer is the reference at any scale; afterwards
  `raster.cpp` (CPU, 1x) is the reference behind `PS2_GS=cpu`.
- Shaders are MSL, compiled at run time with `newLibraryWithSource` on a worker thread, and the pipelines are cached in
  a `MTLBinaryArchive` keyed by the source hash (`metal.mm`), so the compile cost is paid once per source change. This
  is decided in epic #63: the player's Mac needs only the Command Line Tools, which have no `metal` compiler, so there
  is no offline `.metallib`.
- MSL stays in raw strings inside the `.mm` files. Moving it to `.metal` files embedded by CMake (like the WGSL) was
  considered on 2026-11-05 and judged an editing convenience only, with no performance gain. Revisit for `draw.mm`
  once its MSL has grown with textures (#58).
- Design: ubershader plus specialized pipelines (no stutter), raw GS vertices in a shared ring converted in the vertex
  shader, textures decoded on the GPU then blitted into private compressed textures, per-axis internal scale. Metal 4
  was rejected (its gains are CPU/compile side; the renderer is GPU-bound).
- Accuracy at 1x: within 2 per channel of the reference, every pixel beyond that listed with its cause.
- A render pass costs about 20 us fixed on the M3 Pro, so pass count dominates: record the whole frame and use the atlas
  schedule for small fully redrawn targets (#56).
- GT4 runs interlaced 640x224 fields in menus and 640x448 progressive in races (`--progressive`); 480i/480p are the
  game's internal modes, not output targets. Output resolutions start at 1080p.
- Known issue: `MTL_SHADER_VALIDATION=1` crashes in the `metal.mm` worker build (unexplored).
- Test hw draws with `build/gs-replay <capture> --renderer hw` and `--hw-selftest <n>`; captures are in
  `~/Library/Application Support/GT4/captures`.
- `gs-replay <capture> --metal <tsv> --metal-scales 1,2.5,5` also runs the colour LUT loop check (#75): the loop alone, seeded from the CPU renderer's memory,
  compared strip by strip at 1x, plus the `atlas_lut` timing. Check an end-to-end Metal frame against the CPU renderer only with that seeding: the scene's own
  small differences spread through the palettes (76% within 2 after the loop, 100% with the loop seeded).
- Blend (#71): the pipeline blends (dual-source, `Source1Color` = C) when the GS equation is exact in fixed function; whole-channel FBMSK and RGB_ONLY are the colour write
  mask. Framebuffer fetch stays for DATE, C = Ad, bit-partial FBMSK (GT4 writes single alpha bits: 6 masks `7FFFFFFF`..`FBFFFFFF` in carselect), CT16, PABE, wrap, As above 0x80
  and the equations that need a factor above 1. `gs-replay --renderer hw` prints how many colour draws took each path and why.
- Pipelines (#72): the drawing thread never compiles. Three ubershaders (`kUber`, GS state in the `Draw` uniforms, framebuffer fetch, one per depth attachment) exist before the first
  draw; a key's specialised pipeline is built on a worker the first time the key is seen and replaces the ubershader when ready. Both go through a `MTLBinaryArchive`
  (`Caches/GT4/hw-draw-<hash>.archive`, `PS2_HW_NO_ARCHIVE=1` skips it). `gs-replay --renderer hw --hw-pipelines async|uber|sync|compare` and `--hw-keys <file>` (keys seen, for
  the precompile of #62). Metal's own shader cache keys on the compiled code, so a comment edit in the MSL does not make a run cold; a real change does. `compare` is slow
  (every draw twice, one wait each): about 20 minutes for the six captures.
- Mipmaps (#73): LOD = -log2(|Q|) * 2^L + K / 16 (K / 16 alone with LCM, Q = 1 with UV), taken per PS2 pixel (the shader carries Q from the fragment to the integer GS pixel with the screen derivatives, so a higher scale
  keeps the level). LOD below 0 magnifies the base level with MMAG; otherwise MMIN: 0/1 base level, 2/4 the level of the rounded LOD (the GS manual does not say round or truncate: decided as round, the same in all three
  renderers), 3/5 the two levels around LOD blended by its fraction; the level is clamped to MXL. Levels come from MIPTBP1/2 and the CLAMP region halves with the level. The texture is an `MTLTexture` with levels,
  `kMip` is a function constant; draws whose levels are not a halving (region clamp that does not halve, MXL deeper than the texture) stay on the CPU renderer and are counted. MTBA (levels addressed from TBP0) is not
  implemented anywhere: GT4 never sets it. `gs-replay --renderer hw` prints the mipmapped draws against the CPU renderer; the exact model reads the base level only, so they are counted apart.
- Texture time (#74): `gs-replay --renderer hw` prints, per frame, the time on the drawing thread in the key (since #80 the CLUT compare and page versions, ~7 ms per frame in the race against 260 ms when it hashed the pages on every textured draw), the CPU decode loops and the upload (blit + wait), with hits and decodes. In a replay the decodes are not the uploaded textures: ~1400 per frame are the 70-tile colour loop (8x32 T8 strips with a drawn CLUT, the 128x64 / 1016x64 PSMT8 views of a drawn target), which a real hw run cannot decode from GS memory at all (#59).
- Target table (#80, `pages.hpp` and draw.mm): GS memory is 512 pages of 8 KiB. Each target has the pages it covers and the ones it holds (`valid`); each page has an owner (the target a GPU draw last wrote it in, or GS memory) and a write serial. A GPU draw takes its pages from every other target; a host upload, a local copy or a draw left to the CPU renderer gives them back to GS memory and invalidates them in every target (gs.cpp calls `hwdraw::transfer` at TRXDIR and `hwdraw::memory_loaded` on a state load or reset); before a draw, the pages it touches that its target does not hold are loaded from GS memory at the scale (`load_pages`, one pass). Texture keys use page versions, not a per-draw hash: a content hash only after GS memory wrote the pages, the newest serial for pages a target owns. #81-#88 read `Draws::owner` and `Target::valid`. `gs-replay --renderer hw --hw-check-targets` checks it all against the CPU renderer's memory (slow: a 4 MiB compare per primitive).
- Present (#87, `metal.mm`): the window and the frame dumps show the PCRTC read-out of the targets, not the CPU rasteriser's picture. Each page of the display rectangle comes from the colour target that owns it
  (`hwdraw::page_target`, any target whose page size matches and whose texture covers the page, sampled at the scale), else from GS memory at 1x; then the weave (the previous read-out averaged in, field mode only),
  MetalFX and the fit with the menu overlay, on one command buffer. A game run (`PS2_GS_RENDERER=hw`, `PS2_SCALE` up to 6 or `6x5`) starts the draw path at the first primitive with `Options::check = false`; the CPU
  rasteriser still draws every primitive, so GS memory stays current for textures, downloads and states until #81-#88 take over.
  `gs-replay --renderer hw` reads the picture out at every vblank and compares it with the CPU read-out at 1x (`[hw] display:` lines); `--frames-dir` dumps that read-out; `--hw-game` draws at 1x without the per-draw check.
- Write-back (#84, #88, `write_back` in draw.mm): pages a target owns go back into GS memory at 1x, each GS pixel from the target pixel at its centre (`back_at`, the inverse of `load_pages`'s mapping, so a loaded page comes back unchanged at any scale), in the GS formats (CT16 packed, CT24 keeps the byte above, Z from Depth32Float rounded down as `after()` compares it). One blit per page and one wait. A download (`transfer`, TRXDIR 1) does it for its source; `save_memory` for every page before a state save, so a state is GS memory at 1x as the CPU and compute renderers write it and loads at any scale and in any renderer. The owner keeps the pages (`Draws::synced` says GS memory has them too), so they are not read back again until drawn. `gs-replay --renderer hw --hw-states <n>` compares the write-back with the CPU renderer's memory and round-trips a state every n frames: at 1x and 3x it matches (race 99.7% / 99.4% of colour pixels exact, Z 100% / 99.9%); at 2x and 2.5x no target pixel samples the GS centre, so 20-40% of the pixels are beyond the tolerance whatever is read back (a bilinear value at the centre and the average were tried). No capture has a download (0 in all seven), so the download path is checked only through the same function.
- Textures and CLUTs from drawn pages (#81, #82, draw.mm `plan_texture`, `clut_load_impl`): a texture whose pages a target owns is read by the draw's own shader from that
  target, never decoded: in place when it has the target's layout (`kTsrc` 3, sampled at the scale), else through GS addresses (`kTsrc` 2: the texture's swizzle, then the
  owner's inverse swizzle from the tables buffer, from up to two targets) with the format's conversion and the palette in the same pass. Chosen over a compute decode into a
  staging texture plus a blit because it adds no pass (the #75 spike's design). A CLUT load keeps each entry's GS address in the target that owns it (`Draws::clut`) and the
  shader reads it there; `before_write` copies live entries into a 512x1 snapshot only when that target is about to be drawn over. Indices from GS memory with a drawn palette
  are `kTsrc` 1. A draw that samples its own attachments (render to texture: GT4's 200 race / 520 grid strips over the frame) reads a blit copy of the region its UVs reach.
  Pages a draw needs that another target owns are converted on the GPU (`convert_pages`, at the scale when the layouts match). CT24 targets keep GS memory's byte above the
  pixel as their alpha (32-bit and T8 views read it; the shader reads a CT24 pixel's alpha as 0x80). Z24 targets do not keep it (Depth32Float) and GT4 reads it back (0x80,
  0x84 in the Z buffer at page 0 as Z32, CT32 and CT16), so Z24-owned pages, textures and CLUT entries still come from GS memory: storing that byte is needed before the CPU
  rasteriser can stop. Checked runs reload from GS memory the drawn pages a draw or a CLUT load reads (`seed`), so a palette does not spread the scene's small differences into
  the comparison; `--hw-check-targets` compares the conversions exactly. `--hw-selftest` reads drawn pages in a third of its textures and loads a third of its CLUTs from them.
- Frame recording (#86, draw.mm `cmd`/`submit`/`draw_enc`): the work of a frame goes into one command buffer, committed at vblank (or by `wait()`, which commits what is recorded first so the queue order holds) and never waited for;
  at most 3 are in flight (`Draws::inflight`). Consecutive draws into the same colour and depth attachments share one render pass; texture uploads, region copies and non-colour page loads end it. CPU-written staging
  (texture uploads, pages loaded from GS memory) comes from a 48 MB arena per command buffer in flight (`stage_alloc`), vertices go in the arena (below), so nothing the GPU has yet to read is overwritten. Page loads and
  conversions into a colour target join its draw pass (`Draws::hint_depth` is the depth attachment of the draw being prepared; `load_pso_d`/`conv_pso_d` are the variants with it). Checked draws (`p.checked`) still
  submit and wait, since they are read back. `hwdraw::flush()` is called by the presenter before it reads the targets. `gs-replay --renderer hw --hw-game --hw-scale <s>` prints `frame recording`: passes, encoders and
  GPU time per frame (command buffers' GPUStartTime..GPUEndTime). Page loads read the arena bytes in the fragment shader (no staging texture, no blit), and loads and conversions into the draw's own colour or depth target join its pass (#90, step 1). Measured 2026-11-08 (M3 Pro, 10-frame captures, progressive): race 26 / 44 ms and grid 30 / 53 ms at 1x / 5x, in about 800 encoders per frame (478 draw passes, 274 other passes, 46-84 blits); before step 1 it was 34 / 47 and 40 / 57 ms in 1010. Draw passes end by: target switch 155, other pass 270 (CLUT snapshots 139, loads and conversions of Z32 or other targets) per frame. Needs the tile-loop schedule (atlas) and per-tile scratch targets to get near the #56 projection. Batching (#91): `encode` in `draw_metal` does not record a primitive, it appends its vertices to `Draws::batch` when target, depth attachment, pipeline, depth state, `DrawUniforms`, view, CLUT bytes, sources, viewport and scissor are identical to the pending batch's (else the batch is recorded and the primitive starts the next). `flush_batch` copies the vertices into the arena and issues one `drawPrimitives` (the vertex shader takes primitive and corner from the vertex id, so primitives stay in order). Everything that records other GPU work flushes first: `blit_enc`, `pass_enc`, `draw_enc` (page loads, conversions, snapshots), `stage_alloc`, `submit` (hence vblank, `wait`, `hwdraw::flush`). Checked draws, a primitive with two variants (alpha-test fail draw) and one with region copies flush right after themselves. Page ownership, texture planning and the counters stay per primitive. Measured 2026-11-08: draw calls per frame 20,400 -> 2,210 (race), 26,100 -> 2,310 (grid), but GPU time per frame barely moved (race 25.4 / 31.7 / 39.6 ms at 1x / 3x / 5x, grid 28.6 / 35.2 / 48.3): the draw-call overhead was not the bottleneck; the tile loop and pass order are.
