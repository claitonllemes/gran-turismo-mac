# Headless runs, test states and menu paths

How changes are checked in a running game without a window: the `gt4-run` flags that matter, the save states that
exist, the button presses that reach each screen of the US disc, the frame gate's substitutes, and the methods that
found values in the game's code. Unit tests and the build are in `docs/building.md`; renderer measuring traps are in
`docs/gs-renderer.md`, "Hunting a defect or a slow scene".

## Running headless

A check runs the installed game, or the installed game relinked against this checkout's libraries in the scratchpad
(`tools/relink.sh`, the relink skill), without `--window`. A run takes about 10 s per 5000 frames at the default scale
and about 40 s per 9000 frames at `PS2_SCALE=1` on the Arcade path.

- `--press <frame>:<button>[:<hold frames>]`, one flag per press. zsh does not split a variable holding several
  `--press` flags: write them out or use an array, and write `"${f}:cross"` in loops.
- A headless run has no VU or render thread (`run_window` starts them, `runner/window.cpp`): EE, VU1, the GS front end
  and the Metal encode share one thread, so wall ms per frame is the serial sum of all of them, not the windowed frame
  period (#322). `PS2_HW_WAITS=1` adds about 15% of the samples in clock reads: never use it for CPU time. A claim
  about the 60 fps floor comes from a windowed run with `PS2_SPEED_LOG=1`: busy ms per thread is (100 - `idle emu` /
  `vu` / `gs`) x 16.7 ms, and the render thread (`gs`) is the critical one (8.0-8.5 ms on New York and Tokyo at 2.5x).
- `--frames N` stops at frame N. `--frames-dir <dir> --frame-every N` dumps frames; the folder must exist. Dumps are
  the GS frame, not the window's presentation, and `--frames-dir` turns off the threads, so never use it in timing runs.
- `--save-state <frame>:<file>` keeps only the last flag given, and a state at the last frame of `--frames` is never
  written. `--load-state <file>` with `--run N`: N counts frames after the loaded state.
- `--memcard <path>`: a path that does not exist acts as an empty card. Work on copies of the player's card.
- `--record-input` / `--play-input` record and replay the pad per vblank (#146), so a hand-driven recording can replace
  a long press script. Record without `--options` (camera_360 changes the right stick).
- Iterate from a state saved at the target screen instead of replaying the whole path.
- In GT4's menus Triangle opens "Exit Options?" (then Cross), Circle does not go back, and plain 6-frame presses are
  missed on the save dialogs: hold them (`cross:10`).

## The speed line

`PS2_SPEED_LOG=1` prints it once a second in a windowed run. The hardware renderer's fields (#339, #355):

- `GPU N%` and `gpu ms/f: gs A window B busy C`: GPU time per emulated frame. `busy` is the union of every command
  buffer's interval, and `GPU %` is the same number over the second: judge the GPU budget by it. `gs` (frames, uploads,
  write-backs) and `window` (read-out, MetalFX, bloom, window pass) are sums of each buffer's start to end, so they
  include time spent sharing the GPU or waiting beside another buffer: `gs` + `window` is above `busy`, and `gs` alone can
  be when two frames overlap or a write-back splits one. Logs from before #355 read `GPU %` too low (Tokyo at 5x 36-41 %
  instead of 76-82 %).
- `wait N ms/f (write-back .. settle .. download .. semaphore ..)`: the render thread's time blocked on the GPU per
  frame, always printed; the classes that blocked follow with ms per frame and waits per second. `write-back`: a target's
  pages for a CPU read of GS memory; `settle`: the pages a put-off write-back owes (#346); `download`: pages the EE reads;
  `semaphore`: all command buffers in flight, so the GPU is behind. This time is not in `gs N%` idle: the thread counts as
  busy while it waits. `readback/s` counts write-backs, also those that found the GPU done.
- `longest message N ms (type)` and `longest poll N ms (step)`: only over 20 ms. The first is the longest message of the
  render thread (up to 8 GIF packets count as one), the second the longest step of the window's event loop (`events`:
  the system's own queue; else the event handled).
  A step of 46-75 ms at the first arrow key was AppKit filling the Window menu to look the key up (#352); the runner now
  does it before the game starts (`warm_key_events`). `--press` never reaches AppKit, so runs with simulated presses
  cannot show a cost of this kind.
- `RAM N MB footprint N MB`: the resident size, and `phys_footprint` (what Activity Monitor shows: it counts compressed
  pages and most of the GPU's memory). `textures N M MB gpu mem K MB` (#366): the texture cache's entries and what Metal
  allocated for them, and the device's whole allocation (targets, buffers and the window's textures too). Over a long
  drive the cache rises to 128 MB and stays about there, and the other three stay flat; `docs/gs-renderer.md`,
  "Textures and CLUTs", has the eviction rule.
- `cb ms: queue sched run callback`: averages per frame command buffer, not per frame. A write-back makes two buffers of
  a frame, so `run` drops in a slow second.
- `gs` and `busy` follow the GPU clock, which macOS sets by itself: at 2.5x the same scene reads ~5.2 ms at ~1360 MHz and
  11-14 ms at 450-650 MHz, both at 60 fps, and `busy` x clock stays about the same from second to second (#369). So a GPU
  time is only a number with the clock beside it (`GT4-dev/issue346/gpuclk.c`), and render-thread ms with the cycles.
  Compare the same seconds of two runs.

## Test states

States live in `~/Library/Application Support/GT4/states/`. As of 2026-12-04 there are `newyork-12700.state` and
`tokyo-12800.state` plus the player's quick-save slots (`slotN.state`, whose content changes when they save). The
older Nordschleife, Laguna Seca, Tsukuba and Route 5 states and the GS captures were lost around 2026-12-02, so issues
naming them cannot be re-run as written; remake a state with a recipe below. Remaking one race state per
representative course is the first step of a per-course GPU survey.

A state carries the button setup of the save it was made from (Cross accelerates; the player's RT may not), and every
game update changes the state version, which refuses older slots.

On 2026-12-17 `states/` no longer existed; the recipe below remade `newyork-12700.state`, `tokyo-12800.state` and
`newyork-grid-12200.state` (the New York grid, cars still, countdown) in `~/Library/Application Support/GT4-dev/issue322/`
(#322). Save the grid with the New York presses minus `12300:cross`, `--save-state 12200:<file> --frames 12300`.

City courses (#229), about a minute each: Arcade on an empty card with the Ford Ka, at the 1080p defaults (2.5x,
COLOR32, widescreen, progressive). The Arcade path below, then `7600:down 7700:cross` (City Courses); New York
`9100:cross`, Tokyo `9100:right 9200:cross`; then `cross` every 400 frames (New York 9500-12300, Tokyo 9600-12400).
Race frames from the state: `--load-state <state> --press "${f}:cross:2200" --run 900`.

## Menu paths (US disc, frames from boot)

With a card holding a GT Mode save that resumes on the map (cursor on Home):

- GT Mode map: `300:start 600:cross 1400:down 1500:cross`; the map is up by 3200. prep's exploration script (start,
  then Cross every 300 frames) reaches a Nürburgring race from there, loading from about 3600 and racing by 3900.
- License B-1: from the map `3200:down 3300:cross 3600:cross 3900:cross 4200:cross 4500:cross`, driving by about 4400.
  Holding `4800:cross:1000` overshoots the box: the FAIL / RETRY / EXIT screen is up from about 5500 (save at 5650).
- License B-1 demo (#419), from the map at 900 with the cursor on Home: `1000:down:6 1100:cross:6 1400:cross:6 2000:cross:6 2800:right:6 2900:cross:6`,
  over by 4400.
- License A-1 demo: from the map `3200:down 3300:cross 3600:cross 4400:right 4500:cross`, about 7400 frames.
- Boot to License A-1 driving (#234, used as a frame gate substitute): `300:start 600:cross 1400:down 1500:cross
  3200:down 3300:cross 3600:cross 3900:cross 4200:cross 4500:cross 4800:cross:1000`.
- Screen Settings, cursor on Aspect Ratio at 4800: `300:start 600:cross 1400:down 1500:cross 3200:cross 3800:right
  3860:down 3950:cross 4400:right 4460:right 4520:cross`. 16:9: `4800:cross 4860:down 4920:cross`, then OK with
  `4980:down 5000:down 5020:down 5040:down 5100:cross`.
- HDTV 1080i (#161, with `--progressive --widescreen`): Screen Settings, then `4800:down 4840:down 4880:down
  4920:cross 4960:down 5000:down 5040:cross 5080:down 5120:cross 5300:right 5360:cross` (HDTV picked, its test dialog
  confirmed), `5600:down 5700:cross` (OK), `5900:triangle 6050:cross` (leave Options, Home by 6500), `6600:triangle`
  (map); the License B-1 path then starts at 6900 (`6900:down 7000:cross`, Cross at 7300-8200, hold `8500:cross:1000`):
  the fail screen is 576x960 from about 9300.
- Controller setup (#167): the Screen Settings path up to `3950:cross`, then `down` four times from 4400, `up`,
  `right`, `cross` (about 4950). In its dialog the first horizontal press on the bottom row is ignored.
- Saving: Options -> Home lands with the cursor on Options; `down down cross` is Save, then held `cross:10` presses. A
  save made from Home resumes at Home (cursor on Garage), which shifts every path above.
- Saving from the boot, with a save that resumes on the map (#376): `300:start 600:cross` has the map up by 900, cursor
  on Home; `1000:cross:6` is Home, then `1600:right:6 1660:down:6 1720:down:6 1780:down:6 1860:cross:10 2060:cross:10` and
  `cross:10` every 200 frames from 2400 to 2800 save the card by 3000. Two such runs differ only in the card's directory
  times and their ECC. After a loaded state the game refuses to save, "a different memory card has been inserted", unless the card is the file the state was made with (#420).
- License B-1, bronze (#376): Cross held for 515 frames from 7 frames before the clock starts, then Square for 200 stops
  in the box at 10.432 s (505 stops too early to count, 535 is 10.832). RETRY / EXIT: `down cross`; `triangle` on the
  test's page leaves it, and only then the diary has the day.
- Sunday Cup, first race (#390), from the map with the cursor on the License Center at 3580: `3620:right 3700:cross
  4000:cross 4300:cross 4600:cross 4900:cross` is the race's page. `5200:cross` drives it; `5260:right 5320:cross
  5700:cross 6000:cross` is B-spec, which finishes by itself at about 13,700.
- Power & Speed, 400 m, from the boot with a save that resumes on the map with the cursor on Home: `300:start 600:cross
  3510:right:6 3560:up:6 3610:up:6 3660:right:6 3720:cross:6 4100:cross:6 4500:cross:6 4900:cross:6 5340:cross:1100` is a run;
  `cross:6` at 6600, six `right:6` from 6900 every 50 and `7250:cross:6` leave it. `--speed-tests <file>` keeps its speeds.
- Sunday Cup, first race in B-spec from the boot, with every event already won (#420, `skipintro 1`): `300:start 600:cross 1000:down:6 1060:right:6
  1140:cross:6 1440:cross:6 1740:cross:6 2040:cross:6 2340:cross:6` is the race's page, `2670:cross:6 2780:cross:6 3080:right:6 3140:cross:6 3500:cross:6
  3800:cross:6` drives it: 4 laps are over by about 18,500, the prize is shown by 20,400. Then `20500:cross:6` is the result's menu (Retry, Replay, Save
  Replay, settings, exit): Save Replay is `20620:right:6 20680:right:6 20740:cross:6` and `cross:10` at 21000, 21250 and 21500; leaving to Home is
  `20620:left:6 20700:cross:6 21200:triangle:6 21500:triangle:6 21800:left:6 21860:up:6 21940:cross:6`, and Save `22540:right:6`, `down:6` at 22600, 22660
  and 22720, `cross:10` at 22800 and 23000.
- FF Challenge (#423), from the map as above: `1140:cross:6 1400:down:6 1500:cross:6` is its rules, `1800:cross:6` the race list or the refusal. Professional
  Events: `1000:down:6`, `right:6` at 1060, 1200 and 1300, `1450:up:6 1650:cross:6`; World Classics is the sixth event.
- Garage from an event (#426, `skipintro 1` and `eventgarage 1`): on the FF Challenge's rules, `1750:left:6 1850:cross:6` is the garage by 2050, its cursor on
  Country; the first car is two `down:6` away, then `cross:6` is its page and `cross:6` again Get In, back on the event about 100 frames later. One-make
  races of Alfa Romeo: `1000:up:6 1100:cross:6 1500:cross:6`, `right:6` at 1720, 1760 and 1800, `1840:cross:6`.
- The shops (#436, `skipintro 1` and `ownedcars 1`), from the boot with a save that resumes on the map with the cursor on Home, `300:start 600:cross` and then:
  Hyundai's new cars `1000:right:6 1060:right:6 1200:cross:6 1650:cross:6 1950:cross:6`; Nissan `1000:right:6 1060:right:6 1120:down:6 1200:cross:6
  1500:right:6 1560:down:6 1620:down:6 1700:cross:6`, `2000:cross:6` its new cars or `1960:down:6 2050:cross:6` its Classics; Used Car Showroom I
  `1000:right:6 1060:right:6 1120:up:6 1200:cross:6`, II `1000:down:6 1060:right:6 1120:down:6 1200:cross:6`, Historic `1000:down:6 1060:down:6 1120:left:6
  1200:cross:6`. The first visit after the line-up changes shows a notice, which `cross:6` at 1650 closes; without it the same press
  opens the lot's first car. `down` held from 1800 scrolls the list.
- Buying (#436) writes the card, so use a copy: on a dealer's car `2300:cross 2450:cross 2600:cross 2700:right 2780:cross:10` buys it, then `right` and `cross`
  is No to getting in and `cross` closes "Purchase complete". Selling is Home, Garage, the car's page, Sell: `right` and `cross` twice, the cursor starts on Cancel.
- Arcade's laps (#420, `skipintro 1`): `300:start 600:cross 1000:cross:6 1600:right:6 1660:down:6 1740:cross:6` is the Options menu, `2300:down:6
  2360:cross:6` Arcade's settings, `2700:cross:6` the laps slider (`right` held moves it); after `cross`, five `down` are on OK.
- Replay Theater from the boot (#420, `skipintro 1`): `300:start 600:cross 750:triangle:8 850:cross:8` is the title, `1200:down:6 1260:cross:6` the
  theater, `1800:right:6 1860:cross:6 1950:right:6`, `up:6` at 2010, 2050 and 2090 and `2150:cross:6` play the first replay.
- Power & Speed (#379), from the map with the cursor on Home at 3500: `3510:right:6 3560:up:6 3610:up:6 3660:right:6
  3720:cross:6` enters it, `4100:cross:6` is the Test Course (`right cross` Las Vegas), `4500:cross:6` 0-400 m (`right` 0-1,000
  m, twice top speed), `4900:cross:6` Start. The light goes green at about 5357.
- Driving Aids page (#421), from a race's page with the cursor on A-Spec at 4260: `4300:right:6 4350:right:6 4420:cross:6` is Settings, `4640:down:6
  4720:right:6 4800:right:6 4880:right:6`, five `down:6` 60 frames apart from 4960 and `5280:cross:6` the page, cursor on Cancel. `up:6`, `cross:6`, `left:150`, `cross:6` puts
  one aid at 0; from ASM oversteer three `down:6` are on OK.
- Leaving a Power & Speed test: `start`, two `down`, `cross` (no confirmation), then `left cross` and the map is up.
- Driving Missions, from the map with the cursor on Home at 2600: `2620:down:6 2680:down:6 2760:cross:6`. Special Condition Events: `2620:down:6
  2680:down:6 2740:left:6 2800:left:6 2880:cross:6`. A card to try with some of them completed: the ignored launcher test
  `completes_missions_and_events_on_a_copy` (#380).
- Presents (#410), with the card made from a new game: Cross every 110 frames from 1300 takes them, about 550 frames each, then the map opens on Home.
- From Home: `triangle` opens the map (cursor on Home), `down` is the License Center, then `cross` every ~300 frames
  reaches B-1 driving about 2100 frames after the map.

- Arcade with a Chrysler PT Cruiser (#419), from the car selection with the cursor on Ford (about 4100): `right cross` is Chrysler, the first car is the
  PT Cruiser.
- Garage by country (#419), from the map at 900 with the cursor on Home: `1000:cross:6 1600:cross:6 2000:cross:6`, eight `down:6` 40 frames apart from
  2100, `2440:cross:6` lists the Swedish cars.
- Replay Theater, from the title: `down cross`; in the list `right cross` picks a replay, `right`, `up` three times and `cross` play it.
- The attract race on George V (Paris, night), with a save that resumes on the map and `skipintro 1`: `750:triangle:8
  850:cross:8` leaves GT Mode, the title is up by about 1130, `1200:triangle:8 1320:cross:8`; the race runs from about 1650.
  Heaviest around 2800 (25k draws).

From a new card to a saved GT Mode card (#352, `--options` with `skipintro 1`):

- `300:start 600:cross` opens the name entry with the cursor on Enter: a Cross there is an error (no name). Type first:
  `1000:left:6 1060:cross:6 1120:right:6 1180:cross:6` (the name is "L"), then `1500:cross:10 1800:cross:10 2000:cross:10`.
  The format question starts on Cancel: `2200:right:6 2260:cross:10`. Then `cross:10` every 300 frames from 2600; the card
  is saved by about 2600 and the title is up by about 5500. Keep the `--memcard` file for the next runs.
- With that card: `300:start`, title up by about 530, `700:down:6 760:cross:6`, map up by about 1200, `1300:cross:6` is Home.

On an empty card (Arcade, #228, #231):

- `300:start 1900:left 2000:cross` (cancel creating data), `2500:right 2600:cross` (start the game; the opening movie
  plays), `2900:start 3300:start` (skip movie and title; Arcade selected by about 4500), `4500:cross` (Mode Selection),
  `5900:cross` (Single Race, four clips, up by about 7400), `7600:cross` (World Circuits, up by about 9000, cursor on
  Nürburgring). Each `right` moves one course; `cross` picks it, then `cross` every 400 frames from 9800 to 13800
  reaches the race (running by 16000).
- Single Race course counts on an empty card: 8/19, 9/13, 5/11, 3/7.
- The opening movie alone (no input, a real card) runs from vsync about 900 to about 11850.

## Frame gate and its substitutes

`tools/frame-gate/frame-gate.sh` (the frame-gate skill) needs its states and captures. It copies `states/slot1.state`
even with `--only`, refuses to relink when the installed kit's `runtime/include` lags the repo (relink with
`tools/relink.sh --force <scratch>` and pass `--runner`, #292), and takes `run.lock` itself, so do not hold the lock
while starting it.

Without its inputs, the substitute is two relinked runners (before and after) on the New York and Tokyo states,
`cmp` of 300 frames each, or the boot-to-License-A-1 press run above with `--run 7000 --frame-every 10`,
`PS2_SCALE=2.5` and `PS2_HW_PIPELINES=sync`.

## Windowed runs

A window opens only when the check needs one, under `run.lock` (root CLAUDE.md). A binary run straight from a shell is
not frontmost (App Nap, occluded presents) and runs slow. A run gets focus through a copy of `GT4.app` holding the
relinked binary, ad-hoc signed: `open -n -W --env VAR=val --stdout <log> --stderr <log> -a <scratch GT4.app> --args
...`.

A window that loses the focus pauses the game (#428) unless the run is scripted (`--press`, `--axis`, `--play-input`,
`--record-input`, `--run`, `--frames` or `--save-state`). A timing run with only `--load-state` stops when another app comes
to the front: give it `--run N`.

## The launcher on an empty data folder

`HOME=<scratch>/fresh-home launcher/target/debug/gt4-launcher` (after `cargo build` in `launcher/`): data goes to
`<fresh-home>/Library/Application Support/GT4` and the shader cache to `<fresh-home>/Library/Caches/GT4`, so Install,
Cancel, Uninstall and Delete All Data never touch the real folders. Wipe and recreate the folder before each relaunch
and stop the previous one with `pkill -f target/debug/gt4-launcher`; its stdout shows the steps. Screen-reading tools
cannot see the unbundled binary; wrapping it in a temporary `.app` with its own bundle id works.

`build/package/Gran Turismo 4.app` can be an old package with its own kit: opening it prepares the install again with
old code (it undid #247 once). Open the launcher with `cd launcher && cargo run`.

To try an update without publishing one (#383), a debug build reads the releases from `GT4_UPDATE_FEED`: a `file://` or
`http://` address of a JSON shaped like GitHub's `releases` answer, whose DMG may be local too. *Update* needs an app to
replace, so put the debug binary and `build/package/kit` in a throwaway `.app` with an `Info.plist` and sign it with
`codesign -s -`. The launcher that opens after the swap comes from `open`, with the real `HOME`: give the fake new
version a script as its executable, not the launcher.

## Finding values in the game's code

- A runtime value: `PS2_DUMP` and a RAM scan, then `PS2_WATCH=<hex addr>,<hex len>`; inside callees `pc` is stale,
  read `ra` (#30).
- RAM inside a save state starts at offset 0x5B4 (state version 7); match `ram[0x100000:0x100100]` to find it. Values
  can be changed there and the state loaded (#168).
- A fast loop without prep: patch a copy of a `generated/unit_XXXX.cpp` with a dump or a change, compile it with the
  install's `build.ninja` flags and relink in the scratchpad (#164). A diagnostic hook otherwise needs a prep run
  (about 3-4 min); `--patches` does not affect recompiled code, whose constants are baked in.
- Audio: `PS2_DUMP_AUDIO=<file.wav>` and `cmp` for byte-identical sound (#164).
- Save contents are encoded: check a save by loading it, not by scanning the card for values (#30).
- A picture's source on the disc: dump textures (`PS2_HW_DUMP_TEXTURES`) on a headless run to the screen and search a
  row of the dump as raw bytes in the file extracted with `prep vol-extract`; `prep tex1-find` handles PSMT4 only.
- REA and Ghidra have no R5900 support. Facts about the game's code and data found this way: `docs/game-notes.md`.
