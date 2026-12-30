# The achievements' catalogue

`catalogue.txt` is the one list of achievements (#373, #375). The game reads it to decide when one is earned, the
launcher to show it (`launcher/src/achievements.rs`, whose tests check the whole file).

- **Format:** `[id]` blocks of `key = value` lines, because the C++ side has no JSON or TOML reader and a few lines of
  code read this one on both sides. The other text files between the two sides (hooks, `prep.stamp`) are lines too.
- **Place:** in `gt4/`, which `prep.stamp` hashes: a new list prepares the game again, so the game and the launcher
  never hold two different ones. Each side compiles the file in; nothing is installed or looked up at run time.
- **The game's side (#390):** `catalogue.cpp` reads the file, `disc_tables.cpp` finds the disc's tables in the PS2's
  memory, `evaluate.cpp` has the conditions, `sprint.hpp` times 0 to 100 km/h, `hooks.cpp` says when to look at them. `build/achievements-check` tests
  every kind on a made-up career; with a save state as its argument it prints the progress of the career in it.
- **What was earned (#376)** is kept by `kept.cpp` in a file of its own, and `edits.cpp` reads what the launcher's save
  editor changed: see "The list of what was earned" below.
- **The notices (#377):** `notices.cpp` says which ones wait and which go together, and gives the runner's window the next one and the list
  (`next_notice()`, `list()`). The window draws them: `runner/achievements.cpp`, `docs/in-game-menu.md`.

## Rules

- An id never changes and never leaves the file once released: the file of what was earned names it.
- A new achievement is a new block above `nothing-left-to-prove`, plus its id in the test's list, and it raises that one's
  target (a test checks it). The ones already earned are not touched, that one included.
- The names in Portuguese, the levels and the rules are the player's. A change goes back to the player.

## Keys

A line that starts with `#` is a comment. Text is UTF-8. Only the first `=` of a line separates.

| Key | Holds |
|---|---|
| `group` | the group in the list |
| `level` | `bronze`, `silver`, `gold` or `legendary` |
| `en`, `pt` | the name |
| `en.how`, `pt.how` | how to earn it, one sentence |
| `when` | the condition: a kind, then its `name=value` parameters |
| `target` | for a kind that counts: how much is enough. It is also the end of the progress; 1 has no progress to show |

`[set <id>]` blocks list what a condition counts: `of` (`events`, `missions` or `cars`), `members` (separated by `|`;
the key may repeat), `includes` (other sets, above it in the file) and `checked`, `no` until the members were compared
with the player's disc.

## Conditions

GT Mode only: an Arcade win never counts. A kind either **counts** up to `target`, and the achievement is earned when
the count reaches it, or is a **fact** about one moment, with no progress. `over` and `below` leave the number itself
out; `from` includes it.

| Kind | Counts | Parameters |
|---|---|---|
| `events-won` | the events of a set that are won | `set` |
| `license-medals` | the tests of the five licenses with that medal or a better one | `medal` |
| `coffee-breaks` | the Coffee Breaks passed | |
| `missions-completed` | the missions won, in first place | |
| `mission-sets` | the sets of missions complete, by the rule the game uses to give the set's car | `set` |
| `a-spec-km` | the career's own total of A-spec kilometers | |
| `game-percent` | the completion on the game's Home screen | |
| `course-tests-one-car` | the Test Course tests (400 m, 1,000 m, top speed) run by the car that has the most of them | |
| `car-decades` | the decades, `from` the first `to` the last, with a car in the garage | `from`, `to` |
| `car-models` | how many different cars are in the garage: a second one of the same, or another paint, does not count | |
| `achievements-earned` | the other achievements in the list of what was earned, whatever the career; the target is all of them | |
| `cars-owned` | the members of a set with a car in the garage: a member is the start of a car's label, or several separated by `/`; with `paint`, only in that paint, by its number in the garage | `set`, `paint` |

| Kind | True when | Parameters |
|---|---|---|
| `used-car-bought` | a used car is bought | |
| `win` | a race or a championship is won, and every parameter given holds | below |
| `top-speed` | the top speed test passes that speed | `kmh-over` |
| `car-power` | a car in the garage has more power than that | `ps-over` |
| `acceleration` | in a Power & Speed test, any of them, the car goes from a standstill `to-kmh` in less time than that | `to-kmh`, `seconds-below`, `driver` |

The parameters of `win`; all but `of` may be left out:

| Parameter | Holds when |
|---|---|
| `of` | `race`: any race won; `championship`: a series decided on points, first overall |
| `set` | the event is in the set |
| `driver=player` | the player is at the wheel from start to end, not B-spec, in every race of a championship; left out, both count |
| `car=first` | the car is the model of the career's first |
| `parts=none` | the car has only the parts it left the factory with |
| `ps-below`, `year-before`, `km-over` | the car's power, year and odometer |
| `dirt-from`, `oil-km-over` | the car's dirt, and the distance since its last oil change |
| `start=last` | the car started last, with at least one other on the grid |
| `a-spec-points-from` | the win is worth at least that many A-spec points, by the game's own count (0 to 200; a B-spec win is worth 0) |

A number written `?` is not known yet: its condition is never true, and it must be settled before a release.

## Sets

Read from the player's disc (SCUS-97328 v2.00) on 2026-12-23 with the project's own reader: the menus' event lists, the
`RACE` and `GENERIC_CAR` tables and the prize car lists of `GT4.VOL`. `cargo test -- --ignored` with `GT4_ISO` set
checks every event of the file against the disc again.

- **Events** are the labels of the menus' lists. The number at the end says what the event is: `_0000` and `_0001` are
  races won one by one, `_0500` is a championship (5 races; `_1000` is 10). The races are the rows of `RACE` that follow
  it, `am_sunday_0001` to `am_sunday_0005`; a championship also has a row, and so a record, of its own.
- **When an event is won:** single races, when every race of it was won; a championship, when its own record is first
  place (GT4 Revisited's notes on `wonRace`; #374 looks at the records in memory).
- **Championships of the Professional hall:** four, the only ones that can earn First Love: Tuning Car Grand Prix, World
  Classics, World Compact and the Gran Turismo World Championship.
- **Missions:** the game gives each set's car when every mission in it is won in first place (`mission_1st`). A mission
  is complete here by the same rule.
- **A car's year** is the u16 at +0x0C of its `GENERIC_CAR` row. 51 cars are from before 1970, and every decade from the
  1960s to the 2000s has cars.

## The numbers

- **Oil, 5,000 km:** where the game starts to take power from a car with old oil (down 5 % at 6,000 km, where the count
  stops). A used car comes with oil as old as its odometer, up to that limit. Read in the game's program.
- **Odometer, 90,000 km:** used cars are sold with at most 100,000 km (60,000 to 100,000 for the ones up to 1990, less
  for newer ones). Read in the game's program.
- **Dirt, 0.8:** the most the game lets a car get. Read in the game's program.
- **0 to 100 km/h in 3 seconds:** timed in the game at full throttle, cars as they are sold, no driver aid changed: Escudo Pikes Peak 2.43 s,
  Minolta 2.70, Formula GT 2.82, R8 race just under 3.00, Toyota GT-ONE 3.08, ZZ2 3.52. A few race cars do it, a road car does not.
- **100 A-spec points (Last to First):** the grid alone says nothing, because GT Mode puts the player last in every race without a qualifying
  lap. The points are the game's measure of how much weaker the player's car is. The number is a choice of the player's (2026-12-24).
- **Not tried in the game yet:** 5,000 km in total, 300 and 400 km/h, 100 and 1,000 PS.

## What a condition can and cannot see

- **Completion:** 589 results, without the licenses: every race of every event, each championship's own result and the
  34 missions. Checked against the game: a career edited to 100 of them reads 16.9 % on Home.
- **PS** is the car as it is now, with its parts and its wear. On a won race the game is asked for it; in the garage it
  is the number the game last wrote there, when the player got in or out of the car. A car whose power the game hides
  has no number, so it earns nothing by its power.
- **The first car** is the oldest one the diary says was got. The diary keeps 2,922 days: once it is full the first
  one is gone, and `car=first` is never true.
- **The Test Course** keeps only the ten best runs of each test, so a run that is not among them does not count.
- **A championship driven by the player** is known only when all of its races were seen, from the first: closing the
  game or loading a state in the middle of one loses it.
- **0 to 100 km/h** counts from the last time the car stood still, on the test's own clock, between two steps of 1/60 s. A run already under way
  when a state is loaded does not count, nor does a replay.
- **What was already earned** when a save is loaded: the kinds that count, and `used-car-bought`, `top-speed` and
  `car-power`. A `win` needs the race itself, and `acceleration` the run: the career keeps no such time.

## The list of what was earned

`achievements.txt` in the GT4 folder (`gt4-run --achievements <file>`; without it the list lives in memory only). One
per player folder, whatever the career, and never written into the save. **The game is its only writer.**

```
gt4-achievements 1
# a comment
earned first-keys 2026-12-23 shown
earned gold-license 2026-12-23 new editor
progress timeline 3
end
```

- **`earned`**: the id, the date by the Mac's clock, `new` until its notice was shown and `shown` after (#377), and
  `editor` while it has the Editor tag. A line is never taken out: loading a state, an older save or another card only
  adds.
- **`progress`**: how far a counting achievement not earned yet is, in the career last played; no line is 0. The target
  is in the catalogue. `nothing-left-to-prove` counts this list and not the career, so its line is always up to date.
- **When it is written:** after an event of GT Mode or a load, only if something in it changed; that includes the
  progress, so the launcher never shows an old one. A career with no progress at all (Arcade before a save is loaded, a
  new game) leaves the progress lines of the one before. It is written to `.partial` and renamed.
- **What a build does not know** is kept: ids, words at the end of an `earned` line, and lines of another kind.
- **A damaged file** (no first line or no `end`, or a line that does not read) is renamed to `.damaged` (`-2`, `-3`) and
  a new one starts with every line that did read. One that cannot be read or renamed is left alone, and the session's
  list stays in memory. Nothing here stops the game.
- **A career already played**, from the card or from a save state, is looked at as soon as it is in memory: what it
  proves is earned at once, marked `(career)` in the log, and gets one summary notice (#377). Notices still `new` when
  the game opens belong in a summary too.

### The Editor tag

`save-edits.txt` in the GT4 folder (`--save-edits <file>`) holds what the save editor changed. **The launcher is its
only writer** (`launcher/src/memcard/edits.rs`), at Save to Card, with the game closed; the game reads it at each load.

```
result e00451b0 590 15 9
days e00451b0 10 400
car e00451b0 296 1
```

- **`result`**: the save's key (a new game draws one and keeps it), the race unit, its best result before the editor and
  the one the editor put there: a license's medal (9 gold, 10 silver, 11 bronze), or a place from 0 in an event or a
  mission (#380). 15 is none. Lower is better, and only a better result has a line.
- **`days`**: the days gone by, before and after. No condition depends on them today, so the game does not read it.
- **`car`**: a car that the editor put in the garage, by its id and its paint: the black race cars. A day of the diary that
  got the same car in the same paint makes it the player's.
- **The tag:** each condition is also counted without the editor's results and cars. An achievement that needs one of them is
  earned with the tag. When the editor turns a silver into a gold, the silver still counts as the player's.
- **The one for the whole list** (`nothing-left-to-prove`) has the tag while any of the others has it.
- **Clearing it:** the save's own diary says what was done in the game: a day of the same test, mission or race with a
  result as good. When the condition holds without the editor, the tag goes, and does not come back.
- **Prize cars (#412):** a car that the game gave for a license, missions, an event or a part of the game that only the editor's results win
  (`prizes.hpp` has what gives each car) is the editor's too, in every condition on the garage. It is the player's once the results are,
  or when the diary has a day that got the same model in another way.
- **No tag:** cars bought with edited credits, and the game's hidden codes (the
  player's decisions). What was edited before this record existed, or by another program, is not known either.
- **Limits:** the diary keeps 2,922 days, and the editor's own Days takes the latest ones out when it goes back. A test
  redone on a day that is gone counts as the editor's again, until it is done once more.

## The notices

- **One moment, one notice for each** achievement it earned, in the catalogue's order. The license medals are a ladder: what they earn at once is one
  notice, the last, with the highest one's badge and name and the others' levels beside its own.
- **A career already played** gives one summary, with the badge of the highest level. A second load before it shows makes it longer. What an earlier
  session left `new` (the game closed first, or ran without a window) goes into a summary at the first evaluation.
- **`shown`** is written when the window takes the notice, not when it is earned, so a notice nobody saw is not lost. With the notices off the
  window takes them at once and shows none.
- A cleared Editor tag gives no notice; an achievement with the tag has it in the notice.
- A new kind of moment needs nothing here: what `update()` returns gets its notice, after the race or the test.

## Sources

The disc and the installed program, as said above. The rule for a won event comes from GT4 Revisited (MIT).
