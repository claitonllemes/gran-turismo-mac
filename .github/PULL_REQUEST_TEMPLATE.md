## What and why

<!-- What the change does and the issue it closes (Closes #123). Say what it improves: performance, correctness or maintenance. -->

## How it was verified

<!-- What you built, ran and compared. Say plainly what you did not check, for example "builds, not checked in the app". -->

- [ ] `cargo test --manifest-path prep/Cargo.toml` passes (if `prep/` changed)
- [ ] The frame gate reports 0 changed frames, or the changed frames are explained (if the runtime or renderer changed)
- [ ] A speed claim comes with a measurement, or says "expected, not measured"

## Checklist

- [ ] No game data: no ISO, memory card, save state, generated C++, capture or build
- [ ] No code copied from a project with an incompatible license
- [ ] New options are off by default and leave the game unchanged when off
- [ ] Docs updated (`docs/`, README) if behaviour or options changed
- [ ] Code, comments, commits and docs are in English
