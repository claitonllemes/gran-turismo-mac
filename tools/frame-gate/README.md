# Frame gate (issue #142)

One command that answers "did this change alter any frame?", headless, in about 4.5 minutes on the M3 Pro. Every
renderer change checks it before it is committed; a change that should not alter the picture must leave 0 changed
frames.

```bash
tools/frame-gate/frame-gate.sh            # compare with the manifest: exit 0 nothing changed, 1 something changed
tools/frame-gate/frame-gate.sh --update   # after an intended change (or the first time): rewrite the manifest
```

## What it runs

- The save states in `~/Library/Application Support/GT4/states/` with `gt4-run --load-state ... --run 600`, at
  `PS2_SCALE=2.5`, `--progressive --widescreen`, one frame dumped every 2 (300 per state): `race-5300` and
  `grid-5360` (Nordschleife, `5300:cross:2200`), `laguna-4400` (`4400:cross:2200`), `tsukuba-4100`
  (`4100:cross:2200`), `route5-5300` (Clubman Stage Route 5 at night, flare readback, #131; `5300:cross:2200`),
  `newyork-12700` and `tokyo-12800` (the city courses, Arcade with an empty card, Ford Ka, just before the start;
  `12700:cross:2200`, `12800:cross:2200`; #229), and `car-select` (the GT Mode car selection, no presses).
- `tsukuba-lap`: a lap of Tsukuba driven by hand (Ford Ka, lap 1 in 1'33.435), replayed from
  `states/tsukuba-lap.input` (#146, frames 4101-10388) on `tsukuba-4100` for 6300 frames, one frame dumped every 30;
  about 95 s. Skipped when that recording is missing. It was made with a windowed
  `gt4-run --load-state .../tsukuba-4100.state --record-input .../tsukuba-lap.input` (no `--options`, so the
  gameplay options stay neutral as in the replay); a new recording needs `--update --only lap`. The recording's hash
  goes into the manifest like a state's.
- The GS captures in `~/Library/Application Support/GT4/captures/` (`carselect`, `grid`, `lagunaseca_race`, `menu`,
  `race`, `replay`, `route5_race`, `start`, `title`, `tsukuba_race`, `video`) with
  `gs-replay <capture> --renderer hw --hw-game --frames-dir`, every frame, at `--hw-scale 1` and `2.5`.

`--list` prints the 31 run ids; `--only <regex>` runs a subset (`--only 'capture/race'`, `--only '^state/'`).

Both kinds of run compile pipelines synchronously (`PS2_HW_PIPELINES=sync`, `--hw-pipelines sync`). With the default
async pipelines a draw uses the ubershader until its specialised pipeline is ready, so which of the two drew a frame
depends on timing, and the two differ by a few bits on some pixels: the Tsukuba capture's frame 5322 at 2.5x came out
three different ways in eight replays. Synchronous runs are reproducible.

## What it tests

By default the game is the installed one (`~/Library/Application Support/GT4/build`) relinked against this
checkout's `build/libgt4runner.a`, `libgt4hooks.a` and `libps2runtime.a`, after a `cmake --build build`; the
replays use `build/gs-replay`. So the gate checks the working tree: runtime, renderer and hook code. Changes to the
recompiler or to `gt4/hooks/*.txt` need a `prep` run first; the gate refuses to relink when `runtime/include` no
longer matches the installed kit's headers.

- `--installed` runs the installed `gt4-run` as it is (before #142 it ignores `PS2_HW_PIPELINES`);
  `--runner <path>` and `--gs-replay <path>` take other binaries.
- `--no-build` skips the build; `--keep` keeps every dumped frame.

## Where things are

Everything lives next to the installed game, never in the repository (the frames are the game's):
`~/Library/Application Support/GT4/frame-gate/`

- `manifest.tsv`: one line per frame (`id`, frame number, SHA-256 of the dumped PPM), plus `input` lines with the
  SHA-256 of each state and capture used. A state or capture that changed since the manifest makes the gate stop with
  exit 2 ("inputs changed"): `--update` those runs.
- `memcard.ps2` and `car-select.state`: copies made by the first `--update` of the current memory card and of
  `states/slot1.state` (the user's quick-save slot, which playing may overwrite). Every run gets a scratch copy of the
  card. Delete them and `--update` to take new ones.

Frames of runs that changed, and the logs, stay in the work directory the summary prints (under `$TMPDIR`); runs
that did not change are deleted as they finish.

## Reading the summary

```
  state/race-5300               300 frames     0 changed  first -
  capture/race@2.5x              10 frames     3 changed  first 05602
frame-gate: 1706 frames compared, 3 changed in 1 runs, 0 failed, 172s
```

`first` is the first frame of the run whose hash differs (or that is new); `N new` / `N missing` mean the run dumped
frames the manifest does not have, or fewer. A run that exits non-zero or dumps nothing counts as failed. Exit
status: 0 nothing changed, 1 a frame changed or a run failed, 2 the gate could not run or an input changed.

The gate takes `run.lock` (`~/Library/Application Support/GT4/run.lock` with its PID, as the project CLAUDE.md
asks) and stops if another live process holds it; a lock whose PID is dead is removed.
