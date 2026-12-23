# Runner (`gt4-run`: window, audio, controller, in-game menu): rules

Loaded when working in `runner/`. The in-game menu and controls are described in `docs/in-game-menu.md`.

- `gt4-run` lives in `build/GT4.app/Contents/MacOS/gt4-run`, with the launcher's identifier: macOS 27 keeps the
  controller's Home button unless the app is in System Settings' Home Button Overrides (#120). A Home press reaches
  the system only as a single press: test with single presses.
- On a cold cache the hw ubershaders take minutes to compile; the renderer's binary archive in `~/Library/Caches/GT4`
  makes that a 2 s start. Do not rely on Metal's per-app shader cache (a second process under one identifier gets an
  empty one).
- A game launched from a shell is not frontmost and runs slow (App Nap, occluded surface skips presents): windowed fps
  is unreliable. Measure from a save state with `--load-state`, or headless.
- Opening a game window is allowed whenever a check needs one, one run at a time under the run lock (root CLAUDE.md).
- `--press` feeds the pad directly and skips SDL and AppKit: a hitch on a real key press needs a real key event
  (`[NSApp sendEvent:]`, timed) to show (#352).
