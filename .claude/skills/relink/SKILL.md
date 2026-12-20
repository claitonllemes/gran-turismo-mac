---
name: relink
description: Try a runtime, renderer or hook change on the installed GT4 without touching the install - relink the installed game objects against this checkout's build/ libraries in the scratchpad, then run it headless under the run lock. Use when a change to runtime/, runner/ or gt4/ needs a game run, not a prep run.
---

The repo path has a space, and the game's link step breaks on paths with spaces; the install
(`~/Library/Application Support/GT4/`) is the player's and is never written to. So the game is relinked into the
scratchpad. Changes to `recomp/` or to `gt4/hooks/*.txt` need a `prep` run instead: a relink does not pick them up.

## Relink

```bash
tools/build cpp
tools/relink.sh <scratchpad>/relink          # -> <scratchpad>/relink/gt4-run
```

- Exit 2 "differs from the installed kit": a header the game objects include changed since the last `prep`. Either
  ask the user for a `prep` run, or `tools/relink.sh --force` when the differing headers change nothing the game
  objects use (layouts, inline code they call); say "forced relink" wherever results are reported.
- Exit 1: link error, the first lines are printed, the log is `<out>/link.log`.

## Run it headless

One game run at a time across sessions: take the lock first, release it when the run ends.

```bash
L="$HOME/Library/Application Support/GT4"
mkdir "$L/run.lock" && echo $$ > "$L/run.lock/pid"     # if it exists: is its PID alive? (kill -0); dead = stale
PS2_SCALE=2.5 PS2_HW_PIPELINES=sync <scratchpad>/relink/gt4-run "$L/core.elf" --disc "$L/disc.iso" \
  --memcard <scratchpad>/card.ps2 --progressive --widescreen --load-state "$L/states/<state>.state" \
  --run 300 --frame-every 10 --frames-dir <scratchpad>/frames < /dev/null > <scratchpad>/run.log 2>&1
rm -rf "$L/run.lock"
```

- Use a scratch copy of the memory card (`cp "$L/memcard.ps2" <scratchpad>/card.ps2`): the game writes it at exit.
- Which states exist: `ls "$L/states"`. Presses: `--press "<frame>:cross[:hold]"`. Timing: `PS2_SPEED_LOG=1`.
- Compare frames with `cmp` against a run of the installed binary (`$L/build/GT4.app/Contents/MacOS/gt4-run`), or
  use the frame gate skill, which relinks by itself (`--runner <scratchpad>/relink/gt4-run` reuses a forced relink).
- No window unless the user asked for one; the user checks the change in the app.

## Open a window for the user

A bare relinked `gt4-run` has no per-app Home button setting, so the controller's Home press opens the macOS Games app
(#120). To open a window for the user, copy the installed bundle into the scratchpad, put the relinked binary in it and
sign it ad hoc, then run the binary inside it (same bundle identifier, so the setting applies; the log then says
"setting lets the game take it"). The install itself is never written to:

```bash
rm -rf <scratchpad>/GT4.app; cp -R "$L/build/GT4.app" <scratchpad>/GT4.app
cp <scratchpad>/relink/gt4-run <scratchpad>/GT4.app/Contents/MacOS/gt4-run && codesign --force --deep -s - <scratchpad>/GT4.app
```
