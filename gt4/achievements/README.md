# The achievements' catalogue

`catalogue.txt` is the one list of achievements (#373, #375). The game reads it to decide when one is earned, the
launcher to show it (`launcher/src/achievements.rs`, whose tests check the whole file).

- **Format:** `[id]` blocks of `key = value` lines, because the C++ side has no JSON or TOML reader and a few lines of
  code read this one on both sides. The other text files between the two sides (hooks, `prep.stamp`) are lines too.
- **Place:** in `gt4/`, which `prep.stamp` hashes: a new list prepares the game again, so the game and the launcher
  never hold two different ones. Each side compiles the file in; nothing is installed or looked up at run time.
- **The game's side (#390):** `catalogue.cpp` reads the file, `disc_tables.cpp` finds the disc's tables in the PS2's
  memory, `evaluate.cpp` has the conditions, `hooks.cpp` says when to look at them. `build/achievements-check` tests
  every kind on a made-up career; with a save state as its argument it prints the progress of the career in it.

## Rules

- An id never changes and never leaves the file once released: the file of what was earned (#376) names it.
- A new achievement is a new block, plus its id in the test's list. The ones already earned are not touched.
- The names in Portuguese, the levels and the rules are the player's. A change goes back to the player.

## Keys

A line that starts with `#` is a comment. Text is UTF-8. Only the first `=` of a line separates.

| Key | Holds |
|---|---|
| `group` | the group in the list |
| `level` | `bronze`, `silver`, `gold` or `legendary` |
| `phase` | `2` keeps it out of the list and its total until it works (#379); left out, it is 1 |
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
| `cars-owned` | the members of a set with a car in the garage: a member is the start of a car's label, or several separated by `/` | `set` |

| Kind | True when | Parameters |
|---|---|---|
| `used-car-bought` | a used car is bought | |
| `win` | a race or a championship is won, and every parameter given holds | below |
| `top-speed` | the top speed test passes that speed | `kmh-over` |
| `car-power` | a car in the garage has more power than that | `ps-over` |
| `acceleration` | the car goes from 0 `to-kmh` in less time than that | `to-kmh`, `seconds-below`, `driver` |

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
| `start=last` | the car started last |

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
- **Not tried in the game yet:** 5,000 km in total, 300 and 400 km/h, 100 and 1,000 PS, 0 to 100 km/h in 3 seconds.

## What a condition can and cannot see

- **Completion:** 589 results, without the licenses: every race of every event, each championship's own result and the
  34 missions. Checked against the game: a career edited to 100 of them reads 16.9 % on Home.
- **PS** is the car as it is now, with its parts and its wear. On a won race the game is asked for it; in the garage it
  is the number the game last wrote there, when the player got in or out of the car. A car whose power the game hides
  has no number, so it earns nothing by its power.
- **The first car** is the oldest one the diary says was got. The diary keeps 2,922 days: once it is full the first
  one is gone, and `car=first` is never true.
- **The Test Course** keeps only the ten best runs of each test, so a run that is not among them does not count.
- **A championship driven by the player** is known only for the races seen since the game was opened: closing the game
  in the middle of one loses it.
- **What was already earned** when a save is loaded: the kinds that count, and `used-car-bought`, `top-speed` and
  `car-power`. A `win` needs the race itself.

## Sources

The disc and the installed program, as said above. The rule for a won event comes from GT4 Revisited (MIT).
