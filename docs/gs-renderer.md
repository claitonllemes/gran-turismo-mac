# GS renderer and MetalFX

## GS renderer

The GS is drawn by the GPU's own rasteriser through Metal (epic #63): `runtime/src/gs/hw/metal.mm` has its own `MTLDevice`, queue and `CAMetalLayer` and presents, `runtime/src/gs/hw/draw.mm` draws. Render targets per (base, width, format) at an internal scale per axis (`PS2_SCALE`, `2.5` or `6x5`), raw GS vertices in a shared ring converted in the vertex shader, textures decoded and cached on the GPU, blending, masks and the destination alpha test exact through framebuffer fetch. The MSL is compiled at run time (the player's Mac has only the Command Line Tools) on worker threads: an ubershader draws any GS state at once while the pipeline specialised for it compiles, and the pipelines are kept in an `MTLBinaryArchive` under `~/Library/Caches/GT4`. Each game run records the pipeline keys it used next to the archive and builds the recorded ones at start on worker threads, so a new archive after a shader change is filled before the draws need it (#62). Every `gt4-run` uses it; the notes that decide its design are in [`runtime/src/gs/hw/CLAUDE.md`](../runtime/src/gs/hw/CLAUDE.md).

`raster.cpp`, the CPU rasteriser at 1x, is the reference: `gt4-run --renderer cpu` (or `PS2_GS=cpu`) draws with it alone, and Metal only presents GS memory. `build/gs-replay <capture>` replays a GS capture (`PS2_GS_RECORD`) on it; `--renderer hw` adds the Metal draw path and checks every draw against it at 1x (`--hw-scale 2.5|6x5` for other scales, `--hw-game` to draw as a game run does).

## MetalFX

With `gt4-run --upscale metalfx` (the launcher's MetalFX option), the picture read out at the internal resolution is not stretched up to the window: Apple's `MTLFXSpatialScaler` scales it to the size of the image in the window, on the same command buffer as the read-out, and the game menu is drawn on top. MetalFX only upscales: a picture that already fills the window, or one whose sizes MetalFX rejects, goes out through the linear fit.
