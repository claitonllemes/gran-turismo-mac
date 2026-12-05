# gt4/ (native hooks into the game): rules

Loaded when working in `gt4/`. Each hook and its option are described in `docs/native-hooks.md`;
addresses and data layouts found so far are in `docs/game-notes.md`.

- A change to the game is a C++ hook here, listed by address in `gt4/hooks/<disc code>.txt` (`SCUS-97328.txt`),
  picked up by a prep run. Hooks, not ELF patches; any instruction outside a delay slot can be hooked.
- Every option is off or neutral by default, so the game plays as on a PS2. A PS2 trait that on a Mac controller only
  shows as a defect is fixed always, with no option (epic #132).
- Nothing writes into save data unless the game itself would (lessons of #30).
- Player options live in the runner's in-game menu and in `options.txt` in the GT4 folder; options that must be set
  before start also go in the launcher.
- Temporary diagnostic hooks need a rebuild each time; revert them with `git checkout -- gt4/ runtime/` and rebuild,
  so the installed game is clean.
- Facts from GPL-licensed projects (addresses, formulas) are taken as facts only; their code never enters this repo.
