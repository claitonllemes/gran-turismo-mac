# What we know about GT4's code and data

Facts about the US disc (SCUS-97328) found while working on hooks, the save editor and the renderer: EE addresses,
data layouts and dead ends. Where a hook uses them, `docs/native-hooks.md` describes the hook; the methods that found
them are in `docs/testing.md`, "Finding values in the game's code". Addresses below are EE addresses on the US disc.

## Screen presets and the 3D camera (#30, #64)

- The 3D camera takes the projection's sy/sx from the current video preset in the screen object, not from the flag at
  0x6184F0: ratio = preset[3] * preset[5] / preset[4]. Presets sit at 0x622E90 + 48 * i (0 = 4:3, 1 = 16:9, 2 = 4:3
  progressive, 3 = 16:9 progressive): 4:3 is 275 * 0.97 / 205 = 1.3012, 16:9 is 425 * 0.98 / 240 = 1.735.
- The screen object is `[0x622F4C] + 0x38CB0` (0xA458C0); the live preset is at +36. 0x439108 (hook `wide_mode`) copies
  the 16:9 preset at boot, but thread 19 then calls 0x437608 (from 0x43ABD0), which copies the save's whole 4544-byte
  settings block over the screen object (+8) and puts the 4:3 preset back. The mirror saver is 0x4374A8 (joins at
  0x437580, destination a0, preset at destination + 28).
- Hooks `screen_preset` (0x0043ABE4, after the `jal 0x437608`) and `screen_save` (0x00437580) re-copy the preset after
  loading and put the stashed one back in the save buffer. A first save has no loaded preset, so `screen_save` writes
  the 4:3 counterpart of the live preset. The load-then-save path is reasoned, not exercised.
- Dead ends: the 0x692380 table and index 0x194338 (never matter in a race); the 12 `lui 0x3FAA` literals (3 run, all
  2D); the 12 readers of 0x6184F0 (2D HUD only); patching 4/3 floats in RAM; 0x44F3C8 (returns 1.3012, never called).

## EE matrix library and projection

- 0x4A5348 swaps stacks, 0x4A7550 GetMatrix(a0), 0x4A74B4 SetMatrix(a0), 0x4A7454 identity, 0x4A7844
  ScaleMatrix(f12, f13, f14), 0x4A7698 MulMatrix(a0). VU0 registers vf28..vf31 hold the current matrix.
- VU1 receives world-to-clip matrices in UNPACK blocks (0xC1, 8 qwords).
- The perspective builder is 0x3FB4C0 (a0 = lens struct: diag(sx, sy) at +0, near +68, far +72, zoom +76). The lens
  struct lives at camera object + 2496 and is copied by 0x371F38 from a matrix built at 0x388A80, which uses
  0x439288 / 0x4392E0 (the screen preset).

## Controller defaults (#167)

GT4's own DUALSHOCK 2 setup (its Default button): steering left stick, Gas Cross, Brake Square, Reverse Triangle,
E-brake Circle, MT upshift R2, MT downshift L2, rear view L1, change view Select, special R1. Our default mapping puts
RT on Cross and LT on Square (analog pedals through pressure, #133); R2/L2 have no controller input by default. Ports
that "work" with triggers on R2/L2 rely on the player remapping gas and brake in GT4's menu, per save.

## Game date and hidden codes (#168)

- The game date is a Julian day number (u32) at 0x00A18838; 2453461 is 1 April 2005, the first day. It is a heap
  address, matched on two saves, not proven stable; 0x00A0D180 / 0x00A0D188 (days passed) and 0x006DDED0 moved with it.
  A stable hook would find the date's writer with `PS2_WATCH`.
- The hidden button codes work only after 365 game days (checked by moving the date +400 in a state). The gold code
  golds one test (the trophy appears after re-entering the grid); "pass any license" passes all 16 tests without
  trophies; the 10M credits code works on the GT Mode map.
- License results cannot be written directly: one gold changed ~150 RAM regions (ADHOC script objects), with no flat
  trophy record.

## License tests, replays and prizes (#226, #227, #248, #249)

- The `replay/license/usl*` files (592 in `GT4.VOL`, raw deflate behind `0xFFF7EEC5`) are decrypted by the cipher at
  0x579E00 (`FT` floats at 0x655888, `SB` bytes at 0x655C90, ciphertext at +0x40). The game's check is
  `(crc32(body) & 0xFFFFFF) | body[0] << 24 == header word +12`, not plain crc32. They are the oracle for the EE FPU
  model (`runtime/include/ps2/fpu.hpp`, #226): all 592 pass. Do not revisit FPU rounding for replay or license
  problems unless that check regresses.
- FPU model facts: the Booth tree is exact when the multiplier (second operand) has zero low 16 bits, which cut tree
  calls 91%; SRT div ~140 ns, SRT sqrt ~105 ns, tree ~15 ns; the A-1 demo does ~350 SRT divides per frame. Frames
  differ from the old model from about frame 1000, so whole-run timings across models compare different GS work. Open:
  real-PS2 card replays untested; saves from older builds may differ in ~1/200 garage slots (the bit shuffle uses
  mul.s).
- License test units are 590-674 (B-1 to Coffee Break 5), rankings 0-84, in `specdb/GT4_US2560/RACE.*` inside
  `GT4.VOL`.
- License cars are given from the saved medals when GT Mode is entered, gated by the "presents given" bits 111-130 of
  the payload at 0x387F0: bit `111 + 5 * kind + license` (license B, A, IB, IA, S; kind 0 certificate, 1 license car,
  2 all-silver car, 3 all-gold car). With the bits clear, entering GT Mode replays the present page, one diary day per
  present. Bits 868-875 are time presents. Setting a bit for a prize not yet earned blocks it forever, so the editor's
  Receive Missing clears only earned, given cars missing from the garage and never sets a bit. A garage car's id is the
  low word of its code (`GENERIC_CAR.idi`); place bit 0 means in use, and a sold car leaves the list or keeps bit 0
  clear.
- Prizes, in the order shown: license B Lupo 1.4 '02, A Sunfire GXP Concept, IB NIKE One 2022, IA NISMO 270R,
  S Mercury Cougar XR-7 '67; all silver B Mazda KUSABI, A Acura DN-X, IB Mazda RX-8 Concept (Type-II), IA Nissan GT-R
  Concept (TokyoShow), S Solstice Coupe Concept; all gold B Honda S500 '63, A GT Skyline GT-R '01, IB Jensen
  Interceptor MkIII, IA DOME ZERO '78, S Ford Model T Tourer. Coffee breaks give nothing.

## Car sounds (#164)

The two wind volumes are described with the Wind hook in `docs/native-hooks.md`: `+128` of the block handed to the car
sound mixer is 0 in the chase view and for AI cars; `+88` reaches about 4.4 at 300 km/h, is doubled in-car and drops
to 0 at once in a slipstream. the addresses in GT4Recomp's pull request 260 are other volumes (a "car sounds off" flag and the volume
of all car sounds).

## The GT Mode map picture (#266)

- 16 `Tex1` sets in `projects/gtmode/US/TopRoot.gpb`, each a PSMT8 360x270 linear buffer (DBP 0, DBW 6) with a 16x16
  PSMCT32 CLUT at DBP 0x186; the TEX0 says 512x512 only for wrapping. CLUT entry i is read from buffer position
  `(i & ~0x18) | ((i & 8) << 1) | ((i & 16) >> 1)`.
- The file order is not the layout: row-major, the grid is `0 8 9 10 / 11 12 13 14 / 15 1 2 3 / 4 5 6 7`. The game
  draws 3x2 tiles at a time (GS-pixel quads 360x126, field doubled) and scrolls.
- The picture has a faint coordinate grid (verticals at x 41, 312, 583, 854, 1124, 1395; horizontals at y 42, 237,
  432, 628, 823, 1018; frame lines x 30, x 1409, y 28, y 1031). A sharpened enlargement makes those lines flicker
  while the map scrolls; if softening them in the picture is not enough, the next step is minification filtering in
  the replacement sampler (no mips there).

## Fonts (epic #243)

- The US build draws 11 fonts: `menu.tr_30` and 10 of `system.fnt`; `race.fnt` is unused, `kr_` / `tw_` are other
  builds. Fonts are uploaded as PSMCT32 and sampled as PSMT4, again every frame. The `hn_14` atlas also holds button
  pictures, kept as the original.
- The outlined CLUT variant's grey table is far lighter than coverage on partial texels (0.32 -> 0xA8), so black lines
  inside glyphs look thinner than their coverage: fit black features to 1 - grey_at(fill).
- GT4's code table deviates from cp1252 / Latin-1 (0xA6 is §, 0x88 is ‡, 0x8A is ‰). Spacing stays GT4's (FT01
  metrics).
- Decided: all text is drawn from outline fonts (method B); what has no outline font is listed in issues rather than
  redrawn from bitmaps. `tr_30` still leaves glyphs 0xB1 and 0x14A to method A. Sharp letters are thinner than the
  original because `common_scale` shrinks each font to 0.75-0.93 (#267, parked: to be fixed in the Outfit set if only
  that set is kept).
