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

- The game date is a Julian day number (u32) at `[0x622F4C] + 0xBC28` (0x00A18838 in every run so far); 2453461 is
  1 April 2005, the first day. Its writer is the diary's append, 0x0042F0E0 (see "The career in memory").
- The hidden button codes work only after 365 game days (checked by moving the date +400 in a state). The gold code
  golds one test (the trophy appears after re-entering the grid); "pass any license" passes all 16 tests without
  trophies; the 10M credits code works on the GT Mode map.
- License results are flat records after all: one u32 per test in the career's race units (590-674, see "The career in
  memory"). The ~150 RAM regions one gold changes are mostly ADHOC script objects. Writing a unit marks the test passed
  (done in a diagnostic, to open the map's locked places).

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

## Missions, Special Condition events and their cars (#380)

Found in headless runs on copies of a new game's card, all 38 cars seen on the present page. None of it asks for a license.

- **Driving missions:** units 675-708. A set's car comes when every mission of it is in first place and its bit among the presents given is clear;
  "this prize is available to win just once". The last result of a mission stays as it is (0xF003).

| Bit | Missions | Car |
|---|---|---|
| 164 | 1-10 | DMC DeLorean S2 '04 |
| 165 | 11-20 | Jay Leno Tank Car '03 |
| 166 | 21-24 | Pagani Zonda LM Race Car '01 |
| 167 | 25-29 | Toyota 7 Race Car '70 |
| 168 | 30-34 | Nissan R89C Race Car '89 |

- **Special Condition events:** `rh_<name>_<e, n or h>_0001`, and `_0002` except in Tsukuba Wet; units 521-583. The car comes when every race is won and
  the page has yet to look at the last result (bits 8-11) of one of them; it then moves that result to bits 12-15 (0xF002 to 0x0F02). Bit
  `131 + 3 * event + level` is set too, but it does not stop the car: with the bit set and a new last result the car came again. With
  every race already looked at, it does not come, even with the bit clear.

| Event (in order) | Easy | Normal | Hard |
|---|---|---|---|
| Umbria, `assisi` | `cien_dmv_02` | `delta_hf_integrale_wrc_92` | `delta_s4_wrc_85` |
| Capri, `capri` | `rsc_tmv_lm_01` | `impreza_wrc_prot_01` | `rs200_rally_85` |
| Grand Canyon, `grandcanyon` | `rs200_84` | `cz3_tar_wrc_01` | `starion_4wd_gpb_84` |
| Whistler, `icerace` | `rsc_tmv_01` | `lancer_evo4_wrc_97` | `bluebird_1600sss_rally_69` |
| Chamonix, `nursnow` | `infiniti_fx45_dmv_02` | `impreza_wrc_01` | `stratos_wrc_77` |
| George V, `paris_rally` | `a310_1600ve_73` | `_5_maxi_turbo_rally_85` | `_205_t16_wrc_ev2_86` |
| Swiss Alps, `smtsouth` | `cz3_tar_tmv_01` | `celica_wrc_95` | `_240rs_gpb_rally_85` |
| Tahiti, `tahiti_maze` | `_5_turbo_80` | `escort_wrc_98` | `pajero_parisdakar_rally_85` |
| Tsukuba Wet, `tsukuba_wet` | `rx8_concept_01` | `mazda6_tmv_n1_01` | `ford_gt_concept_dmv_02` |
| Yosemite I, `yosemite_dirt` | `land_range_stormer_04` | `impreza_wrc_99` | `escudo_pikespeak_98` |
| Yosemite II, `yosemite_dirt_short` | `hcd6_concept_01` | `celica_st185_wrc_95` | `pajero_evo_sp_03` |

- **The other 110 events** (#410), the seven halls and the makers: each gives a car too, all 110 seen on the present page in one run, in the
  order of their units; names and cars are in `launcher/src/memcard/gt4/halls.rs`. Presents 0-110 are theirs (24 stayed clear). Single
  races work as above. **A championship's car depends only on its own unit**: the page gives it for a win there as the latest result and
  leaves 0xFF02; the units of its races stay 0xF002.
- **A part of the game completed** gives a car too, once, by a bit among the presents given (seen on the page at 148, 295 and 589 wins, and
  nothing at 147, 294 or 588; there is none at 75 %):

| Bit | Complete | Car |
|---|---|---|
| 169 | 25 % (it also opens the Endurance Events) | Audi Nuvolari quattro '03, `nuvolari_quattro_03` |
| 170 | 50 % | Jaguar XJR-9 Race Car '88, `xjr9_race_88` |
| 171 | 100 % | Formula Gran Turismo '04 in black, `formula_gran_turismo_04` with paint 10; the Nürburgring 24h gives the same car in another paint |

- **The editor's Receive Missing** has a car that was sold come again: for a set and for a part of the game it clears the bit; for an event it puts one race, or a
  championship's own unit, back to 0xF002, a win the page has not looked at.
- A present takes about 500 frames with Cross every 110, and one game day.

## The career in memory and the diary (#374)

The career is one `GranTurismo4::Status` object (vtable 0x687E50). **Always read its address from 0x00622F4C**: a boot
builds it twice (0x0096E360, then 0x00A0CC10, where it stays). Every block of the save's payload has its place in it;
all of the ones below were compared byte by byte with the save on the card, after a load and after a save the game made.

| Block | Payload | Object + |
|---|---|---|
| Player block | 0x10 | 0x350 |
| Diary: count, then 2,922 days of 16 bytes | 0x230, 0x234 | 0x570, 0x580 (object at 0x568) |
| Today (Julian day) | 0xB8D4 | 0xBC28; 0xBC2C is "needs a save" |
| Garage list, 1,000 x 0x20 | 0xB8E0 | 0xBC38 (object at 0xBC30) |
| Place, key and serial of the car being driven | 0x135E0 | 0x13DF8 |
| Record of the car being driven, 0x4B8 bytes | 0x135FC | 0x13940 |
| Race units, 768 x u32 | 0x13AC0 | 0x13E2C |
| Rankings: courses, machine tests, licenses | 0x146C0, 0x262C0, 0x26BA0 | 0x14A40, 0x26650, 0x26F34 |
| Arcade's available lists | 0x361C0 | 0x36558 (object at 0x36550) |
| Favorites | 0x385D0 | 0x38968 |
| Presents given | 0x387F0 | 0x38B84 |
| Used cars sold | 0x38900 | 0x38C8C |
| Options (screen object) | 0x38930 | 0x38CB0 |

- **Player block**, object offsets: A-spec points 0x388 (u64), prize money 0x390 (u64), prize cars 0x398, finishes by
  place 0x39C (7 x u32), **A-spec distance 0x3B8 and B-spec 0x3C0 (u64, meters)**.
- **B-spec driver**, object + 0x3E4 (payload 0xA4): three tables of 8 x 8 u16, the experience with the machine and with the
  course (1,024 is full) and of battles (256 is full). The level is not kept: 0x00468B58 works it out, the total up to
  10,000 (Home's "B-spec Skill Level") and machine, course and battle up to 100 (0x00467C58, 0x00467D90, 0x00467F60). A row
  weighs 8 to 15 (0x00623E40), only cells up to 4 from the diagonal count, and cells 120 and 184, outside it, are totals of
  their own (59,160 is full). `Driver::of` in the launcher does the same sum: three made-up drivers gave the Status page's numbers.
- **Car being driven**, object offsets: parts (96 bits, record + 0x494; the ones it was built with are set too, so a
  stock car is not zero) 0x13DCC, then the condition at 0x13DD8: odometer (u32,
  meters), engine, oil, dirt and body (f32; oil is meters since the change).
- **Units**: events and championships first (a championship's own unit, then its races: Japan Championship 256 and
  257-261), licenses 590-674, missions from 675. Bits 0-3 are the kind (0 never run, 1 license, 2 event, 3 mission),
  4-7 the best result, 8-11 the latest one, 12-15 the one that counts for the event's car (#423). A result is the place from 0, or a license's
  medal (11 bronze); 15 is none. 0xFFF0 is a unit never run, 0xF002 a race won.
- **Machine rankings**: tables 0x238 apart (400 m, 1,000 m, top speed, Las Vegas 400 m); 10 entries of 48 bytes from
  + 8: the value (u32 milliseconds, or **f32 meters per second** for top speed: 57.50 is the screen's 128.63 mph), the
  real date (u16 year, u8 month, u8 day), the car's code (u64), 32 bytes not read. Only the ten best stay. The entry is
  written at the end of the run, after 0x0010FBB8; the diary's day (kind 8) comes on leaving.
- **Power**: a garage entry keeps PS x 100 in bits 9-26 of the word at + 8, with the car's wear and parts, but 0x434FD0
  refreshes it only when the player gets in or out of a car, so for the car being driven it can be old. One Civic was
  162.2 there, 160 HP on its garage page (the same power in HP) and 182 HP on a race's page (not worn). Some cars hide
  their power (0x448820, 0x4489A0).
- **A garage place** is 32 bytes (payload 0xB8E0, 1,000 of them): the car's code (u64, all ones when never used), then u32s: + 8 bit 0 in use,
  bit 1 driven, bits 2-8 the paint, bits 9-26 the power; + 0xC the weight in kg; + 0x10 the day it was got; + 0x14 the odometer in meters;
  + 0x18 its turn in the order of last use, 0 the car being driven (0x00435690), 0x3FF for one never got into (the game builds its record from the
  factory's then); + 0x1C zero.
- **The four black race cars** are paint 1 of the ordinary ones: `_787b_91`, `r92cp_92`, `r390_race_98`, `gt_one_race_exxon_99`. The used car lots
  sell them on days 694-700 of every 700: the 787B and the R92CP in the lot of the early 90s, the R390 and the GT-ONE in the one of the late 90s
  (2,924,999 Cr. each on day 695).
  The editor writes them into free places as above, and the game shows them and gets in one.
- **Where the cars come from** (#414): the three used car lots change every 7 days (days 7k + 1 to 7k + 7) and repeat after 100 weeks. Over them they
  sell 274 of the 722 cars. A dealer's car with price 0 in `GENERIC_CAR` (u32 at + 0x08) shows "Not for sale": 412 of the 447 in the dealers' list have
  a price. Dealers, prizes and lots together have all 722; one week's lots are enough for more than 500.
- **How a car was got** is not in its record, only in the diary's day. The career's first car is the oldest day of kind
  1; its place in the garage does not say so once it is sold.
- **Loading**: 0x0043ABA0 (a0 the object, a1 the payload) reads a save; at its last block, **0x0043AC14**, all of it is
  in place (s0 = the object). It must be `[0x622F4C]`: a trade loads the other card's game into a temporary one
  (0x00175920). A save state does not go through it. The write is 0x0043AAF0.
- **Key**: the u32 at 0x13DFC (payload 0x135E4) is drawn when a game starts and stays the same through days and saves, so
  it tells one career from another (#376).

### The cars on the disc (#427)

`launcher/src/memcard/gt4/world.rs` reads all of this from the ISO; its header has the layouts.

- `GENERIC_CAR`: price u32 + 0x08 (0 is "Not for sale"), year + 0x0C, country u8 + 0x0E, maker u8 + 0x0F (none for Alpine and the Sileighty), kind
  u8 + 0x11 (0 road, 1 race, 2 tuned, 3 concept, 100 more when the power is hidden; what an event's kind compares, 0x00448928), bit 4 of + 0x12 an open
  car. The length an event compares (0x00445D90) is the first u16 of the `CHASSIS` row, in mm. Names:
  `CAR_NAME_american`, a place in the strings of `american_StrDB.sdb`.
- Countries of a car: 2 Japan, 3 United States, 4 United Kingdom, 5 Germany, 6 France, 7 Italy, 8 Australia, 9 South Korea, 10 Belgium, 11 the
  Netherlands, 12 Sweden, 13 Spain. An event's rule counts them otherwise: 1 Japan, 2 United States, 3 United Kingdom, 4 Italy, 5 France, 6 Germany,
  7 all of Europe.
- The dealers' cars are the modules `NewCarData`, `LegendCarData` and `CompleteCarData` of `projects/gtmode/US_carlist.adc` (447 cars, 412 with a
  price). The lots are `usedcar/US_usedNNNN.adc`, a file a week, 100 weeks: week (day - 1) / 7, counting from 0, with day 1 the first.

### The diary

**0x0042F0E0** (a0 = object + 0x568, a1 = the day) appends a day, adds one to today and asks for a save. Every event of
GT Mode reaches it, through one small function per kind. A day is `u8 kind, u8 a, u8 b, u8 c, u32 value, u64 code`.

| Kind | a, b, c, value | Seen in the game |
|---|---|---|
| 0 | empty day (0x42F198) | no |
| 1 car got (0x42F1B8) | paint; how: 1 new, 2 used, 3 trade, 4 present; code: the car | 2 bought, 4 prize car |
| 2 car sold (0x42F218) | 0; b and c: the price, u16, stops at 65,535; code: the car | yes |
| 3 race (0x42F270) | place from 0 (15 unfinished); 14; best lap, ms (359999999 none); the race | A-spec, B-spec, series |
| 4 license (0x42F2E0) | result (11 bronze); 14; time in ms; the test's race | bronze on B-1 |
| 5 mission (0x42F350) | place from 0 (15 unfinished); 15; time; the mission's race | mission 1 |
| 6 wheels, 7 wing (0x42F3C0, 0x42F408) | | no |
| 8 course run (0x42F448) | 15; 14; what: 1 practice, 5 Photo Travel, 6 machine test | those three |

For a race, b is 14 except on the last day of a championship, where it is 0 (won; the only end seen). For races,
licenses and missions c was 0 or 1 and its meaning was not found. A license's day comes when the player
leaves the test's page, not at the run; its unit is written at the run. **Arcade never reaches the diary.**

### The disc's tables in memory

The database is in memory all the time, races included. Its object is at 0x006235A8; for table t, + 0x88 + 4t points to
the object of its labels (`GTID`) and + 0x134 + 4t to the one of its rows (`GTDB`). `GENERIC_CAR` is table 0x00 (year:
u16 at + 0x0C of a row), `RACE` is 0x23. **A race's unit in the career is its row in `RACE`.** `gt4/achievements/disc_tables.cpp`
reads them.

### A car's weight, balance and gears, and which race is on (#419)

- `GENERIC_CAR` + 0 is the car's row in `DEFAULT_PARTS` (table 0x24), a list of pairs (row, table): `CHASSIS` is 0x06, `GEAR` 0x0B,
  `ENGINE` 0x0C. No two cars share a `CHASSIS` row.
- `ENGINE`: the factory torque curve: u8 + 0x54 the points, u8 from + 0x55 their rpm / 100, u16 from + 0x1E their torque in kgfm x 100.
  Its peak power is the garage's for a car with no parts.
- `CHASSIS`, 37 bytes: u16 length + 0, height + 2, wheelbase + 4, weight in kg + 6, the weight again + 12 (0 when the game hides the
  car's dimensions); bytes front share of the weight in % + 28, yaw + 29. In a race the car's mass is that weight + 70 kg.
- `GEAR`, 45 bytes, u16 ratios x 1000: forward gears from + 0, reverse + 22, final drive + 24, a second final drive + 30 (byte + 40 says which
  gears use it); number of gears, byte + 36. A 5th "shorter" than 4th is right on the cars with two final drives (Audi TT 3.2, S3, Golf R32,
  Focus ST170).
- Making or buying a car copies its gears into its record (0x00444AD0; reverse at + 272, then the ratios, final drive + 296), so they are in the save.
- Rows are read by 0x004492D8 (a0 the table's rows, a1 the row, a2 the caller's buffer), which also keeps a cache; 0x00449600 unpacks one.
- [0x00621CB4] is the race's parameters: + 0x68 its row in `RACE`, + 0x70 the course (0 in menus). License tests and missions are the rows from
  3458 on (missions from 3713). [0x006187A8], the race's project object, is 0 in the attract race and in replays from a memory card only.

### A race's laps and prizes (#420)

- `RACE` (table 0x23): the laps, byte + 0x43 (0 in a race against the clock); the prizes by place, six u16 from + 0x20, and the championship's, u16 + 0x2C,
  in hundreds of credits. The menus read a prize as a signed 16-bit number (`getPrize`, 0x001A26D0).
- A championship's first row is its own unit, with the numbers of its first race: 1,000 Miles! is 3016 and its **four** races 3017 to 3020 (25, 95, 99
  and 35 laps). The events are rows 2804 to 3300, the endurance races 2958 to 2973, the Formula GT championship 2924 to 2939, the Special
  Condition Events 3383 to 3448.
- Every read of a race goes through 0x004470E8 (a0 = the object, the unpacked row first, its code at + 152; the same code is not read again): the event's
  pages (a script's race object, 0x001A0F08), a race's information (0x003BB440) and the race being set up (0x003BFD58).
- The race's information keeps the laps it runs at + 176. In Arcade they come from the options (the career's object + 0xC8, -1 for the row's); a replay
  file has 96 bytes from there on, at + 80 (0x003DD838), so a replay has its own number of laps.
- A menu slider's range is set in 0x002DFA10 (a0 = the widget, whose place is four floats at + 52; ra 0x002DFB9C from the layout); the layouts are the `.mproject` text files of `GT4.VOL`.

### Credits, paint and condition (#424)

- **Credits**: the u64 at career + 0x13E18, XORed with 0x7A726F706C6C525E (set 0x004359B0, get 0x004359E0, a0 = the career + 0xBC30). In the save they
  are in the garage file's header.
- **Paint** of the car being driven: s8 + 24 in each of its three sheets (0x13958, 0x13AD0, 0x13C48) and in its place of the garage list. The colors are
  rows of `VARIATION` (table 0x2A) that share the id at sheet + 16: the color's number from 1 at + 4, the name at + 12, a place in the string list
  `[[0x0062378C]]`: a count at + 4, the offsets from + 16, then the strings, each after a u16 with its length. `GENERIC_CAR` + 18, bit 1: the last color is not shown in the shops (15 cars,
  the four black race cars among them).
- **Condition** (0x13DD8): engine and oil are meters since new, below 0 at first, and a byte at + 20 freezes it all. The power's factor is 0x00350868, with
  its limits at 0x00620320: a new engine is at -300 km and 3% short until 0, loses from 1,000 km and is 5% down at 11,000; an oil change leaves -300 km,
  5% more power until -100 km and none at 0; old oil takes from 5,000 km, 5% at 6,000 (0x003437B0 is the game's own test for it). The body's rate is 0x00343A80, the Rigidity
  Refresher 0x00343A58. Its price, 50,000, is a constant of the menus' script (`getPartsCondition` in gtmode.adc). A full restoration of a worn Sileighty
  took its power from 438 to 484 HP.
- **Getting in another car** (#426) goes through the memory card: the script calls `garage.pushRidingCar` (0x0016EAA0), a job with the card manager, then
  `setRidingCar` (0x0016DA58, to 0x00435780) and `doAutoSave`; `cancelRidingCar` is for when the save does not go through. The save's `garage` file has
  1,280 bytes for each of the 1,000 places; the career object has only the list and the record of the car being driven.
- `ALLOW_ENTRY` (`[0x00623808]`) is in memory in the menus and 0 in a race: the test for "no race has a copy of the car".

### An event's rules (#423)

- The menus' script does the comparison (`getViolatedRegulatoin` in `projects/gtmode/gtmode.adc`), when the event is opened and not again at Entry; the game's
  code only gives it the row's fields. In the row of `RACE`: allowed cars u64 + 0x08 (a row of `ALLOW_ENTRY`, table 0x4B of the loaded ones, only in the
  menus; all ones for none), oldest and newest year u16 + 0x38 and + 0x3A, license + 0x45, drivetrain + 0x46, aspiration + 0x48, kind of car + 0x49, tires
  + 0x4A, least power / 10 + 0x92, least price + 0x93, most weight / 10 + 0x94, most length + 0x95, country + 0x96. 0 is no rule.
- Limits take the exact value: a car of 500 PS enters the Supercar Festival, the only events with a power limit on this disc, and it is a least one.
- The one-make lists are complete against the disc's 722 cars. Of the German road cars only `beetle_cup_00` is in neither Schwarzwald League.
- A race's unit in the career (0x13E2C + 4 per unit; its row - 2788): bits 4-7 the best result, a place from 0; 8-11 the last one, until the present page
  has seen it; 12-15 the one that counts for the event's car, 15 after "Clear". That page gives the car only when 12-15 gets better.
- The Extreme and Endurance halls open by the script too: `pr_gtworld_1000` won, and 25% of the game.
- The car being driven is also in its three settings, 0x13940, 0x13AB8 and 0x13C30 of the career: the menus take the car from there, not from its place.

### The menus' scripts (#426, #436)

- A script (`projects/*/*.adc`, "ADCH005") is a tree of blocks of instructions for a virtual machine; the pages' widgets are in the text file beside it
  (`.mproject`). GT Mode's pages, Home, the garage and the events are one script of 12,152 instructions, read again when GT Mode opens and after a race.
- The file: "ADCH005" and a 0, its source's name, then a block. A **block** is a count of parameters with their names, its number of places, the most values on
  its stack, the count of instructions and the instructions. An instruction is a line number (u32), the operation (u8) and its operands; a text is a u16 length and
  its bytes. A name has a numbered place in its block: the parameters first, then one that is the machine's, then the others.
- The operations we use are in `Operation` of `gt4/menu_script.hpp`. 27 with 1 returns the value before, with 0 it ends a module, a class or, as the last
  instruction, the file: nothing after that one runs. A jump that tests nil, and a name that does not exist, crash the game.
- In the game's code: 0x002EA7D0 opens and reads a file, 0x002F4A10 reads a block, 0x002FB218 makes an instruction from its operation, 0x00326388 writes an
  exception's text (a1 the message, a2 the source, a3 the line): a diagnostic hook there shows a script's errors. The file object has a buffer of 2,048 bytes at
  + 236, how much is in it at + 240 and how much was used at + 244; a read past the end of the file never comes back.
- A function is a variable of its module: a second script can keep it under another name and define it again, and the pages use the new one.
- One instruction must fit the file's 2,048-byte buffer, and a function is one instruction with its whole body: split a longer one. Ours print
  `[script] a function of ours takes N bytes...` and are left out when one does not fit.
- A save state made without our instructions never gets them, because the script is only read when GT Mode opens: test from the boot.
- A widget's `doCopy()` is a copy with no parent. `appendChild(context, copy)` comes first and x, y, w and h after it, because a place is relative to the
  parent; changing the width of a widget with children stretches them. A `TextFace` takes its color in the attribute `color`, a `ColorFace` only from
  `setColor(MColorObject(r, g, b, a))`: assigning `color` to it crashes the page.
- `context.loadGpb(folder, name)` opens a pack of pictures and `unloadGpb(name)` closes it. The smallest with a check is `projects/option/US/LANRoot.gpb` (704
  bytes): `image/option/check.png`, 24x24, black.
- A widget's `color` multiplies its picture's, so a black picture stays black. 0x0048F628 finds a picture in a pack (a1 = its name) and unpacks it; at 0x0048F6C8
  s0 is the unpacked `Tex1`, whose table of buffers is at the offset in + 0x1C, 12 bytes each, the second one its palette.
- The used car lots are `UsedCarRoot` (one item for each car, in `ScrollBox.SelectBox`); a car chosen there and the dealers' new, classic and tuned cars are
  `BuyCarRoot`, whose `set_car(context)` shows `current_car`, and `current_type` is "used" for a lot's car.
- The script's garage object cannot say whether a car is in it: `pickup` copies the whole garage into a list. `MCarData::NotForSell(label)` (0x00130300) finds a
  car by its label: at 0x00448A14 v1 is the car's code, the same in the garage's list in every color, and at 0x001303B4 v0 is the answer.
- `main::game` has a stack for the way back (`menuPush`, `menuRef`, `menuPop`). A list of events has four values in it: its title, its background, the widget to
  focus and the page to go back to. `start_page(context, page)` changes the page; `last_select_index` of `EventHallRoot` is the event last chosen.
- A championship left halfway is the byte at career + 0x38C20 (`isSuspended`): Home's garage and every list of events ask for it before they open.

### A car's driving aids and the race's copy of its settings (#421)

- The car's record (career + 0x13938) has three settings sheets, A to C, of 376 bytes from + 8; the one in use is the word at + 1168. In a sheet, the
  driving aids are bytes: TCS + 342, ASM oversteer + 343 and + 344, ASM understeer + 345 and + 346. 0 is off. The Driving Aids page shows ASM as the
  byte - 1 (0 to 20, factory 10) and TCS as 11 - the byte (0 to 10), so a smaller TCS byte is a stronger aid.
- Their parts are the pairs (row, table) at + 224 (`ASCC`, table 4) and + 232 (`TCSC`, table 5). All 722 cars have ASCC row 44 and TCSC row 14 (factory
  byte 4) or 16 (6). The factory bytes are in the parts' rows: `ASCC` + 7, + 13, + 18 and + 24, `TCSC` + 9.
- A race start copies the sheet in use into the race's entry of the car, at + 32; Retry copies it again when the race is started from the page.
  0x0034D490 sets up each car (at 0x0034D804: s1 = the entry, s2 = the race, s3 = the car's place, 0 for the player), 0x004413C8 unpacks the sheet for the
  physics, with ASM in 0x00442F10 and TCS in 0x00443040. A replay, from memory or from a file, uses the entry's sheet.
- The race's byte + 0xCBDC is its mode: 0 driven (A-spec or B-spec), 2 a replay, 4 the scene behind the race's page.
- The entry also has a switch per aid, + 13392 for ASM and + 13396 for TCS, cleared in 0x00363B10 when 0. Arcade's Driving Options page sets them; GT Mode
  sets both to 1. Arcade's races are rows of `RACE` before 2804 (2564 for a single race), Power & Speed's 0-400 m is 3305.

### Completion

Home's "Complete" is `won * 1000 / 589`, cut to one decimal (script `projects/gtmode/gtmode.adc`). It counts first places
in: every race of the 143 events, each championship's own unit, the 34 missions. Licenses are out. A script keeps the
number: after a change to the units in memory, Home shows the old one until an event is entered and left.

### A car's power and factory parts, by the game's own functions

- 0x00434FD0 (a0 a garage place, a1 a record) writes the power of the record's car, with wear and parts, into the place. The weight goes with it
  (place + 0x0C), when the player gets in or out of a car.
- 0x0043DC20 (a0 a record) empties a record; 0x00440EC8 (a0 the record, a1 the car's code) makes it that car as it leaves
  the factory, parts' bits included. Comparing those bits with the car's says whether a part was added.

### The order at the end of a race

1. The finishes, the prize money and the race's unit (0x00430A58: a0 the unit's address, a1 its kind, a2 the result) are
   written. The unit is written only when the result beats the ones of the same visit.
2. The diary's day.
3. 0x0010FA58 copies the car's condition into the career; at its exit, **0x0010FBB8**, `[s2]` and `[s3]` are the meters
   driven in A-spec and in B-spec.
4. When the player leaves the event, the distance goes to the totals, then 0x001103E0 runs.
5. The prize car, back on the map: garage first, then its day of kind 1.

In the last race of a championship the championship's own unit is written before the diary and that race's unit after.
At 0x0010FBB8 every unit is in place.

- **Who drove**: the meters of step 3 (a B-spec race gave 0 and 3,155, an A-spec one 364 and 0). The race information
  object also says it at + 0xCC8: 0 A-spec, 1 B-spec, 2 and 3 the same in a run where the player can switch.
- **GT Mode or Arcade**: an Arcade race gets to none of steps 1 to 3. It does run 0x001103E0 on leaving, with an
  uninitialized B-spec value on its stack, and adds nothing to the totals: read the totals there, not the arguments.
- **Distance**: events, championships, machine tests and practice add to it (also free runs and photo drives, read in
  the code only). Licenses, missions and Arcade do not. **Only the last run of a visit counts**: after a race of
  3,155 m, a Retry of 364 m added 364.

### Where to evaluate achievements

Live detection works, off the frame's hot path: note the day at 0x0042F0E0; evaluate a race at 0x0010FBB8, the other
kinds at the diary itself, the distance at 0x001103E0, a loaded save at 0x0043AC14. The memory card write is not needed.
The career has no ranking for 0 to 100 km/h: the machine tests are the four above. It is timed in the test itself, below.

### The grid, the A-spec points and the Power & Speed test (#379)

**The race's object** is a0 at 0x0010FA58 and s1 at 0x0010FBB8:

| At | Holds |
|---|---|
| +0x00 | in a machine test, which: 1 400 m (Las Vegas too), 2 1,000 m, 3 top speed |
| +0x60 | the cars: their count at + 0, at + 8 a pointer to their pointers, the player's first, at + 0x14 the same by position |
| +0x84 | the information object of the kind of race; its + 0xCC8 is who drives, and in a machine test 0 the player, 2 a replay, 4 the page before and after |
| +0x96C | u8, the A-spec points of the win, 0 to 200 |

- **A car there**: + 0x3444 is its **place on the grid, from 0**, written while the race is set up and still there at the finish; + 0x18 points
  to the car as it is driven: position from 1 at + 0x5B3, finished at + 0x5B6, highest speed at + 0x6CC, **speed in m/s at + 0x6D0** (what the
  speedometer shows: 27.07 is 61 mph), meters driven at + 0x6D4, of them in B-spec at + 0x7B0.
- **The player starts last in every single race and in a championship's first one**: 0x003C0608 makes the default grid, 0x003C0650 moves the player to its
  end. Only a qualifying lap changes it (0x003EE808 sorts by lap time). So "started last" alone is no feat.
- **A-spec points** are counted when the player's car is first at the end and drove no meter in B-spec (0x003C0FF8, 0x003C1220):
  (the rivals' mean rating + 0.03 - the player's) x 2,000, from 0 to 200. A B-spec win has 0.
- **A step of a machine test** is **0x003F6A20** (a0 the test's conductor, a1 the car): once a frame while it runs, for no other kind of race, and
  in a replay too. `[a0]` is the race's object; + 0xF898 of the conductor is the **clock, 3,000 a second**: 50 a step, 0 until the green light.
- **0 to 100 km/h** (27.78 m/s), full throttle, cars as sold: Escudo Pikes Peak 2.433 s, Minolta 2.70, Formula GT 2.82, R8 race 3.000 on whole
  steps, GT-ONE 3.08, ZZ2 3.52, a Civic Type R about 10.
- **Checked** in headless runs with the hooks of the repo, the cars put in by the game's own 0x00440EC8. The Escudo earned Blink of an Eye on
  the Test Course and in Las Vegas (2.467 s); the ZZ2, a replay and a state loaded in the middle of a run did not. Last to First: a Sunday Cup race
  driven from 6th on the grid to a real finish in 1st by the game's own B-spec driver. As it was, it earned nothing. With its B-spec meters set to 0
  and the car's rating changed to be worth 120 points it earned it, at 90 points not. Not seen: a win worth 100 points driven by a person, and a
  championship's qualifying lap (read in the code).

### How it was checked

A diagnostic outside the repo logged these addresses and dumped the object, in headless runs on copies of a card. Played
to a real finish: a B-spec race, two bronzes on B-1, the 400 m and top speed tests. Simulated, by marking the player's
car as finished in first place right before the game reads the result: an A-spec win, a mission won, the five races of
the Japan Championship. Not seen: a new or traded car, wheels, wing, free run, photo drive, an Arcade race driven to its
finish (one was left from the pause menu; its result code calls none of the diary's functions).

## Car sounds (#164)

The two wind volumes are described with the Wind hook in `docs/native-hooks.md`: `+128` of the block handed to the car
sound mixer is 0 in the chase view and for AI cars; `+88` reaches about 4.4 at 300 km/h, is doubled in-car and drops
to 0 at once in a slipstream. the addresses in GT4Recomp's pull request 260 are other volumes (a "car sounds off" flag and the volume
of all car sounds).

## The options block (#417)

What the Options screen edits is in the career, at **[0x00622F4C] + 0x38CB0**, and is saved with it. The screen's script writes
the fields through accessors at 0x0017FCB0-0x00189DA0 (names such as `unit_velocity`, `race_bgm_volume_raw`,
`race_display_steering`), then OK calls 0x004365B8 (apply) and sets the career's word + 0x3ADC0, "needs a save".

| Offset | Field |
|---|---|
| + 0x10, 0x11, 0x12 (bytes) | units: speed and distance (0 km, 1 miles), power, torque; apply copies them to the words at 0x006244D8 |
| + 0x5C, 0x64 | menu music, menu effects: a word for on, then the volume (raw, 0 to 128) |
| + 0x6C, 0x74 | race music, race effects: the same pair, so the volumes are at + 0x70 and + 0x78 |
| + 0x7C, 0x84, 0x8C | replay music, replay effects (pairs), slideshow music (volume only) |
| + 0x10C8 | transmission: 1 automatic, 0 manual |
| + 0x1140 | race display flags |

- Volumes show as raw / 8, cut: a new game's 115 is 14. OK in the Sound dialog writes all of them as step * 8, changed or not.
- Display flags: 1 replay display, 2 map, 4 steering, 8 meter, 0x10 time, 0x20 lap, 0x40 position, 0x80 car name, 0x100
  suggested gear, 0x200 G meter, 0x400 layout. Screen Display writes 0x3F8 (Normal) or 0x458 (Simple) over 0x7F8.
- The career's word + 0x13DFC is 0 until a save is loaded or a game is started.

What a running race does with them (RaceDisplay is a0 of 0x0039F498, vtable 0x0067E278 in the Arcade and Sunday Cup races seen):

- Flags: 0x0039B3E8 copies them to the display + 92, 0x0039CCF0 from there to + 88, the ones drawn, in modes 0 and 1 (display
  + 32). Replays (2, 3) use + 96. A 1 in the byte + 49 makes 0x0039EC40 rebuild the dials on the next frame.
- Units: read each frame. The pictures "km/h" and "mph" are looked up by name the first time a meter draws, while its first
  picture pointer is 0: display + 360 (dials), + 3476 (bar of the chase camera), + 14860 (Prius), + 15992 (`mtr_*`).
- Steering gauge: 0x003A1EE0 also asks for a steering input (byte + 70) of kind 0 or 3 (byte + 72, from the car's + 1385). A D-pad
  gives 1 and a stick 2, so it is taken to be for steering wheels only (no wheel was tried).
- Race music: 0x0033D568 sets a track's volume when it starts, the mixer's music level ([0x00623A48] + 20) * raw / 128. It is the
  float + 444 of the race's music, at race + 0xCF88 with race = [[display + 4] + 0x84].
- Race effects: read from the block every frame (0x00391ED0).
- Transmission: 0x003C0C40 gives it to each car when the race is set up.

## The race's cameras and dials (#422)

- Select goes through three views: 0 the first one (bumper), 1 the chase camera, 6 the bonnet. The rear view (L1) already works in all three.
- Chase camera: 0x00345658, once per car and frame. The state is at [car + 4] + 0xCAB8 + 48 * the byte car + 1348: heading, rate, acceleration. The
  acceleration is difference * 120 - rate * 15 (floats at 0x0069F4C8 and 0x0069F4D0), so a steady turn is trailed by 15 / 120 s. A second spring (20 and 10)
  at + 12 follows another of the car's angles, taken to be its pitch.
- The race camera's update is 0x0037A458 (vtable 0x0067A63C has its projection): shake of the road at + 464 and + 476, of speed at + 440 and + 452, a crash's
  springs at + 488 to + 559 and its blur's strength at + 624, only for views 0 and 25. The matrix is 0x0037B020 for view 0 and 0x0037B580 for the others.
- The lean of 15 degrees per g (filter at + 400) is drawn only in a view 25. It was not found in a race: Select does not reach it.
- Dials: 0x0039CE60 (display, view) sets display + 36: 0 round (views 0 and 6), 1 digits (the others). 0x0039EC40 rebuilds the display through 0x003A1638
  when the byte + 49 is set. 0x003A18A8 has the last word: a split screen and B-spec (mode 1) have one kind each, and some cars have their own.
- **Times of the HUD** (#432): 0x0039ECD0 (display, car) updates them each frame. A time is a piece drawn by 0x003A43A8: place at + 4 and + 6 (s16), scale
  + 12, color + 24, icon + 32, value in ms + 108. In the display: the race's clock at + 5176 and, the one on screen, + 5624; best lap + 5288, last + 5512.
- **Laps of a car** (#432): laps done at + 0x1A4, the sum of their times in ms at + 0x1B0, each from + 0x1B4, the best at + 0x11DC (359999999 none). Of the
  car as it is driven (+ 0x18): **meters along the course** at + 0x5A8, from 0 at the line whatever the path taken, and the lap at + 0x5B0, 0 before the line.
- What a race draws, by flag of display + 88: 8 the dials, the pedals' bars, the lamps and the G meter; 0x10 the race time, the best lap and the last; 0x20
  the laps; 0x40 the position.
- Two-player battle from the boot (`skipintro 1`, second controller connected): `300:start 600:cross 750:triangle:8 850:cross:8 1200:up:6 1300:cross:6
  1600:down:6 1700:cross:6`, then Cross at 2300, 2800 and every 300 frames; in each player's car list `right` twice first (the Ford Model T is refused).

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
