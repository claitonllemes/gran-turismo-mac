---
name: frame-gate
description: Run the GT4 frame gate (did this change alter any frame?) on a runtime or renderer change before committing it, and read its result. Use before committing changes under runtime/, runner/ or gt4/, for pure-move splits, or when the user asks for the frame gate.
---

The gate is `tools/frame-gate/frame-gate.sh`; its README (`tools/frame-gate/README.md`) holds the details, read it
one section at a time only when something below does not cover the case.

## Run

```bash
tools/frame-gate/frame-gate.sh --list            # run ids; only the inputs that exist on disk really run
tools/frame-gate/frame-gate.sh                   # build, relink, every run, compare with the manifest
tools/frame-gate/frame-gate.sh --only '^state/'  # a subset (extended regex on the ids)
```

- It takes `run.lock` itself: do not hold the lock while starting it. "run.lock is held by PID n": another session
  is running the game; wait, do not remove a lock whose PID is alive.
- It builds (`cmake --build build`) and relinks the installed game against `build/` (`tools/relink.sh`) on its own.
  Changes to `recomp/` or `gt4/hooks/*.txt` need a `prep` run first.
- "cannot relink": the installed kit's headers lag the repo. Ask for a `prep` run, or relink with
  `tools/relink.sh --force <scratchpad>/relink` (relink skill) and pass `--runner <scratchpad>/relink/gt4-run`;
  report it as a forced relink.
- It runs a few minutes: start it in the background and wait for it to end, do not poll.

## Read the result

- Exit 0: no frame changed. Exit 1: a frame changed or a run failed; the summary names the runs, and their frames
  and logs are kept in the work folder it prints. Exit 2: the gate could not run (message says why).
- Runs whose input is missing are "skipped", not failed: say how many ran and how many were skipped. Since
  2026-12-02 only the newyork/tokyo states exist, so most runs are skipped.
- A pure-move or refactor change must give exit 0. A change meant to alter frames gives exit 1 on the expected runs
  only; `--update` rewrites the manifest, and only after the user agrees the new frames are right.
- Report: commit tested, runs ran / skipped / changed, exit status, and "not checked in the app".
