# GS renderer and MetalFX

## GS renderer

The GS is drawn by the GPU's own rasteriser through Metal (epic #63): `runtime/src/gs/hw/metal.mm` has its own `MTLDevice`, queue and `CAMetalLayer` and presents, `runtime/src/gs/hw/draw*.mm` draw. Render targets per (base, width, format) at an internal scale per axis (`PS2_SCALE`, `2.5` or `6x5`), raw GS vertices in a shared ring converted in the vertex shader, textures decoded and cached on the GPU, blending, masks and the destination alpha test exact through framebuffer fetch. The MSL is compiled at run time (the player's Mac has only the Command Line Tools) on worker threads: an ubershader draws any GS state at once while the pipeline specialised for it compiles, and the pipelines are kept in an `MTLBinaryArchive` under `~/Library/Caches/GT4`. Each game run records the pipeline keys it used next to the archive and builds the recorded ones at start on worker threads, so a new archive after a shader change is filled before the draws need it (#62). Every `gt4-run` uses it; the rules a change must keep are in [`runtime/src/gs/hw/CLAUDE.md`](../runtime/src/gs/hw/CLAUDE.md), and how it works is in [How the hardware renderer works](#how-the-hardware-renderer-works) below.

`raster.cpp`, the CPU rasteriser at 1x, is the reference: `gt4-run --renderer cpu` (or `PS2_GS=cpu`) draws with it alone, and Metal only presents GS memory. `build/gs-replay <capture>` replays a GS capture (`PS2_GS_RECORD`) on it; `--renderer hw` adds the Metal draw path and checks every draw against it at 1x (`--hw-scale 2.5|6x5` for other scales, `--hw-game` to draw as a game run does).

## MetalFX

With `gt4-run --upscale metalfx` (the launcher's MetalFX option), the picture read out at the internal resolution is not stretched up to the window: Apple's `MTLFXSpatialScaler` scales it to the size of the image in the window, on the same command buffer as the read-out, and the game menu is drawn on top. MetalFX only upscales: a picture that already fills the window, or one whose sizes MetalFX rejects, goes out through the linear fit. A picture larger than its area in the window on both axes (3.25x on a 1080p display, small windows) is first taken down to that area by `down_fs` (#329): the mean of the source over each output pixel's footprint, one pass, after the read-out and before the window pass; it is on whether or not MetalFX is, and every other picture is untouched.

## How the hardware renderer works

The reference for `runtime/src/gs/hw/` (epic #63). Read the section you need, not the whole file: find it with `grep -n "^### " docs/gs-renderer.md`. Measurements and the reasoning behind each step live in the issue named in each heading (`gh issue view <n>`).

### Files (#261)

- `draw.hpp` is hwdraw's interface; `draw_state.hpp` is private to the `draw*.mm` files: uniform layouts, `Cfg`, `PipeKey`,
  `Target`, `Draws` and `g`, and the functions one file defines for the others. File-local code is in `hwdraw::detail`.
- `draw.mm`: entry points (`start`, `before`/`after` with the checked runs' exact model, `vblank`, `transfer`,
  downloads, `finish`, `selftest`). `draw_batch.mm`: batches, `pair_groups`, `settle`. `draw_prim.mm`: `draw_metal`,
  `draw_fast`. `draw_atlas.mm`: the colour-tile loop's atlas schedule. `draw_textures.mm`: texture decode and keys, `plan_texture`. `draw_clut.mm`: CLUT loads,
  snapshots, `plan_clut`. `draw_texdump.mm`: the texture dump. `draw_targets.mm`: the target table, `load_pages`, `convert_pages`, `write_back`, eager copies.
  `draw_frame.mm`: command buffers, encoders, `stage_alloc`, waits, the `PS2_HW_ETIME` and `PS2_HW_WAITS` reports.
  `meters.hpp`: the speed line's GPU union and wait totals (#355); every wait on the GPU goes through `block_on` or
  `meters::note_wait`, which read no clock when there is nothing to wait for.
  `draw_pipelines.mm`: specialised pipelines, recorded keys, prebuild, the archive. `draw_tone.mm`: the colour-tile
  loop pass. `draw_flares.mm`: GT4's light visibility loop as one pass (#409). `draw_accum.mm`: GT4's jittered supersampling drawn once (#347). `draw_shaders.mm`: the MSL. `metal.mm` presents; `replace.mm` loads replacements; `proto*.mm` are the
  `gs-replay --metal` prototype (#56) and colour LUT loop check: `proto_record.mm` records on the GS thread,
  `proto_shader.mm`, `proto_pipelines.mm`, `proto_schedule.mm`, `proto_encode.mm` draw the recorded frames, `proto.mm`
  times and checks them; what they share is in `proto_state.hpp` (#293).
- A function another `draw*.mm` file calls is declared in `draw_state.hpp` under its file's heading; everything else
  stays in its file.

### Platform decisions

- Metal 3 floor (M1+/Apple7, macOS 14), its own `MTLDevice`, queue and `CAMetalLayer`. Metal 4 was rejected: its gains
  are on the CPU and compile side, and the renderer is GPU-bound.
- Host code is Objective-C++ (`.mm`, ARC) because Metal has only Objective-C and Swift interfaces. It is not rewritten
  in Rust (Rust is `launcher/`, `prep/`, `package/`), and metal-cpp was rejected: it changes only the bridge's syntax.
- This is the only GPU renderer and draws every `gt4-run`. `raster.cpp` (CPU, 1x) is the reference, behind
  `PS2_GS=cpu` (`gt4-run --renderer cpu`) and in `gs-replay`. The compute renderer (wgpu, WGSL) left in #62;
  comparisons "against the compute renderer" in old issues cannot be repeated.
- MSL is compiled at run time (`newLibraryWithSource`, worker thread) and pipelines are cached in a `MTLBinaryArchive`
  keyed by the source hash: the player's Mac has only the Command Line Tools, which have no `metal` compiler, so there
  is no offline `.metallib`. MSL stays in raw strings in the `.mm` files; `.metal` files embedded by CMake were judged
  an editing convenience only (revisit for `draw_shaders.mm` if its MSL keeps growing).
- Design: ubershader plus specialised pipelines (no stutter), raw GS vertices in a shared ring converted in the vertex
  shader, per-axis internal scale (`PS2_SCALE` up to 6 or `6x5`).
- GT4 runs 640x224 interlaced fields in menus and 640x448 progressive in races (`--progressive`); those are the game's
  modes, not output targets. Output starts at 1080p.
- Known issue: `MTL_SHADER_VALIDATION=1` crashes in the `metal.mm` worker build (unexplored).

### What decides speed (read before optimising)

- Draw calls, command-buffer splits and slots in flight were each cut without moving GPU time (#91, #107, #237). What
  GPU time follows is fragment work in the scene passes and chains of small dependent passes (#110, #111). A pass
  costs ~20 us fixed; count passes only where they form a chain. A split of a scene pass costs far more: early
  commits in the middle of the scene pass cost Tokyo ~1.1 ms of fragment time a frame at 2.5x and 3.25x (#298).
- Fewer GPU sync points save nothing while one remains: measure ms per frame, not wait counts (#101, #102).
- Taking the scanline-mask discard out of pipelines without SCANMSK (#280, kept) did not move scene-pass fragment
  time: 61% of the scene buffer's pixels are alpha-tested (their discard stays) and a third blend.
- Headless GPU busy follows the GPU clock (DVFS): more frequent commits lower it with no less work. Compare commit
  schedules on the same passes' fragment time, not on busy (#237). Replay timing medians are noisy; use headless game
  runs from a state (#129).
- The CPU side runs ~17-20k primitives per race frame: nothing per primitive may allocate or touch kilobytes (#100).
  Hazard checks mark rectangles straight into `def_w` / `def_r` / `def_cw` (`rect_hits`, `rect_mark`, never a
  `BlockSet` per draw); the batch carries CLUT bytes only for indexed textures and only the range read (`clut_lo`,
  `clut_n`); counters use integer keys; `each_target` walks `Draws::all`; CLUT loads cache their source lookup.

### Testing and measuring

- `build/gs-replay <capture> --renderer hw` (captures in `~/Library/Application Support/GT4/captures`) checks every
  draw against the CPU renderer at 1x and prints the blend path, mipmapped draws and display read-out differences.
  `--hw-selftest <n>` random states; `--hw-check-targets` checks the target table (slow); `--hw-states <n>` round-trips
  write-backs and states; `--hw-keys <file>` writes the pipeline keys seen; `--frames-dir` dumps the read-out.
  Checked runs reload from GS memory the drawn pages a draw or CLUT load reads (`seed`), so their display read-out
  drifts from an unchecked game run's.
- `--hw-game --hw-scale <s>` draws as a game run does (no per-draw check, no CPU rasteriser) and prints
  `frame recording`. Replay GPU numbers from before #117 came from the CPU-rasteriser path and are not comparable.
- `--metal <tsv> --metal-scales 1,2.5,5` runs the colour LUT loop check (#75). Compare an end-to-end Metal frame with
  the CPU renderer only when the loop is seeded from the CPU's memory: small scene differences spread through palettes.
- Pipelines: `--hw-pipelines async|uber|sync|compare` (`PS2_HW_PIPELINES` in a game run, #142). Async runs are not
  reproducible (ubershader and specialised pipeline differ by a few bits); dumps for `cmp` and the frame gate use
  `sync`. `compare` draws everything twice (~20 min for six captures).
- Game-run diagnostics: `PS2_HW_ETIME=1` per-encoder GPU table and attachment traffic per pass key at exit (#94,
  #108, #283; the "charged" column includes waiting, read fragment spans for cost; `PS2_HW_ETIME_FULL=a-b,c` prints
  those frames' encoders in full besides the three slowest, #347: fragment spans overlap and follow the GPU clock,
  so compare the union of the encoders' spans per frame across runs at the same clock), and the fill table by frame
  buffer with its framebuffer-fetch draws by first reason (#300). "draw passes one by one" (#367) gives the n-th pass of
  a row in the frame, with its draws, GS Mpx, fetch reasons and largest pipeline keys; the atlas line gives its slots,
  the most used in an epoch and its laps. Draw-pass rows name their GS buffer and the loads,
  conversions or tone strips that joined the pass; "shared" splits overlapping spans among the encoders running, so it
  adds up (the sum of fragment spans counts overlap twice: a small pass waiting beside a scene pass gets a long span)
  (#301). The slowest frames list idle GPU time under the CPU wait behind it (`idle after write-back (<reason>)`, or
  `idle, no CPU wait`), not under the encoder that follows it (#355); `PS2_HW_WAITS=1` drawing-thread
  time (`hw before/after/clut/transfer`) and waits (#106; the clocks cost windowed fps, compare runs only);
  `PS2_HW_BATCHES=1` why batches break (#237);
  `PS2_HW_STALE=1` stale GS memory reads, CPU write-backs and draws left to the CPU, which should be 0 (#97, #256),
  settles of the pages #346 owes (pages, owner, who asked, ms waited), and for a palette in a tall view the entries
  the draw reads and which of them are stale and ask for the write-back (#355, #356);
  `PS2_HW_COMPARE=<frame>` (+ `PS2_HW_CPU=1`, 1x, `PS2_HW_COMPARE_LOG=1`) owned pages against CPU memory;
  `PS2_HW_CPU=1` keeps the CPU rasteriser drawing everything; `PS2_HW_FIELD_LOG=1`, `PS2_HW_TONE_LOG=1`,
  `PS2_TRACE_DOWNLOADS[=bytes]` (FNV-1a of each download), `PS2_EXACT_DOWNLOADS=1` (the windowed download cache
  answers a frame or two late, #143; this waits for the real pixels), `PS2_HW_DUMP_TEXTURES` (#241).
- `PS2_HW_TRACE=<draw>` prints one draw's vertices (with UVs), blend and texture state; with a `gs-replay --hw-game`
  capture, count the draws from its first frame (#405).
- `PS2_HW_DEBUG_VIEW=untextured|texel|wire` (#308): what is geometry and what is texture. Only draws textured from the
  game's own pictures change (texel sources 0, 1 and 5), never a draw that reads a target. `untextured`: every texel
  is 0x80, so the vertex colour shows and no texture alpha cuts anything out. `texel`: the picture's brightness in the
  colour of the level-0 magnification, target pixels per texel: red 2 and more, yellow 1-2, green 1/2-1, blue less
  (minified), without fog. `wire`: triangle edges, yellow on textured draws and cyan on untextured ones; sprites,
  lines and points have none. The host defines `PS2_DEBUG_VIEW` in the MSL only while the variable is set and keeps
  no binary archive then, so unset nothing on the draw path changes. A scene that goes through a target-reading effect
  (the license replay's grey) shows the view through that effect; a small black textured box at the frame's top left
  turns grey or coloured. With sync pipelines every one compiles (about 3x a normal run's time); `uber` avoids that.
- Accuracy target at 1x: within 2 per channel of the reference, every pixel beyond that listed with its cause.
  `tools/frame-gate/frame-gate.sh` proves "no visible change" with `cmp`; update its manifest when a change is meant.

### Hunting a defect or a slow scene

Lessons from the epic #63 follow-ups (#119-#256). Headless runs, states and menu paths: `docs/testing.md`.

- Slow seconds with the GPU not saturated: look for a CPU wait per frame before any GPU or clock theory. In the speed
  line `wait N ms/f` gives the cost and the class (#355; fields in `docs/testing.md`, "The speed line"); in older logs
  the slow seconds are the ones whose `readback/s` is close to the fps (#339: 30 fps at `readback 30/s`; #346: `rb
  40-60/s` in exactly the seconds under 57 fps, 0 in every fast one). Compare the slow and the fast seconds of one log
  column by column first, then find why the readback happens (`PS2_HW_STALE=1` headless from a state). The fix was to
  remove the wait (#351), not to shorten it (#345 queue split) or to make the GPU faster (#347-#350 cut 3.3 ms of GS
  work and left the dips). "The settled GPU clock leaves no slack" was never tested without the wait; the user said
  from the start it was not the GPU. When the user doubts a hypothesis, test the opposite first.
- Slow scene or 1x patches at scale: compare `PS2_HW_STALE=1` across captures first. Draws left to the CPU path cause
  both fps drops and 1x blocks (#256 License FAIL, #121 Tsukuba false page owner, #119 car select).
- "Pages from another target" passes may be ZTST ALWAYS + ZMSK no-op Z draws (#119).
- A scene that looks 1x at scale: log the draws' texture plan (temporary print after `plan_texture`: tsrc, sources,
  fbp/tbp) before guessing formats (#152; the "CT16S" guess was wrong). Draws on the run path skip `plan_texture`.
- Seams after a change: earlier passes may have left bad non-centre target pixels that a snap was hiding (#125). Bugs
  exposed by removed pass breaks: compare with `PS2_HW_NO_FAST=1` (#129).
- Run-path misses: count `draw_fast` failure reasons temporarily; `sample <pid> 7 1` on a headless run (#124).
- Intermittent defects: take a save state at the moment, run headless `--frame-every 1` for 600 frames and scan every
  frame. With 32-bit colour off the CT16 dither hides 1x blocks from a uniformity detector (#256).
- Aliasing reports: ask whether it is shimmer in motion (temporal AA is a no-go, see "Tried and not kept") or stair
  steps in specific places (check for 1x-drawn parts first with `PS2_HW_STALE=1`). Still open and cheap: an area
  downscale when the internal size is larger than the window, next time `metal.mm` is touched.

Measuring traps:

- Game timings: headless from a state, `PS2_HW_WAITS=1` ("GPU busy"), 3 interleaved rounds; check `uptime` first (a
  loaded Mac doubles timings). gs-replay medians vary 11-17 ms within one config and can move the wrong way when work
  is removed (DVFS): not for sub-ms claims (#128, #129, #237).
- Timing runs never use `--frames-dir` (it turns off the threads). Game runs do not print upload or draw-call totals:
  record a capture (`PS2_GS_RECORD=from,path,60`) and replay it with `--hw-game` (#229).
- Window-pass cost: `lut-check --time N`; GPUStart/End per queued command buffer counts waits (#252). In a game run,
  `PS2_WIN_BENCH=<present>` times each window-side stage alone on that frame's picture at the window's sizes (weave,
  MetalFX, bloom, the window pass with each effect off in turn), back to back with the clock up (#349): stage spans from
  windowed runs move with the clock and overlap the game's command buffers. `PS2_WIN_BENCH_DUMP=<file>` writes that
  frame's window pass as raw BGRA; the frame gate never sees the window side, so builds are compared with `cmp` of these
  dumps (sync pipelines, same state and present).
- "1x at scale" metric: aligned sxs blocks uniform plus horizontal run lengths on dumped PPMs, with a small C++ tool
  (no numpy/PIL in the scratchpad; `sips` converts PPM to PNG) (#152).
- Flare table: `PS2_TRACE_DOWNLOADS=bytes`, parse every 64x8 psm 0 download; "light texels" are defined in #156.
  Replays do not trace downloads.
- Cold archive test: move aside `Caches/GT4/hw-draw-*.archive`, `hw-metal-*.archive` and
  `/var/folders/.../C/com.github.claitonllemes.gt4/com.apple.metal{,fe}` (#127).
- A checked 1x replay's display read-out is a poor before/after measure when conversions change (`seed`); compare
  unchecked game-run dumps (#119). Game frames are never posted to issues: record numbers, keep crops local (#145).

### Pipelines (#72, #62, #155, #157, #225)

- The drawing thread never compiles. Three ubershaders (`kUber`, GS state in the `Draw` uniforms, framebuffer fetch,
  one per depth attachment) exist before the first draw; a key's specialised pipeline is built on a worker when the
  key is first seen and replaces the ubershader when ready.
- Both go through `Caches/GT4/hw-draw-<hash>.archive` (`PS2_HW_NO_ARCHIVE=1` skips it). Metal's shader cache keys on
  compiled code, so a comment edit in MSL does not make a run cold; a real change does.
- Recorded keys: a game run writes every specialised key to `Caches/GT4/hw-keys-v<kKeyLayout>.txt` and prebuilds the
  recorded keys at start on a third of the cores (`PS2_HW_PREBUILD_WAIT=1` waits, used by prep's warm-up;
  `PS2_HW_NO_PREBUILD`). **Bump `kKeyLayout` whenever `PipeKey::pack()` changes.** gs-replay records nothing.
- Metal usually fails to re-save an archive loaded from file after pipelines were added ("expecting 'fragment' stage
  in pipeline no. N"), so `write_archive` rebuilds it from the run's ubershaders and ready pipelines
  (`pipeline_descriptor`), copying binaries from the reopened archive rather than compiling.
- Cold archive: when `hwdraw::pipelines_cached()` is false, `run_window` starts the renderer (minutes of ubershader
  compile) on its own thread before emulation and shows a wait card through the overlay; closing early loses it.

### GS memory model: targets and pages (#80, #84, #88, #97, #101, #105, #113, #256, #314, #346)

- GS memory is 512 pages of 8 KiB (`pages.hpp`). Each target has the pages it covers and holds (`valid`); each page
  has an owner (the target a GPU draw last wrote it in, or GS memory) and a write serial. A GPU draw takes its pages
  from every other target; a host upload, local copy or CPU-rendered draw gives them back to GS memory
  (`hwdraw::transfer` at TRXDIR, `hwdraw::memory_loaded` on state load or reset). Pages a draw touches that its target
  does not hold are loaded from GS memory at the scale (`load_pages`); pages another target owns are converted on the
  GPU (`convert_pages`). A sprite with whole-pixel corners touches only the pages it draws: its edges are GS pixel
  edges at any scale (MSL `vs`, #161). The pixel of margin loaded around it before #370 took in a neighbour page that
  GS memory owed, a wait in each of ~75 frames of the New York grid.
- Held conversions (#303, `hold_conv`): a conversion into the colour target of the draw being prepared waits while
  the draws after it only overwrite (`overwrites`: a sprite, no blend, mask, test or fetch); at the next other work
  (`flush_batch`) only the GS pixels they left are converted. GT4's race keeps its Z buffer in the next display
  buffer's memory, so the scene copy no longer converts the display buffer from Z first.
- Write-back (`write_back`, `back_at`): owned pages go back to GS memory at 1x, each GS pixel from the target pixel at
  its centre (the inverse of `load_pages`), in GS formats. A state save writes every page back first, so a state is
  1x GS memory and loads at any scale and in any renderer. The owner keeps the pages (`Draws::synced`).
- The CPU rasteriser is out of game runs (#97, `Options::cpu_off`): GS memory holds a target's pages only after a
  write-back, so all CPU work that reads GS memory writes back what it needs first (`Back::Read`): textures decoded
  from GS memory, the source of a local copy, pages a transfer only partly writes, everything a CPU-rendered draw
  touches (`cpu_draw`). `z24_to_memory` brings a Z24 target's pages back in one wait.
- Host uploads into an owner's layout (#314, `upload_to_owners`): an upload that writes part of a page a target owns,
  in that target's format (or CT32 into CT24, Z32 into Z24), is the owner's, as if it had drawn it: no write-back.
  At TRXDIR each block the upload writes is mapped to the target's GS pixels (`upload_rects`); once the last pixel
  reaches GS memory (`hwdraw::upload_done`, or the next entry point) those rectangles are loaded into the target
  (`load_rects`, in the open pass when it is on the target). Unlike #114's merge, nothing is partial, so readers
  need no special case. Other formats (T8/T4 over a CT32 target, CT32 over a Z target) and targets over 64 pages
  are not taken (over most targets the write-back is put off instead, #346, below): GT4's full-width buffers' old memory receives textures, and kept, those textures were
  read through the target and the race's draws left their runs; its 640x2048 view at 0x3E80 cost +0.8 ms of GPU per
  frame at 3.25x (a pass over its 2080x6656 texture per upload) to save 0.3 ms of waits.
- Old memory of a target no draw used for a second goes back 32 pages at a time (#352, `transfer`): an upload that needs one
  of its pages written back takes the next ones too, in the same wait (not the whole target: the read buffer keeps its size,
  +58 MB of RAM at 5x). GT4 clears GS memory at boot through a 1024x1024 target; the mode change
  writes it back up to 3.25x (`rescale`), but at 5x the vertical scale does not change, so the target lives on and the
  title's uploads replaced it page by page: 100 waits in one frame (the 104 readbacks/s of #346's Ultra log), now 1.
- Write-backs put off for host uploads (#346, `Draws::Owed`, `owe_pages`): an upload over part of the pages one CT32,
  CT24, CT16 or Z24 target owns (`owable`; not tall) copies them from the target into a buffer on the GPU (a blit in the open
  frame command buffer) instead of writing them back with a wait, and GS memory owes the bits the upload did not
  write (`cover`, one mask per 32-bit word). Later transfers add their bits (`owed_write`). A CT32 / CT24 owner loads such a
  page back keeping its own pixels where bits are owed (`fs_load_keep`, framebuffer fetch); a draw on the page ends
  the debt (`owed_drawn`); every other reader settles it first (`settle_owed`: wait for the copy, merge it into GS
  memory): write-backs, transfer sources, the read-out, other targets' loads that `from_owner` cannot do, CLUT entries only where an entry's
  bits are owed (`settle_owed_entries`), textures only where the draw's UVs go to owed bits (`uv_reached`), or every texel of its levels does (`settle_owed_rect`),
  the colour-tile proof only for an index it reads. Vblank settles debts whose copy is done, a state load forgets
  them; up to 8 at once, then it writes back.
  GT4's prize-car screens upload a 640x446 PSMT4
  background over the CT32 scene at 0x1A40 every frame: its five partial pages were a wait per frame (60/s), which
  turned the frame into CPU + GPU and kept the GPU clock low on entry (40-54 fps); now no wait (frames identical).
- Two reads of owed bits that need no wait (#358; both came from GT4's races, whose 64x64 light targets, CT32, CT16
  and Z24, share their pages with small textures and palettes uploaded after each use). A sprite that writes every
  bit of whole pages ends their debts before the pages load (`overwrites_owed`; a Z24 clear only a Z24 owner's
  debt, since the byte above must be current in GS memory). A CLUT entry whose bits are all owed points into the owner's
  texture (`owed_entry`), as on a page the target still owns: the races load a few 16-entry palettes at a time as 256
  entries, and the rest of the load, which no draw reads, runs into owed bits.
- More of them (#409; the George V demo race the main menu starts, whose 640 x 224 display buffer at 0x2FC0 shares its
  pages with the lights' 128 x 64 colour and Z targets and with small textures: one 12 ms wait a frame, 52-55 fps). Another
  target's load converts the owner's texture on the GPU, then puts the uploads' bits over it (`from_owner`: `fs_load_keep`
  in a CT32 / CT24 target, the rectangles the uploads wrote whole in a Z24 one). A Z24 clear of whole pages also ends a CT24
  owner's debt. A texture asks for the texels its UVs go to, not for those only the bilinear filter takes from past its
  edge (`uv_reached`), where GT4 leaves other data: at such a corner the filter may blend an older value than the console.
- Tall views (#318; `Target::tall`, taller than GS memory: GT4's three 640x2048 views, whose first 64x32 is the
  colour-tile loop's palette scratch, and where the host uploads its textures and palettes) do take uploads, with a
  pass over the rectangles' area only. What reads such a view goes through GS memory, never the view's texture (read
  through it, a texture came out a few levels off): a texture is decoded from GS memory, a CLUT entry that points
  into the view becomes the value GS memory has (`clut_from_tall_views`), but only an entry the draw reads asks for a
  write-back: a stale one it does not read stays a pointer (#356; those cost Tokyo a wait per frame for 3 s).
  `Draws::stale` is the block set (256-byte blocks) where a view is newer than GS memory: a draw marks its rectangle,
  an upload the view took (loaded whole blocks) and a write-back clear it, a page that came from another target is
  stale whole. A reader writes a page back only when a block it reads is stale (`stale_pages_of`: texture and mip
  blocks; a palette's entries), so one wait per frame on the Times Square straight (the palette scratch's page, read
  by textures at 0x300D and 0x3047, which the host uploaded there) became none. Pages are written back whole, from the
  copy drawn last (`Draws::copy`, `newest_copy`, #357): logical pages L and L + 512 are one page of GS memory, a draw
  touches only one of them, and before that the old copy at row 1632 overwrote the palette scratch just drawn at row 0
  in every such write-back. The choice is per page: blocks drawn in both copies between two write-backs are not merged
  (not seen; GT4 draws only the view's first page). The
  loop's atlas draws and every draw without a rectangle mark whole pages. Needs `load_rects` and `record_conv` to drop
  a depth attachment smaller than the target: its pass area is cut to it (a 640x448 scene depth buffer lost the
  rectangles below y 448, #318).
- A transfer's pages are counted to the block (#314, `transfer_pages` uses `pages_exact`): with a base inside a
  page, `pages_of`'s next page was written back for nothing.
- Z24 targets are Depth32Float and do not keep the byte above 24 bits, which GT4 reads back. Z24-owned pages count as
  owned by nobody for texture planning; conversions into a destination that keeps that byte take GS memory's byte,
  staged when planned (`ConvPer::hb`, #101).
- The flare table's cached answer (windowed runs, `transfer.cpp`): the copy made at the download is put into the cache at
  a vblank only when the GPU is done with it (`download_ready`), else before the next download. Waiting at the vblank ran
  the CPU's and the GPU's work of every night frame one after the other; a copy still not done at the next download is
  skipped (`download_skip`). An answer at most `kMaxAnswerAge` frames old is given light by light, by the identity of each
  (`gt4/flares.cpp`, #409): a light that comes into view moves every one after it to another texel, and a wait for each was
  a repeated picture. A new light is dark until the next table. Only a camera cut (most lights new, at least
  `kCutLights` of them, most earlier ones gone) and the first table after a stretch without any wait. Compare the lights with a headless run's `PS2_TRACE_DOWNLOADS=bytes`: only row 0's first `lights` texels mean
  anything; the window's are the exact ones a frame late.
- The table itself (#409, `draw_flares.mm`): GT4 measures each lamp with eight small sprites, each reading what the one
  before wrote, some 13 encoders a lamp and up to 30 lamps. `fs_flare` computes all their texels from the depth buffer in one
  pass (288 -> 118 passes a frame at the Arc de Triomphe). Anything but the loop's next sprite ends it (`loops_end`). A
  lamp's value may be one step of 255 off the sprites' (a rounding tie, 17 readings in 658 tables). Its shader is a
  library of its own: a change to `kSource` recompiles every pipeline, minutes on the first run.
- A Z format as the frame buffer (`z_format_fill`): GT4 clears its display buffer through PSMZ24. An untextured sprite over
  whole pages is drawn as the colour format, the same memory; any other such draw still goes to the CPU renderer, and
  `PS2_HW_STALE=1` prints it as `unsupported`.
- Write-backs without draining the queue (#105): every frame command buffer has a sequence number and every encoder
  that writes a target records it with `wrote()`. **A new write site must call `wrote()`, or a write-back may read the
  target before that write.** A target written back once for a CPU read (`Target::eager`, up to 4 MB) is copied to a
  shared buffer at the end of every command buffer that writes it. TRXDIR 1 only notes the source pages
  (`render_read_image` writes them back).
- A texture's pages come from the blocks it reads (`hwpages::pages_exact`, #121); targets, draws and hazards keep
  `pages_of`, whose over-counting is safe there.
- Textures over target pages and pages nobody covers (#256): with no target page in the UV box the texture is decoded
  from GS memory; otherwise its target pages are written back and the whole texture decoded. The draw stays on the
  GPU. Draws left to the CPU for "pages no target covers" should be 0. A page of which the texture reads only blocks
  an upload just filled is not written back (#370, `not_uploaded_pages_of`; #409: only the blocks its UVs go to count, and
  a draw takes only the blocks of its own box from `up_have`): GS memory has them. `Draws::up_have`
  holds the blocks of the uploads owners took, and counts for a page only while `up_serial` is its serial, so every
  other write ends it without clearing anything.

### Textures and CLUTs (#73, #74, #81, #82, #98, #125, #129, #152, #153)

- `plan_texture` decides where a draw's texture comes from. A texture whose pages a target owns is read by the
  draw's own shader from that target, never decoded: in place
  when it has the target's layout (`kTsrc` 3, at the scale), else through GS addresses (`kTsrc` 2: texture swizzle,
  then the owner's inverse swizzle, up to two targets) with format conversion and palette in the same pass. Indices
  from GS memory with a drawn palette are `kTsrc` 1. A 1:1 point sprite reading its own pixels uses the framebuffer
  fetch (`kTsrc` 4, `own_axis`, checked per scale). Other self-reads
  read a blit copy of the region their UVs reach. Chosen over a compute decode because it adds no pass.
- Texture keys use versions, not a per-draw hash: a hash of the 256-byte blocks each level reads, in the texture's
  order, taken again only when one of its pages moved its serial or was written back (`source_version`, #365). It
  holds for owned and owed pages too, because the decode reads GS memory's bytes. **Whatever changes GS memory's bytes
  moves the page's `serial`, or stamps `written_back` as `write_back` does**, or a stale texture is drawn. The base
  and width are not in the key: a block holds its pixels the same way anywhere, so equal texels at another address are
  one texture (except a clamped region while replacements are on, which go by TW, TH and a region that may be larger).
  Races upload the same bytes again every frame (97 % of Tokyo's 500 versions per frame did not change), and before,
  the prize-car screens decoded a 640x446 background each frame because five of its pages are owed. A texture is made
  once per key and never written again; its uploads go to a command buffer of their own committed ahead of the frame's
  (#95, `upload_enc`).
- The cache is bounded by last use (#366, `evict_textures`): over 128 MB as Metal allocates them (about twice the
  texels' bytes, as most are small), the textures no draw used for 600 vblanks go at vblank, oldest first, 16 a frame
  at most. A lap of New York makes ~4400 textures (128 MB); any ten seconds of 30 minutes there and in Tokyo used 7 to
  55 MB of them. A texture that comes back costs one decode and is the same texture, because its key is its content.
  Over 512 MB the whole cache still goes at once, as a last resort; the exit line `[hw] texture cache (#366)` counts
  evictions and full clears.
- A CLUT load keeps each entry's GS address in the target that owns it (`Draws::clut`) and the shader reads it there;
  `before_write` snapshots live entries (512x1) only when that target is about to be drawn over. In a race nearly every
  load is CSM1 CT32 from pages GS memory has: 64 or 1024 bytes in a row, copied into `clut_values` with NEON and no
  address worked out (#363). The rest go entry by entry (`clut_addresses`).
- **In a game run a CLUT load does not fill `State::clut`** (#363): call `clut_copy()` before reading it, as `cpu_draw`
  and `save_memory` do. It copies `clut_values`, which keep what GS memory had at the load, so it is right after those
  bytes are written over; reading GS memory again is not. Checked runs, `gs-replay` and the texture dump fill it at
  every load.
- UV box (`uv_box_pages`, `TexPlan::uv_box`): tried only when the whole 2^TW x 2^TH extent would leave the draw to the
  CPU, would span more than two targets, or would have two owners. With two owners of one `layout_class` at one base
  and width, the smaller's pages are converted into the larger and the texture is read from it in place (#153).
- In-place reads above 1x have a texel per target pixel, so they take no `kFlagSpritePoint`; the snap stops at the
  last GS pixel the sprite draws (`cells`, #125). A texel moved by the GS clamp or wrap is read only at pixels whose
  centres are in it (#131).
- A 1:1 in-place copy (#303, `kFlagCopy`): a point FST sprite whose texel for GS pixel x is x (UV step 1, offset and
  the texture's place in the target cancel, wrap leaves it) reads the source pixel under the fragment and skips the
  UV arithmetic and the snap (`copy_texel`), gated on `kTsrc` 3 so other pipelines fold it out (as a plain uniform
  test it cost Tokyo's scene pass 0.4 ms at 5x). With the held conversions: Tokyo's display pass 0.75 -> 0.46 ms at 2.5x.
- A bilinear in-place read above 1x (`direct_sample`, #367) reads its four target pixels as they are where the wrap leaves
  their texels alone and the source and texture are CT32; at the texture's edges it takes `direct_px`. The ubershader
  always does. GT4's glow is one (20 strips, `Cs * Ad + Cd`, a 64 x 64 target over the scene), most of the colour-only
  scene pass's 2.5 ms at 5x: that pass 2.49 -> 1.53 ms. The 10 strips of `Cd * 0x7F` after it are not fused with it:
  the pipeline blends them, and no shader is proven to round as it does.
- Mipmaps (#73): LOD per PS2 pixel (Q carried to the integer GS pixel with screen derivatives); MMIN 2/4 round the LOD
  (decided, the GS manual is silent); levels from MIPTBP1/2, clamped to MXL; `kMip` is a function constant. Levels
  that do not halve stay on the CPU renderer. MTBA is not implemented: GT4 never sets it.
- Generated mipmaps and anisotropic taps (#309, `PS2_HW_AUTOMIP=<n>`, off by default, game runs only): the game never
  made mipmaps for most textures (#311), so a minified road or wall is level 0 sampled far apart. A bilinear MXL 0
  texture decoded from GS memory (kTsrc 0) gets a box-filtered chain from level 0 when it is made (`auto_mip_levels`,
  once per key, `TexEntry::gen`; +1/3 of the texture's memory). Its draws set bit 9 of `Draw.mip` (bits 10-14 = n) and
  `tex_sample_auto` takes the level from the screen derivatives of (u, v) in target pixels (so a larger target is
  minified less) and averages up to n taps along the major axis, trilinear; n = 1 is trilinear only. Where the
  texture is not minified (major axis <= 1 texel per target pixel) it reads the GS's way. Departs from the GS picture,
  so the checked runs never use it. Cost and look: #309. The launcher's Advanced > Texture filtering (#319: off, 4 or 8
  taps; off by default, no variable set) passes the value; it is not in the in-game menu.
  Since #320 a draw whose wrap is plain REPEAT or CLAMP on both axes (no region) reads the chain with the hardware
  sampler (bit 15 of `Draw.mip`, bit 16 = CLAMP; `TexEntry::hview` is the chain as RGBA8Unorm, bound at fragment
  texture 11, samplers 0 and 1 with `maxAnisotropy` = n, gradients from the same derivatives); `PS2_HW_AUTOMIP_HW=0`
  keeps the manual taps. Look: mean difference from the manual taps 0.15-0.3 per channel on New York at 2.5x. Cost at
  5x, New York race, headless: the option cost +5.3 ms of GPU per command buffer with the hardware sampler against
  +7.2 with 8 manual taps, but +5.2 with n = 1 either way, so the taps are not what it cost (#320). #326: the cause was
  the pipeline variant, not the sampling. A mip pipeline carried the game's own mip code (`lq`, `tex_sample_mip`) and
  the code of every way to read the chain; `PipeKey::automip` (kAutoMip, constant 31: 1 manual taps, 2 hardware REPEAT,
  3 hardware CLAMP) now gives a generated-levels draw a pipeline with only its own way (+3.1 -> +1.6 ms at 5x). What
  remains is the screen-derivative block (`dfdx`/`dfdy` of the UVs before any discard): with the minified read forced
  off and that block kept it is +1.5 ms, with it removed +0 (texture memory and the chain cost nothing); taking the
  squares before the roots and moving the level decision to the texture unit (`calculate_unclamped_lod`) gained nothing.
- CT24 targets keep GS memory's byte above the pixel as alpha (32-bit and T8 views read it; a CT24 pixel's alpha reads
  as 0x80).
- Replacements (#240, `replace.mm`, `kTsrc` 5; `PS2_HW_REPLACE=<folder>` of `prep fonts`, `PS2_HW_NO_REPLACE=1` off,
  `PS2_HW_REPLACE_SET=outfit` reads `manifest.outfit.tsv` for the fonts, #262):
  a texture decoded from GS memory whose PSM, TW, TH and CLUT key are a manifest entry's is hashed over the region
  once per new texture key (`replacement_for`), never per draw. Files load on a thread of their own; a texture keeps
  the original until its file is ready. Inside the region the replacement is read bilinear at the fragment's UVs (no
  sprite point rule, or text stays at the GS pixel's size); outside it, the decoded texture with the GS's rules.
  Checked runs never replace. `replace-check [folder]` tests the XXH3, the manifest reader and a folder's files.
  PSMT8 works the same with the 256 CLUT entries (the GT Mode map's 16 tiles, `prep map`, `manifest.map.tsv` beside
  `manifest.tsv`). An entry whose decoded texels are over 4 MB is lazy: its file loads when a texture first matches it
  (`hwreplace::request`), so a race never holds the map's 100 MB.

### Frame recording and batching (#86, #91, #99, #103, #124, #237)

- A frame's work goes into command buffers committed at vblank or by `wait()` (which commits first so queue order
  holds); never waited for, at most 3 in flight (`Draws::inflight`). Nothing commits earlier (see "Tried and not
  kept"). CPU staging comes from a 48 MB arena per buffer in flight (`stage_alloc`). Checked draws
  (`p.checked`) still submit and wait. The presenter calls `hwdraw::flush()` before reading targets.
- Nothing may be left autoreleased (#366): neither the render thread's loop nor a headless run has a pool around it, so
  such an object lives to the end of the run (~8 encoders a frame did, 100 KB of RAM per second). Functions that return
  a Metal object are `NS_RETURNS_RETAINED`, and a descriptor or encoder made outside a pool gets an `@autoreleasepool`.
  Check with two `heap -s <pid>` a minute apart: only the textures' classes may grow.
- The per-frame records (`frame_recs`, `gpu_iv`) are kept only for a report that reads them: a replay, or a game run
  with `PS2_HW_ETIME`, `PS2_HW_WAITS` or `PS2_HW_BATCHES` (`Draws::records`, #366).
- Two queues, no order between them (#371): draws run on the GS frames' queue (#345), the read-out (window and dumps) on
  the window passes', and Metal did not order a texture's write on one before its read on the other (hold the draws back
  20 ms: a wholly magenta first frame, then pictures one frame old). Each frame command buffer signals `drawn_event`;
  the read-out waits on the GPU for the one that last wrote what it shows (`wait_written`), only while that one is not
  complete. Any new pass on another queue that reads a target needs the same wait.
- The queue of their own stays (#352, measured with no write-back left per frame; Tokyo 5x windowed, 5 runs each): on the
  shared queue (`PS2_HW_SHARED_QUEUE=1`, kept to compare) the GPU was busy the whole 16.7 ms of a frame in 3 runs, on its
  own never over 14.3 ms; 60 fps in all ten. At 2.5x and 3.25x no difference.
- The other direction (#372): a draw into a target must not overtake an older read-out of it (hold the read-out back
  20 ms: it shows the picture drawn two presents later, 293 of 300; at 5x New York ~1 frame in 10 has such a read-out
  pending with nothing held back). The read-out signals `read_event` when its pass ends (`note_read`), and the first
  pass or blit that writes one of its targets waits for it on the GPU (`wait_read`), only while it is not complete. A
  new encoder that writes a colour target calls `wait_read` before it begins (`blit_enc` takes the target as `into`).
  The two waits cannot block each other: each points at a command buffer committed earlier. The frame gate cannot see
  this direction, because a dump stops the drawing thread until its read-out is done.
- Consecutive draws into the same colour and depth attachments share a render pass; page loads and conversions into
  the draw's own target join it (`Draws::hint_depth`, `load_pso_d` / `conv_pso_d`).
- Batching: `encode` appends a primitive's vertices to `Draws::batch` when target, depth attachment, pipeline, depth
  state, `DrawUniforms`, view, CLUT bytes, sources, viewport and scissor match; `flush_batch` issues one
  `drawPrimitives` via `record_batch` (the vertex shader takes primitive and corner from the vertex id, so order
  holds). **Anything that records other GPU work flushes first** (`blit_enc`, `pass_enc`, `draw_enc`, `stage_alloc`,
  `submit`); `Draws::recording` keeps `stage_alloc`'s flush from recording a batch twice. `record_batch` sets only the
  encoder state that differs from the batch before (`Draws::Bound`, #282); `end_encoders` and `draw_enc` clear that
  record, so code that sets state on the draw pass must come through `draw_enc`.
- Runs (`Draws::Run`, `draw_fast`): after a full-path primitive, the next with the same GS
  setup (`g_setup_generation`; writing a register with its current value does not bump it) and no hwdraw event in
  between (`Draws::epoch`) redoes only what its vertices change. Not started by checked draws, region copies, tile-loop
  strips, the async ubershader, targets holding CLUT entries, textures over pages the run writes, or a texture plan
  decided by UVs (`TexPlan::by_uv`).
  Over cells of 64x32 pixels the run has drawn (`Run::cells`, #359; ~95 % of its primitives in a race) the page checks
  and marks are skipped too: a page's serial, owner and `synced` bit are written once per run. That holds only while
  nothing reads them between two primitives of a run, so **a new reader of `Draws::serial`, `owner` or `synced` bumps
  `epoch` or flushes the batch**. Tall views, and colour and Z over the same pages, keep no cells (`run_cover`).
- Before that, `gif.cpp`'s `walk` gives whole ST / RGBAQ / XYZF2 loops of a PACKED triangle strip (76-78 % of a race's
  vertices, about 30 loops a tag) to `write_strip` (`strip_loop.hpp`, #360) instead of one `write_packed` per quadword.
  A loop with the no-kick bit is decoded only when a later triangle or the end of the run needs its vertex. `g_state` is
  current at every drawing kick and at the end of the run, not between: code called for each vertex or register write
  must be reached from there too, or refuse the loop as traces and the census do. `build/vertex-check` compares both paths.
- Per-primitive hooks (#361): `draw_queue` tests one flag, `g_draw_hooks`, true until a primitive finds no capture, census,
  trace, prototype, snapshot count or checked run; a new hook joins the expression at the end of `draw_queue_hooked`, and one
  switched on after the first primitive sets the flag back to true. Texture dumps and the target check sit behind
  `Draws::prim_hooks`. `accum_take` and `tone_take` are not called again under the `g_setup_generation` (for the first, also
  the frame) that last answered "draw as usual" with nothing open (`quiet`). **That holds while both decide it from registers
  and their own state only**: a test on vertices, page state or the CLUT added there must not set `quiet`.
- Two-variant draws (AFAIL FB_ONLY / ZB_ONLY / RGB_ONLY) are one batch entry with the fail variant in `pso2` /
  `dstate2` / `v2`. Consecutive primitives that share no sample (`pair_groups`) draw pass variants in one call, then
  fail variants; overlapping ones stay pass then fail per primitive, or the order of writes changes.

### GT4's colour-tile loop (#90, #92, #111, #119, #128)

- The loop (per 64x32 tile: a palette load, 48 scratch sprites, 8 CLUT loads and CT24 strips) is recognised and drawn
  as one framebuffer-fetch pass (`Draws::Tone`, `tone_take`, `tone_prove`, `tone_emit`, MSL `fs_tone`;
  `PS2_HW_NO_TONE=1` off; kept because the tile-by-tile path it forces runs whenever the pass declines a loop, and it
  found #125's seams). The first tile is drawn and proven byte by byte with raster.cpp's sprite rules, later tiles
  compared event by event; any other hwdraw event ends a run (`tone_end`). Any per-byte weight matrix constant over the
  first tile is taken (`Tone::mix`, #247). This is a GT4-specific shortcut under epic #63's rule.
- The last 4 proofs that held are kept (`Tone::proofs`, `tone_known`, #362) and reused when the first tile's events are
  equal, register by register, and the 2048 index bytes in GS memory are too (the bytes themselves, no version or hash;
  owners and debts checked as in a proof). It matches 93-96 % of a race's frames; the rest are DIMX changes and
  the game moving its scratch page. A field the proof comes to depend on must be in `Item` and in `tone_same_item`.
- When the tone pass declines or is off: the atlas schedule (`Draws::Atlas`, `Draws::deferred`, `settle`; checked runs,
  `--hw-check-targets` and `compare` pipelines draw tile by tile without it) gives the palette scratch one atlas slot per tile and records the deferred strips in one pass. Hazards on 256-byte
  blocks (`def_w`, `def_r`, `def_cw`) make `settle()` run before anything that could touch deferred work. Z32 page
  loads go inside the strips' pass (`Draws::defer_z`, `fs_load_z32`), other Z32 loads are one compute encoder (`load_cs`;
  a render pass only if that pipeline fails to build), and conversions outside it share one pass (`tail_conv_add`).
- The atlas (`draw_atlas.mm`, #367) has 16 slots, one row, while the tone pass takes the loop (2 slots a frame are used),
  and 160 when the pass is off or once an epoch needed more than a row; it goes back to one row after 600 epochs that
  did not. Every lap fills it from the scratch again, as an epoch does, so a small atlas is exact too, only slower.
- A draw with ZTE, ZTST ALWAYS and ZMSK decodes as one without Z (`decode`, #119): GT4 points ZBUF at the frame that
  way and each such draw used to pull the frame's pages into the Z target.

### GT4's jittered supersampling (#347)

- On the prize-car (and showroom) screens GT4 renders its 3D scene into 118 several times a frame, XYOFFSET moved by
  up to 7/16 of a pixel each time, and averages the renders into 0D2 with rows of in-place sprites blending
  (Cs - Cd) * FIX + Cd, FIX 0x80 / k for render k (a group of 2, then one of 4). A render is a backdrop copy, a Z clear
  and the scene. At the scale this was most of those screens' GS work: car-1 entry 8.5 ms of GS running time per frame
  at 3.25x against 5.7 on the steady screen, the excess all in the scene passes (the entry draws a 3D set behind the car).
- Above 2x in game runs (`Draws::Accum`, `accum_take`, raw registers only, no decode per primitive) render 1 of a group
  is drawn and renders 2..N are not; the row that averages render k is a 1:1 copy (`kFlagCopy`) that reads render 1
  `DrawUniforms::cdx, cdy` target pixels away: the XYOFFSET difference rounded to whole target pixels. A render
  k + 1 is recognised by its first draw into the scene buffer being one of render 1's draws before its first triangle
  (TEX0, primitive type, FRAME mask, TEST); anything else ends the group and draws as the GS does.
- Departs from the GS picture, so checked runs and 1x never take it: the backdrop is averaged over the moved reads too
  (under half a GS pixel of blur), the jitter is kept to a target pixel, and detail finer than a target pixel is
  sampled once. Car-1 at 3.25x against every render drawn: mean difference 0.7 per channel, 0.65 % of pixels over 8
  (rendering only render 1 with no moved reads: 1.2 %, visibly harder edges). `PS2_HW_ALL_RENDERS=1` draws every
  render, kept to compare with the game's own picture. Numbers: #347.

### Shading at the internal scale (#60, #71, #96, #126, #130, #131, #145, #156, #161)

- Blend (#71): fixed-function blend (dual-source, `Source1Color` = C) when the GS equation is exact; whole-channel FBMSK
  and RGB_ONLY are the write mask. Framebuffer fetch for DATE, C = Ad, bit-partial FBMSK, CT16, PABE, wrap, As above
  0x80 and factors above 1. In Tokyo's and New York's scene buffer the fetch is only C = Ad (`Cs * Ad + Cd`), tsrc 4,
  FIX above 0x80 and DATE (`PS2_HW_ETIME=1` fill table): no exact pipeline form for any of them (#300).
- Sample grid (#60, `shade`, `snap`): the target pixel that stands for GS pixel x is floor((x + 0.5) * s), where
  write-backs, reads through GS addresses and CLUT loads take it; it evaluates UV, colour and fog at x exactly
  Point-sampled 1:1 sprites take their UV at the GS pixel's centre (`kFlagSpritePoint`).
  The offset is zero at 1x and odd whole scales; `kSnap0` compiles the block out there (#299: Tokyo 5x -2.1 ms).
  Evaluating every attribute at the centre was rejected: it flattens the opening video's magnified triangles.
- Sprites above 1x cover whole GS pixel blocks: edges at ceil(edge) - 0.5, UVs moved along the gradient (#161).
  Lines are drawn as whole GS pixel cells (#96).
- Reductions (#156, `reduction`, `kFlagGsTexels`): a bilinear FST sprite reading its own
  target in place, with more than one texel per GS pixel on both axes, reads GS texels at their centres (GT4's flare
  table halving chain).
- Self-copies (#129, #405, `own_axis`): a 1:1 sprite that reads the target it draws into takes each pixel from itself
  (tsrc 4), bilinear ones too when the GS samples at texel centres. The menus' fade blends each field with itself this
  way every frame, nothing at 1x; sampled on the grid it moved by the snap and the picture came apart at 3.25x.
- Field scale (#126, `field_scale`, `rescale`; `PS2_NO_FIELD_SCALE=1` off, kept to trade the menus' extra rows for GPU
  time on a slower Mac): in field mode targets are drawn at up to
  twice the vertical scale, within 12.5 target pixels per GS pixel and 8 rows per GS row (the car select's GPU time
  sets that budget). The switch happens at a vblank: everything is written back and targets are made again. A target
  remembers whether its last draw was the bottom field (`Target::bottom`), and the read-out shows it half a field row
  lower, with no weave.
- Dither (#130): DIMX after the blend, before clamp and 16-bit truncation, indexed by the target pixel (by the GS pixel
  the pattern grows with the scale and bands).
- 32-bit colour (#145, `PS2_HW_COLOR32=1`, set by the launcher, off in gs-replay and the frame gate): draws into a CT16
  buffer a recent vblank displayed (`hwdraw::vblank`, from the capture in gs-replay) keep 8 bits per channel; GS
  memory's layout does not change.

### Presentation (#61, #87, #112, #115, #154, #246, #252, #253, #349)

- The window and dumps show the PCRTC read-out of the targets (`present`, `hwdraw::page_target`), weave (field mode),
  MetalFX and the fit with the menu overlay on one command buffer, then publish the picture (`Backend::mail`). MetalFX
  reads the read-out itself; only a field woven with the previous one goes through `fx_in` (#349: the weave without a
  field to blend was a full copy).
- A `CAMetalDisplayLink` thread draws the newest picture at each tick and never waits (skips are counted). No ticks for
  250 ms means the window is hidden and `present` returns at once. One picture waits (`Backend::mail`); a newer one
  replaces it and counts as dropped.
- Game clock: while ticks arrive at 59-61 Hz, `pace()` waits one tick per emulated frame and `queue_audio` stretches
  chunks by up to ~0.5% (`PS2_NO_TICK_LOCK=1` keeps the audio clock, as PAL and hidden windows do; kept to rule the
  tick lock out when pacing or audio misbehaves).
- Movies (#154, `gs/movie.cpp`; `PS2_NO_MOVIE=1` off, kept to compare with the plain field read-out): a 1:1 copy of host-uploaded fields that fills the field buffer
  is snapshotted; the presenter deinterlaces (yadif/bwdif rules, past fields only) and scales with Lanczos-3. Any
  later write over the buffer cancels it. MetalFX from 640x448 was rejected (halos around text).
- Window pass effects (`fit_fx_fs`): LUT (eight lattice reads blended in fp32, not the texture filter), saturation,
  contrast (#333: S-curve on luma, `a = (c - 1) * 1.4`, colour scaled by f(l)/l and held under 1, 0 and 1 fixed; 0.065 ms of GPU at 1080p with or without it), sharpen, vignette, grain, CRT. They run after read-out, so dumps, gs-replay and the frame gate never see them. With
  nothing set the pass is plain `fit_fs`.
- Bloom (#332, `--bloom`, off by default): `present` makes the glow once per game frame, only while it is on, from the
  picture the window will show (after #329's downscale), or with MetalFX from MetalFX's input at the size of its output
  (#349: same glow levels, 0.45 -> 0.16 ms at 2.5x and 3.25x on a 3024x1701 area; 3.4 % of pixels differ, by 1-2, max 14,
  in the glow round white text, accepted by the user): `bloom_pre_fs` (threshold 0.82 in linear light with a soft knee,
  taken down by area to 1/4), two 13-tap dual-filter downsamples (1/8, 1/16), two tent-filter mixes back up, into
  RGBA16Float targets in the slot (`Slot::bloom`), published with the picture (`Shown::bloom`). `fit_fx_fs` adds it in
  linear light after sharpen and before the LUT. +0.17-0.20 ms GPU at 1080p, all five passes and the window pass. The
  HUD is part of the picture, so bright HUD parts glow too; the menu overlay comes after and does not.
- HDR output (#330; `--hdr`, the menu's HDR toggle, off by default): on, on a display whose
  `maximumPotentialExtendedDynamicRangeColorComponentValue` is above 1, `set_hdr` makes the layer `RGBA16Float` with
  `wantsExtendedDynamicRangeContent` and the extended linear sRGB space (`apply_layer_mode`; off puts BGRA8 back). The window pass
  (`fit_fx_fs` / `fit_lin_fs` pick by the target's format) decodes sRGB to linear and scales pixels near white (luma knee 0.7,
  squared smoothstep) by up to the headroom (strength is 0 or 1: `--hdr`, 10-100 % looked the same); the headroom is `maximumExtendedDynamicRangeColorComponentValue`,
  read every 30 ticks. Saturated colours (red bodywork) are left alone. Off, the SDR path is byte-identical. Dumps never see it.


### Tried and not kept

- More early commits or command buffers in flight (#107): no GPU gain. Commits only at pass breaks (#109) was judged
  by GPU busy and dropped, then kept on fragment spans (#298). Early commits as a whole were turned off (#350) and their
  code removed (#352), once no write-back waited per frame: windowed, a commit every 40 draw calls keeps the GPU 98-100 %
  active against 81-96 % (Tokyo 5x, New York 2.5x, car-1 3.25x), busy +1.1 to +2.2 ms per frame, render thread up to
  +1.3 ms; headless they gain nothing any more (Tokyo 2.5x 7.94 against 7.85 ms a frame, car-1 3.25x 4.50 against 4.41).
- Merging host uploads into the owner of a partly written page (#114): correct, but cost more than it saved; code
  removed in #234.
- Loading Z32 pages in the pass of the draw being prepared instead of deferring (#92): more passes.
- Every attribute at the GS pixel centre (#60), MetalFX for movies (#154), picture queue by default (#115).
- Kill switches that only restore a replaced path (#260): removed once the new path is validated and the frame gate
  covers it (runs, atlas, Z32 page loads, upload command buffer, sample grid snap, 1:1 self-reads, reductions, dither by
  GS pixel, picture queue). A switch is kept only with a reason in its entry above.
- For Tokyo's GPU time (#237): fewer draw calls, fewer commits, skipping fail variants. Its gap is fragment time.
- Keeping the scene pass open for Z-less draws (#281: same depth attachment, depth format in the pipeline, Always with no
  write): exact, and depth-attachment breaks drop from 5.5-7.6 to 1.0-1.2 per frame, but scene-pass fragment time is
  unchanged at 2.5x and 0.02-0.10 ms lower at 5x, GPU busy unchanged. Most colour-only scene passes start after another
  colour target, not after a Z draw; opening those with the last depth too saved no passes.
- Cutting pass breaks on the prize-car screen (#348): after #347 it has 12.2 draw passes per frame, a chain of
  full-screen copies where each pass reads the one before. Only the 2 depth-attachment breaks (backdrop copy into 118,
  then its Z clear) could go. A run that split every pass after its first batch (+92 breaks per frame) priced a break
  at ~11 us at 3.25x and ~6 us at 5x, so those 2 would save under 0.02 ms: not cut.
- The sample grid snap through `interpolate_at_offset` (from the pixel's upper-left corner, full precision) instead of
  quad derivatives (#299): no fragment-time gain at 2.5x, and 1 ulp off the derivative form, so not bit-exact.
- Anti-aliasing (#239, #238): FXAA (~0.3 ms, small gain, softens detail) and 3.25x supersampled to 1080p were recorded
  only. MetalFX temporal with triangle-only Halton jitter and zero motion vectors (the GS has none) smears moving cars
  and fences and costs 5.4-7.4 ms at 4K, so 4K saves nothing over 3.25x + spatial; camera-only vectors would smear the
  player's car.
- MetalPerformanceShaders for the image passes (#331): `MPSImageLanczosScale` takes 0.51 ms against `down_fs`'s 0.19 ms
  (3.25x to 1080p; 0.89 against 0.29 at 5x) and rings on the HUD (51k pixels overshoot the area result by more than
  6 levels, against none); `MPSImageBilinearScale` is fast (0.05 ms) but skips samples above 2:1. `MPSImageGaussianBlur`
  on a 1/4 copy is 0.02 ms under a two-pass MSL blur (same output within 1 level), which is under 0.3% of the 8 ms
  budget and vanishes next to the 4x reduce (0.12 ms) that feeds it; `MPSImageGaussianPyramid` equals a 4-pass
  dual-filter chain. Not linked: no pass gains, and the framework would be one more link for prep's kit.
