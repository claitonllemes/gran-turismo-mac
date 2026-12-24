# Achievement badges

One badge for each achievement, named by its id in [the catalogue](../gt4/achievements/catalogue.txt) (#381). The folder is at the
root because both the launcher (#378) and the game (#377) show them.

- `earned/<id>.svg`: the badge in its level's finish.
- `not-earned/<id>.svg`: the same drawing in gray.
- `source/`: what draws them. `python3 badges/source/make.py [id...]` rebuilds all, or only the ids given.

Drawn: the 41 of the first release (13 bronze, 18 silver, 7 gold, 3 Legendary). Missing: the two silver ones of the second phase
(`last-to-first`, `blink-of-an-eye`).

SVG is the only format, on purpose: it is sharp at any size. The launcher reads SVG as it is, like its icons and the logo. The game's
menu draws with CoreGraphics, which has no SVG reader, but these files are only paths (`M`, `L`, `C`, `z`), one clip and one linear
gradient: `runner/badges.cpp` turns them into a `CGPath` and reads nothing else, so keep the files to that. Only `earned/` is compiled into
the game; it draws a badge not earned as the same paths in `make.py`'s two greys. The gradient has two stops and runs down, except on the Legendary ones: 16 stops, some
at the same offset (a hard edge), from the top left to the bottom right.

## Style

- The shape is a squircle (a superellipse, n = 4.6), black at every level, with no border. The level is in the drawing's color, and
  whoever shows a badge writes the level's name beside it: color alone must not carry it.
- The drawing is one real object, whole, modeled with volume, seen in perspective and cut into light and dark. Large solid areas, a
  few true details, no scene and no loose thin parts. It keeps about 30 of the 256 units free at the sides, unless it crosses the
  edge on purpose.
- Bronze, silver and gold are one metal, lighter at the top. Legendary is one sheet of holographic foil over the whole drawing, with two
  white glints (`FOIL` in `make.py`); a rainbow for each part was tried and looked like confetti.
- A subject that reads by its symmetry may face us straight on, and a face may be only the head (`made-in-japan`, `insomnia`).
- It has to be recognized at 24 px, earned and not earned. Look at a new one beside the others before keeping it.
- A bar that holds a badge, such as the notice of a new achievement, ends in the same squircle and not in a round pill.

## Origin

Every drawing is our own: the objects are modeled in code (`bronze.hpp`, `silver.hpp`, `gold.hpp`, `legendary.hpp`) and turned into
flat paths by `stencil.cpp`. Nothing comes from the game, from an icon set or from a font, and no maker, event or game logo appears.
The cars are invented.

## Adding one

1. Model the object as a function in the header of its level, with the helpers of `shapes.hpp`.
2. Add its row to `looks.hpp`: framing and light.
   The game picks a new file in `earned/` up by itself; the launcher has a list of its own, `BADGES` in `launcher/src/art.rs`.
3. A new level also needs its two colors in `METAL`, in `make.py`.
