# Preparing the game from the command line

```bash
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"
```

`prep` reads the disc, decompresses `CORE.GT4`, translates the code to C++, runs the game without a window to find functions and VU1 microprograms that static translation missed, and compiles `gt4-run`. Everything lives in `~/Library/Application Support/GT4/` (`--out` changes the folder). At the end it prints the command to play. `--json` replaces the text with one JSON event per line (step, build progress, exploration rounds, done or error).

## The kit

The engine comes from a **kit**: `eerecomp`, `vurecomp`, `ninja`, the static libraries of the runtime, the runner, the GT4 hooks and SDL2, the runtime headers and the hook lists. From the repository, `prep` builds the kit with CMake in `engine/` and installs it in `kit/` in the output folder; `--kit <folder>` uses a ready-made kit, such as the app's. The game is compiled by a `build.ninja` that `prep` writes in `build/`. `prep kit <folder>` only builds the kit, in `<folder>/kit`.

## Exploration

The exploration presses start and then X every 300 frames. With a memory card that has a GT4 save, this script reaches a race at the Nürburgring. `prep` looks for the save in `--memcard`, then in `~/Library/Application Support/GT4/memcard.ps2`, and then in the `save.ps2` it generated earlier. With none, the first round starts from an empty card, formats it, types the name and writes the save, and keeps that card as `save.ps2` for the following rounds and preparations. `prep` only uses copies and never changes your `memcard.ps2`.

The exploration does not go through every track and car. When playing through the launcher, `gt4-run` records what was missing: EE functions in `misses.txt` (`--misses`) and VU1 microprograms in `vu1/` (`PS2_VU_RECORD`), one file per new microprogram (about 0.1 ms, once each). The Home screen shows how many were recorded since the preparation and the **Prepare quickly** button, which is `prep gt4 --quick`: it skips the exploration, adds the functions to `entries.txt`, translates again, runs `vurecomp` and rebuilds only what changed. The full preparation also adds `misses.txt`.

## Sharp text

```bash
cargo run --release --manifest-path prep/Cargo.toml -- fonts "Gran Turismo 4.iso" <folder>
```

`prep fonts` (also the end of `prep gt4`, into `fonts/` of the output folder, ~13 s) reads the 11 fonts the US build draws from `GT4.VOL` and writes each as 4x RGBA PNGs, one per CLUT variant, plus `manifest.tsv`, which the hardware renderer matches textures against by content (#240, `PS2_HW_REPLACE=<folder>`, `PS2_HW_NO_REPLACE=1` off). Method A rebuilds each glyph's contour from its bitmap; method B draws the glyphs from an outline font on the Mac, fitted by score: `menu.tr_30` from Times New Roman and the `system.h*` fonts from Helvetica Neue (#242). A face missing on the Mac leaves its font on method A. The race HUD's word pictures ("Position", "Lap", "Best Lap", "Last Lap": 4-bit pictures in `race_display/gt4/US/display.gpb`, not font glyphs) are set as text in Helvetica Neue and keyed the same way (#258, `labels.rs`); `prep tex1-find <iso> <dump> <glob>...` finds which `Tex1` textures of the disc a texture dump drew. `prep map-source <iso> <out.png>` writes the GT Mode map (the picture behind Home and the World Circuits: 16 PSMT8 tiles in `projects/gtmode/US/TopRoot.gpb`, 1440 x 1080 together) and `prep map <iso> <picture.png> <fonts folder>` cuts an enlarged copy of it (a whole multiple of 1440 x 1080, 4x is 5760 x 4320) into 16 replacement tiles `map.NN.png` and `manifest.map.tsv`, found by content like the fonts (`map.rs`; the enlarged picture is made from the player's disc and stays on their machine). `stamp.txt` holds the generator's revision (`fonts::REVISION`), which the launcher compares to make the fonts again after a change.

`prep font-score <iso> <file.font> [filter]` scores every outline font on the Mac against one of GT4's (best first), and `OUTLINE=<font file>#<face> prep font-sheet <iso> <file.font> <text> <out.png>` puts method B beside the original and method A.

Texture packs (#255, `pack.rs`) come from a texture dump of a run (`PS2_HW_DUMP_TEXTURES`), not from the disc. `prep pack-export <dump> <folder> [--from <frame>] [--min-area <percent>] [--covered <dir>]` writes every PSMT4 or PSMT8 texture with a PSMCT32 CLUT and no mipmaps that the run drew from frame `<from>` on, except those a manifest in `<dir>` already replaces (pass the fonts folder: the fonts key only the region they draw, so an atlas whose rest of memory changes from frame to frame would otherwise come out once per frame), one PNG per CLUT, ranked by screen area (`t0001.png` is the largest), `list.tsv` (format, size, share of the screen area, screen box) and `export.tsv`: a replacement manifest at scale 1, the region being the whole 2^TW x 2^TH texture. The pictures are opaque, the colour only, and the alpha of those that have one is kept in `alpha/`: the GS alpha is often a blend factor, and an enlarger given it spoils the colour where it is low (#310). The textures picked go through an enlarger, folder in, folder out; `prep pack-build <export> <enlarged> <pack>` takes each enlarged file whose name holds an exported one's (`t0043`, followed by the end or a character that is not a letter or a digit, so enlarger prefixes and suffixes are fine), checks the whole scale (the same in both directions, at most 16), reduces to 2x the textures larger than 64x64 in the tail, past the files that cover 95% of the screen area in the export's `list.tsv` (box average, when the scale is a multiple of 2: seen small, they would hold most of a pack's GPU memory), applies the original's alpha enlarged bilinear (the enlarger's alpha is never used), and writes the pack's `manifest.tsv`. Packs live in `~/Library/Application Support/GT4-dev/packs/<pack>/` (the work folders beside them in `GT4-dev/`); the launcher loads every pack there after the fonts (`PS2_HW_REPLACE=<fonts>:<pack>...`).

## Measuring speed

To measure speed with a window, `PS2_SPEED_LOG=1` prints the window title's line (fps, CPU, GPU, thread idle time, RAM and queued audio) to stderr once a second, tagged with the emulated frame. With `--press` the same stretch can be compared across runs.
