# The achievements' catalogue

`catalogue.txt` is the one list of achievements (#373, #375). The game reads it to decide when one is earned, the
launcher to show it (`launcher/src/achievements.rs`, whose tests check the whole file).

- **Format:** `[id]` blocks of `key = value` lines, because the C++ side has no JSON or TOML reader and a few lines of
  code read this one on both sides. The other text files between the two sides (hooks, `prep.stamp`) are lines too.
- **Place:** in `gt4/`, which `prep.stamp` hashes: a new list prepares the game again, so the game and the launcher
  never hold two different ones. Each side compiles the file in; nothing is installed or looked up at run time. The
  C++ half is not written yet.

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
| `missions-completed` | the missions completed | |
| `mission-sets` | the sets of missions complete, by the rule the game uses to give the set's car | `set` |
| `a-spec-km` | the career's own total of A-spec kilometers | |
| `game-percent` | the completion on the game's Home screen | |
| `course-tests-one-car` | the Test Course tests (400 m, 1,000 m, top speed) run by the car that has the most of them | |
| `car-decades` | the decades, `from` the first `to` the last, with a car in the garage | `from`, `to` |
| `cars-owned` | the members of a set with a car in the garage | `set` |
| `places-in-a-row` | the finishes in that place since the last one in another | `place` |

| Kind | True when | Parameters |
|---|---|---|
| `used-car-bought` | a used car is bought | |
| `win` | a race or a championship is won, and every parameter given holds | below |
| `top-speed` | the top speed test passes that speed | `kmh-over` |
| `car-power` | a car in the garage has more power than that | `ps-over` |
| `own-record-beaten` | a record of the player's, older than that, is beaten | `days-over` |
| `photo-travel-photo` | a photo is taken in Photo Travel | |
| `acceleration` | the car goes from 0 `to-kmh` in less time than that | `to-kmh`, `seconds-below`, `driver` |

The parameters of `win`; all but `of` may be left out:

| Parameter | Holds when |
|---|---|
| `of` | `race`: any race won; `championship`: a series decided on points, first overall |
| `set` | the event is in the set |
| `driver=player` | the player is at the wheel, not B-spec; left out, both count |
| `car=first` | the car is the career's first |
| `parts=none` | no part was ever bought for the car |
| `ps-below`, `year-before`, `km-over` | the car's power, year and odometer |
| `dirt-from`, `oil-km-over` | the car's dirt, and the distance since its last oil change |
| `hours=3-5` | the Mac's clock is at 3:00 or later and before 5:00 |
| `start=last` | the car started last |

A number written `?` is not known yet: its condition is never true, and it must be settled before a release.

## Not checked yet

Nothing in the file was checked on a disc or in the running game.

**On the player's disc**

- Every set with `checked = no`: names, members and size. A set that changes size takes its `target` with it.
- The disc's own label for each event. The members are a guide's headings, several of them shortened there ("World
  Classics", "Dream Car", "Formula GT World"), so they do not match the disc's text as they are.
- Which events are championships and which are single races. The guide counts none among the Beginner events and 4
  among the 9 Professional ones, the only ones that can earn First Love.
- The place each mission set needs, and the 80 license tests and 5 Coffee Breaks as the disc counts them.
- The Skyline GT-R generations (the tuned, race and concept versions on the disc may need a rule), where a car's year
  comes from, and whether used cars reach 100,000 km.

**In the game or on a real card**

- When the game itself calls an event won. For a championship the guide says first place overall is enough, without
  winning each race; for single races it would be every race of the event.
- How the completion is counted. The guide: races and missions count, licenses do not.
- The numbers: 5,000 km, 300 and 400 km/h, 100 and 1,000 PS, dirt 0.8 (GT4 Revisited's top value), and the kilometers
  of a long overdue oil change, which has no number yet.
- Whether a car's PS is the car as it is now (with parts and old oil) or as sold.

**For the player to decide**

- The 30 days of Me Against Me: the game's calendar or the Mac's.
- Whether a B-spec result counts for Small Hours and Always the Runner-up. The decisions name the other groups only; the
  file lets both count.

## Sources

The event names, the events of each hall, the mission sets and the Skyline GT-R chassis codes come from a fan guide,
https://home.hccnet.nl/paul.schuurmans/gt/gt4.html, read on 2026-12-23. The makers' events are its 49, grouped by the
country of the maker. The top value of dirt comes from GT4 Revisited (MIT).
