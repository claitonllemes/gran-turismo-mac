//! GT4's saved game on the card (#227): reads the credits, the game day, the license tests' medals, the prize cars
//! it misses and the missions and events won (#380, #410), of `BASCUS-97328GAMEDATA`, and changes
//! them. Only the changed fields change: the game data's payload keeps every other byte, its two CRCs are made again and
//! it is scrambled as the program does; the garage file changes only in its 64-byte header (the credits).
//!
//! The layout is GT4 Revisited's `docs/formats/save.md` and `docs/SAVE_EDITOR.md` (MIT, see
//! `codec.rs`), for the US program (SCUS-97328; v2.00 has v1.01's program).

pub mod codec;
pub mod disc;
pub mod halls;
pub mod world;

use prep::i18n::t;
use prep::tr;

use codec::Product;
use disc::MISSION_SETS;
pub use disc::{Disc, Event, License, LicenseTest};
pub use world::World;

use super::SaveDir;
use super::edits::Changes;

/// The game's folder on the card and its two files that hold the game.
pub const FOLDER: &str = "BASCUS-97328GAMEDATA";
pub const GARAGE: &str = "garage";

/// The game data's payload and the header of its own (0x43AA68).
const PAYLOAD: usize = 0x3A080;
const MAGIC: u32 = 0xFF60_BAD3;
const NAME: usize = 0x10;
/// The A-spec points (u64), then the prize money (u64), the prize cars, the finishes by place and the distances.
const POINTS: usize = 0x48;
/// The B-Spec driver's experience: three tables of 8 x 8 u16.
const DRIVER: usize = 0xA4;
const DIARY_COUNT: usize = 0x230;
const DIARY: usize = 0x234;
const DIARY_DAYS: usize = 2922;
const TODAY: usize = 0xB8D4;
const GARAGE_KEY: usize = 0x135E4;
const GARAGE_SERIAL: usize = 0x135F8;
const RACE_UNITS: usize = 0x13AC0;
const RACE_UNIT_COUNT: usize = 768;
/// The machine tests' rankings, a table each: 400 m, 1,000 m, top speed and 400 m in Las Vegas. An entry's value is in
/// milliseconds, or an f32 in m/s for the top speed; the car's code is at + 8.
const MACHINE_TESTS: usize = 0x262C8;
const MACHINE_TABLE: usize = 0x238;
/// The top speed's place among the machine tests.
pub const TOP_SPEED: usize = 2;
const MACHINE_ENTRY: usize = 48;
const LICENSE_RECORDS: usize = 0x26BA0;
const LICENSE_RECORD: usize = 0x1F8;
const RANK_ENTRY: usize = 0x2C;
const RANK_ENTRIES: usize = 10;
/// An empty ranking place's time.
const NO_TIME: u32 = 359_999_999;
/// A race record unit never run: no kind, the three results "none", no points.
const FRESH_UNIT: u32 = 0x0000_FFF0;
/// The kinds of a unit that was run, in its low four bits (1 is a license test).
const KIND_EVENT: u32 = 2;
const KIND_MISSION: u32 = 3;
/// The presents given: a bit a race (0 .. 867), then a bit a time present.
const PRESENTS: usize = 0x387F0;
/// The licenses' presents among them: 20 bits from 111, five a kind (B, A, IB, IA, S) in the
/// order Gran Turismo mode's present page gives them: the certificates, then the cars of the
/// license got, of silver in all its tests, of gold in all its tests (#248, found by clearing
/// bits on a copy of a card and watching the page).
const LICENSE_PRESENTS: usize = 111;
/// The mission sets' presents among them: a bit a set (#380). The Special Condition events have the bits between, which
/// do not stop their cars.
const MISSION_PRESENTS: usize = 164;
/// The presents of 25, 50 and 100 % of the game among them, a bit each.
const COMPLETION_PRESENTS: usize = 169;
/// The garage's list: 1,000 places of 0x20, the car's code first (-1 a place never used), then a
/// word whose bit 0 says the place holds a car (a car sold keeps its place, the bit cleared).
const GARAGE_LIST: usize = 0xB8E0;
const GARAGE_PLACES: usize = 1000;
const GARAGE_PLACE: usize = 0x20;
/// A garage place's car has no record of its own yet: the game makes it, as from the factory, when the player gets in.
const NO_RECORD: u32 = 0x3FF;

/// A new game's first day, 2005-04-02, as the program counts days (0x5797A8).
pub const FIRST_DAY: u32 = 2_453_462;
/// The most days the editor moves the game to (GT4 Revisited's limit).
pub const MAX_DAYS: u32 = 9_999;
/// The most credits the editor sets (the game shows nine digits).
pub const MAX_CREDITS: u64 = 999_999_999;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Medal {
    None,
    /// Passed without a medal (the result "red").
    Passed,
    Bronze,
    Silver,
    Gold,
}

impl Medal {
    /// The race record's result (9 gold, 10 silver, 11 bronze).
    fn result(self) -> u32 {
        match self {
            Medal::Gold => 9,
            Medal::Silver => 10,
            Medal::Bronze => 11,
            Medal::Passed => 12,
            Medal::None => 15,
        }
    }

    /// The medal's limit in a test's `[gold, silver, bronze]`.
    fn limit(self, limits: &[u32; 3]) -> u32 {
        match self {
            Medal::Gold => limits[0],
            Medal::Silver => limits[1],
            Medal::Bronze => limits[2],
            Medal::Passed | Medal::None => 0,
        }
    }
}

/// What earns a license's prize car.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Earned {
    /// Every test passed: the license got.
    License = 0,
    Silver = 1,
    Gold = 2,
}

impl Earned {
    /// The least medal every test of the license needs.
    fn medal(self) -> Medal {
        match self {
            Earned::License => Medal::Bronze,
            Earned::Silver => Medal::Silver,
            Earned::Gold => Medal::Gold,
        }
    }
}

/// A license prize car: its name as the US disc shows it and its label in the disc's car table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prize {
    pub car: &'static str,
    pub label: &'static str,
    /// 0 .. 4: B, A, IB, IA, S (the order of `disc::CATEGORIES`).
    pub license: usize,
    pub earned: Earned,
}

impl Prize {
    /// Its bit among the presents given.
    fn bit(self) -> usize {
        LICENSE_PRESENTS + 5 * (self.earned as usize + 1) + self.license
    }
}

const fn prize(car: &'static str, label: &'static str, license: usize, earned: Earned) -> Prize {
    Prize {
        car,
        label,
        license,
        earned,
    }
}

/// The 15 license prize cars, in the order the present page gives them.
pub const PRIZES: [Prize; 15] = [
    prize("Volkswagen Lupo 1.4 '02", "lupo_14_02", 0, Earned::License),
    prize(
        "Pontiac Sunfire GXP Concept '02",
        "sunfire_gxp_02",
        1,
        Earned::License,
    ),
    prize("NIKE One 2022", "nike_one_04", 2, Earned::License),
    prize("NISMO 270R '94", "nismo270r_94", 3, Earned::License),
    prize(
        "Mercury Cougar XR-7 '67",
        "cougar_xr7_67",
        4,
        Earned::License,
    ),
    prize("Mazda KUSABI '03", "kusabi_concept_03", 0, Earned::Silver),
    prize("Acura DN-X '02", "acura_dnx_02", 1, Earned::Silver),
    prize(
        "Mazda RX-8 Concept (Type-II) '01",
        "rx8_tmv_01",
        2,
        Earned::Silver,
    ),
    prize(
        "Nissan GT-R Concept (TokyoShow) '01",
        "gtr_concept_tmv_01",
        3,
        Earned::Silver,
    ),
    prize(
        "Pontiac Solstice Coupe Concept '02",
        "solstice_dmv_02",
        4,
        Earned::Silver,
    ),
    prize("Honda S500 '63", "s500_63", 0, Earned::Gold),
    prize(
        "Nissan GRAN TURISMO SKYLINE GT-R '01",
        "r34_gtr_v_gtcolor_01",
        1,
        Earned::Gold,
    ),
    prize(
        "Jensen Interceptor MkIII '74",
        "interceptor_mk3_74",
        2,
        Earned::Gold,
    ),
    prize("DOME ZERO '78", "dome_zero_78", 3, Earned::Gold),
    prize(
        "Ford Model T Tourer '15",
        "model_t_tourer_15",
        4,
        Earned::Gold,
    ),
];

/// A car the game gives for a part of the game completed.
pub struct CompletionPrize {
    pub label: &'static str,
    /// Its paint, by the garage's number: the Formula Gran Turismo of 100 % is the black one, and the one of the
    /// Nürburgring 24h is another prize.
    pub paint: u32,
    /// Thousandths of the game, as Home counts them.
    pub from: usize,
}

const fn completion(label: &'static str, paint: u32, from: usize) -> CompletionPrize {
    CompletionPrize { label, paint, from }
}

/// The prizes of 25, 50 and 100 % of the game: Audi Nuvolari quattro, Jaguar XJR-9 and the black Formula Gran Turismo.
/// There is none at 75 %.
pub const COMPLETION_PRIZES: [CompletionPrize; 3] = [
    completion("nuvolari_quattro_03", 0, 250),
    completion("xjr9_race_88", 0, 500),
    completion("formula_gran_turismo_04", 10, 1000),
];

/// A black race car of the used car lots: there on days 694 to 700, then every 700 days.
pub struct BlackCar {
    pub label: &'static str,
    /// What the garage shows until the player gets in: PS x 100 and kg, as the game itself wrote them.
    power: u32,
    weight: u32,
}

const fn black(label: &'static str, power: u32, weight: u32) -> BlackCar {
    BlackCar {
        label,
        power,
        weight,
    }
}

/// Mazda 787B, Nissan R92CP, Nissan R390 GT1 and Toyota GT-ONE. Black is a paint of the ordinary car.
pub const BLACK_CARS: [BlackCar; 4] = [
    black("_787b_91", 80298, 830),
    black("r92cp_92", 95294, 900),
    black("r390_race_98", 80047, 1000),
    black("gt_one_race_exxon_99", 77586, 900),
];
/// Their black, by the garage's number.
const BLACK: u32 = 1;

fn license_of(prize: Prize, licenses: &[License]) -> Option<&License> {
    let category = disc::CATEGORIES[prize.license].0;
    licenses.iter().find(|license| license.category == category)
}

/// The prize cars earned and already given that the garage does not hold.
#[derive(Debug, Default, PartialEq)]
pub struct Missing<'a> {
    licenses: Vec<Prize>,
    /// Places in [`MISSION_SETS`].
    sets: Vec<usize>,
    /// Places in [`COMPLETION_PRIZES`].
    completion: Vec<usize>,
    events: Vec<&'a Event>,
}

impl Missing<'_> {
    pub fn len(&self) -> usize {
        self.licenses.len() + self.sets.len() + self.completion.len() + self.events.len()
    }
}

/// A GT4 save read from its folder's files.
#[derive(Clone)]
pub struct Gt4Save {
    payload: Vec<u8>,
    read_payload: Vec<u8>,
    /// The game data file's first word and how its products were made, kept for the write.
    random: u32,
    data_how: Product,
    header: [u8; 0x40],
    read_header: [u8; 0x40],
    header_how: Product,
    key: u32,
}

fn get32(p: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(p[at..at + 4].try_into().unwrap())
}

/// The car in a garage place of a save's payload, its id and its paint; `None` for a place with none in use.
fn car_at(payload: &[u8], place: usize) -> Option<(u32, u32)> {
    let at = GARAGE_LIST + GARAGE_PLACE * place;
    let (id, how) = (get32(payload, at), get32(payload, at + 8));
    (id != u32::MAX && how & 1 != 0).then_some((id, how >> 2 & 0x7F))
}

fn won_in(payload: &[u8], unit: usize) -> bool {
    let unit = get32(payload, RACE_UNITS + 4 * unit);
    unit & 15 != 0 && (unit >> 4) & 15 == 0
}

fn event_won_in(payload: &[u8], event: &Event) -> bool {
    match event.championship {
        Some(unit) => won_in(payload, unit),
        None => event.races.iter().all(|&unit| won_in(payload, unit)),
    }
}

fn put32(p: &mut [u8], at: usize, v: u32) {
    p[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn file<'a>(dir: &'a SaveDir, name: &str) -> Result<&'a [u8], String> {
    dir.files
        .iter()
        .find(|f| f.name == name)
        .map(|f| f.data.as_slice())
        .ok_or_else(|| {
            tr!(
                "o save não tem o arquivo {}",
                "the save has no {} file",
                name
            )
        })
}

impl Gt4Save {
    /// Reads the game from its folder. `Err` says why it cannot be edited.
    pub fn read(dir: &SaveDir) -> Result<Self, String> {
        if dir.name != FOLDER {
            return Err(tr!(
                "{} não é o save do GT4 americano ({FOLDER})",
                "{} is not the US GT4 save ({FOLDER})",
                dir.name
            ));
        }
        let data = file(dir, FOLDER)?;
        if data.len() != codec::scrambled_size(PAYLOAD) {
            return Err(tr!(
                "o arquivo do jogo tem {} bytes, e não {}",
                "the game data file has {} bytes instead of {}",
                data.len(),
                codec::scrambled_size(PAYLOAD)
            ));
        }
        let (payload, data_how, random) = codec::unscramble(data, 0).ok_or_else(|| {
            t(
                "o CRC do arquivo do jogo não confere: o save está danificado",
                "the game data file's CRC does not match: the save is damaged",
            )
            .to_string()
        })?;
        if get32(&payload, 0) != MAGIC
            || get32(&payload, 4) != (PAYLOAD as u32 - 0x10).wrapping_neg()
            || get32(&payload, 8) != codec::crc32(&payload[0x10..PAYLOAD])
        {
            return Err(t(
                "o conteúdo do arquivo do jogo não confere (cabeçalho ou CRC)",
                "the game data's contents do not match (header or CRC)",
            )
            .into());
        }
        let key = get32(&payload, GARAGE_KEY);
        let garage = file(dir, GARAGE)?;
        let coded: [u8; 0x40] = garage
            .get(..0x40)
            .and_then(|h| h.try_into().ok())
            .ok_or_else(|| {
                t(
                    "o arquivo garage é curto demais",
                    "the garage file is too short",
                )
                .to_string()
            })?;
        let other = || -> String {
            t(
                "o arquivo garage é de outro jogo (a chave não confere)",
                "the garage file belongs to another game (its key does not match)",
            )
            .into()
        };
        let (header, header_how) = codec::decode_header(&coded, key).ok_or_else(other)?;
        let serial = get32(&payload, GARAGE_SERIAL);
        if get32(&header, 0x2C) != serial && get32(&header, 0x30) != serial {
            return Err(other());
        }
        Ok(Self {
            read_payload: payload.clone(),
            payload,
            random,
            data_how,
            header,
            read_header: header,
            header_how,
            key,
        })
    }

    pub fn name(&self) -> String {
        let field = &self.payload[NAME..NAME + 0x20];
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        String::from_utf8_lossy(&field[..end]).into_owned()
    }

    /// Renames the player, as the game's name page allows: 1 to [`NAME_LETTERS`] ASCII letters
    /// and digits. Another name is refused and nothing changes.
    pub fn set_name(&mut self, name: &str) -> bool {
        if !valid_name(name) || name.is_empty() {
            return false;
        }
        let field = &mut self.payload[NAME..NAME + 0x20];
        field.fill(0);
        field[..name.len()].copy_from_slice(name.as_bytes());
        true
    }

    pub fn credits(&self) -> u64 {
        (get32(&self.header, 0) as u64) << 32 | get32(&self.header, 4) as u64
    }

    pub fn set_credits(&mut self, credits: u64) {
        let credits = credits.min(MAX_CREDITS);
        put32(&mut self.header, 0, (credits >> 32) as u32);
        put32(&mut self.header, 4, credits as u32);
    }

    /// The save's key, which a new game draws and keeps.
    pub fn key(&self) -> u32 {
        get32(&self.payload, GARAGE_KEY)
    }

    /// Whether the race's best result and the one that counts for the event's car are both first place, which is when
    /// the game's "any car in a race already won" takes its rules off (`gt4/event_rules.cpp`).
    pub fn won_for_its_car(&self, unit: usize) -> bool {
        get32(&self.read_payload, RACE_UNITS + 4 * unit) & 0xF0F0 == 0
    }

    /// The game's day as the program counts it.
    pub fn today(&self) -> u32 {
        get32(&self.payload, TODAY)
    }

    /// Days gone by since the first day.
    pub fn days(&self) -> u32 {
        self.today().saturating_sub(FIRST_DAY)
    }

    /// The date of the game's day: (year, month, day).
    pub fn date(&self) -> (i32, u32, u32) {
        civil(self.today())
    }

    /// The cars in the garage.
    pub fn garage(&self) -> Vec<Owned> {
        (0..GARAGE_PLACES)
            .filter_map(|place| {
                let (id, paint) = car_at(&self.payload, place)?;
                let at = GARAGE_LIST + GARAGE_PLACE * place;
                Some(Owned {
                    id,
                    paint,
                    power: (get32(&self.payload, at + 8) >> 9 & 0x3FFFF) as f32 / 100.,
                    weight: get32(&self.payload, at + 0xC),
                    meters: get32(&self.payload, at + 0x14),
                })
            })
            .collect()
    }

    /// The diary, the first day kept first.
    pub fn diary(&self) -> Vec<Entry> {
        let count = (get32(&self.payload, DIARY_COUNT) as usize).min(DIARY_DAYS);
        let first = self.today().saturating_sub(count as u32);
        let time = |ms| (ms < NO_TIME).then_some(ms);
        (0..count)
            .map(|n| {
                let at = DIARY + 16 * n;
                let [kind, a, b, c] = [0, 1, 2, 3].map(|i| self.payload[at + i]);
                let (value, code) = (get32(&self.payload, at + 4), get32(&self.payload, at + 8));
                Entry {
                    day: first + n as u32,
                    what: match kind {
                        1 => Happened::Got(code, b),
                        2 => Happened::Sold(code, u16::from_le_bytes([b, c])),
                        3 => Happened::Race(code, a, time(value), b == 0),
                        4 => Happened::License(code, a, time(value)),
                        5 => Happened::Mission(code, a, time(value)),
                        6 | 7 => Happened::Part,
                        8 => Happened::Run(c),
                        _ => Happened::Nothing,
                    },
                }
            })
            .collect()
    }

    /// Each car's best in the game's ranking of a machine test, the best first: its id, the seconds, or the km/h of the
    /// top speed, and the value as the save has it.
    pub fn machine_test(&self, test: usize) -> Vec<(u32, f32, u32)> {
        let mut best: Vec<(u32, f32, u32)> = Vec::new();
        for n in 0..RANK_ENTRIES {
            let at = MACHINE_TESTS + MACHINE_TABLE * test + MACHINE_ENTRY * n;
            let (raw, car) = (get32(&self.payload, at), get32(&self.payload, at + 8));
            let value = match test {
                TOP_SPEED => f32::from_bits(raw) * 3.6,
                _ => raw as f32 / 1000.,
            };
            if car != u32::MAX && value > 0. && best.iter().all(|run| run.0 != car) {
                best.push((car, value, raw));
            }
        }
        best
    }

    pub fn totals(&self) -> Totals {
        let get64 =
            |at| get32(&self.payload, at) as u64 | (get32(&self.payload, at + 4) as u64) << 32;
        Totals {
            points: get64(POINTS),
            prize_money: get64(POINTS + 8),
            prize_cars: get32(&self.payload, POINTS + 0x10),
            places: std::array::from_fn(|n| get32(&self.payload, POINTS + 0x14 + 4 * n)),
            meters: (get64(POINTS + 0x30), get64(POINTS + 0x38)),
        }
    }

    /// The B-Spec driver's skill as the game counts it (0x00468B58).
    pub fn driver(&self) -> Driver {
        let table: [u32; 192] = std::array::from_fn(|n| {
            let at = DRIVER + 2 * n;
            u16::from_le_bytes([self.payload[at], self.payload[at + 1]]).into()
        });
        Driver::of(&table)
    }

    /// Moves the game to `days` after the first day as the game passes days: going on adds days
    /// with nothing in them to the diary (the oldest dropped past 2,922), going back takes the
    /// latest days out.
    pub fn set_days(&mut self, days: u32) {
        let target = FIRST_DAY + days.min(MAX_DAYS);
        let mut count = (get32(&self.payload, DIARY_COUNT) as usize).min(DIARY_DAYS);
        let mut today = self.today();
        while today < target {
            if count == DIARY_DAYS {
                self.payload
                    .copy_within(DIARY + 16..DIARY + 16 * DIARY_DAYS, DIARY);
                count -= 1;
            }
            self.payload[DIARY + 16 * count..DIARY + 16 * (count + 1)].fill(0);
            count += 1;
            today += 1;
        }
        while today > target {
            if count > 0 {
                count -= 1;
                self.payload[DIARY + 16 * count..DIARY + 16 * (count + 1)].fill(0);
            }
            today -= 1;
        }
        put32(&mut self.payload, DIARY_COUNT, count as u32);
        put32(&mut self.payload, TODAY, today);
    }

    fn unit(&self, test: &LicenseTest) -> u32 {
        get32(&self.payload, RACE_UNITS + 4 * test.unit)
    }

    pub fn medal(&self, test: &LicenseTest) -> Medal {
        let unit = self.unit(test);
        if unit & 15 == 0 {
            return Medal::None;
        }
        match (unit >> 4) & 15 {
            9 => Medal::Gold,
            10 => Medal::Silver,
            11 => Medal::Bronze,
            r if r < 13 => Medal::Passed,
            _ => Medal::None,
        }
    }

    /// The test's best time in ms, if it has one.
    pub fn best_time(&self, test: &LicenseTest) -> Option<u32> {
        let time = get32(&self.payload, self.ranking(test));
        (time != NO_TIME).then_some(time)
    }

    fn ranking(&self, test: &LicenseTest) -> usize {
        LICENSE_RECORDS + LICENSE_RECORD * test.ranking
    }

    /// Gives a test a medal as GT4 Revisited's editor does: the record's kind "license" with the
    /// medal as best and last result; its ranking loses the times that earn more than the medal
    /// and takes the medal's own limit (dated `today`, the real date) when no time left earns it.
    /// `Medal::None` clears the test. `Medal::Passed` is not offered: it is left alone.
    pub fn set_medal(&mut self, test: &LicenseTest, medal: Medal, today: (u16, u8, u8)) {
        if medal == Medal::Passed {
            return;
        }
        let at = RACE_UNITS + 4 * test.unit;
        let unit = if medal == Medal::None {
            FRESH_UNIT
        } else {
            let r = medal.result();
            (self.unit(test) & !0xFFF) | 1 | r << 4 | r << 8
        };
        put32(&mut self.payload, at, unit);
        let base = self.ranking(test);
        for i in (0..RANK_ENTRIES).rev() {
            let time = get32(&self.payload, base + i * RANK_ENTRY);
            if time == NO_TIME {
                continue;
            }
            let better = [Medal::Bronze, Medal::Silver, Medal::Gold]
                .into_iter()
                .filter(|&m| m > medal)
                .any(|m| m.limit(&test.limits) != 0 && time <= m.limit(&test.limits));
            if medal == Medal::None || better {
                self.delete_entry(base, i);
            }
        }
        let limit = medal.limit(&test.limits);
        if medal == Medal::None || limit == 0 {
            return;
        }
        let best = get32(&self.payload, base);
        if best != NO_TIME && best <= limit {
            return;
        }
        self.insert_entry(base, limit, medal.result() as u8, today);
    }

    /// 0x4320B8: in order of time, the later places moved down (the last one dropped).
    fn insert_entry(&mut self, base: usize, time: u32, result: u8, (y, m, d): (u16, u8, u8)) {
        let entry = |i: usize| base + i * RANK_ENTRY;
        let mut at = 0;
        while at < RANK_ENTRIES {
            let t = get32(&self.payload, entry(at));
            if t == NO_TIME || t > time {
                break;
            }
            at += 1;
        }
        if at >= RANK_ENTRIES {
            return;
        }
        self.payload
            .copy_within(entry(at)..entry(RANK_ENTRIES - 1), entry(at + 1));
        let o = entry(at);
        self.payload[o..o + RANK_ENTRY].fill(0);
        put32(&mut self.payload, o, time);
        self.payload[o + 4..o + 6].copy_from_slice(&y.to_le_bytes());
        self.payload[o + 6] = m;
        self.payload[o + 7] = d;
        self.payload[o + 8] = result;
        self.payload[o + 9..o + 17].copy_from_slice(b"--------");
    }

    /// The later places move up; the last place becomes empty.
    fn delete_entry(&mut self, base: usize, i: usize) {
        let entry = |i: usize| base + i * RANK_ENTRY;
        self.payload
            .copy_within(entry(i + 1)..entry(RANK_ENTRIES), entry(i));
        let o = entry(RANK_ENTRIES - 1);
        self.payload[o..o + RANK_ENTRY].fill(0);
        put32(&mut self.payload, o, NO_TIME);
        self.payload[o + 8] = 15;
        self.payload[o + 9..o + 17].copy_from_slice(b"--------");
    }

    /// Whether the race or mission of `unit` is won, in first place.
    pub fn won(&self, unit: usize) -> bool {
        won_in(&self.payload, unit)
    }

    /// Whether it was won when the save was read, before the changes not yet written.
    pub fn won_on_card(&self, unit: usize) -> bool {
        won_in(&self.read_payload, unit)
    }

    /// Completes a race or a mission as the game leaves it at the finish of a win: first place as the best and as the
    /// last result. The present page gives an event's car when all its races are won and it has yet to look at one's
    /// last result, so one already won stays as it is: its car would come again. A mission set's car comes once, by
    /// its bit among the presents given.
    fn win(&mut self, unit: usize, kind: u32) {
        if !self.won(unit) {
            let at = RACE_UNITS + 4 * unit;
            let rest = get32(&self.payload, at) & !0xFFF;
            put32(&mut self.payload, at, rest | kind);
        }
    }

    /// Completes the missions of `units`; the game gives the cars of the sets, as with the licenses.
    pub fn complete_missions(&mut self, units: &[usize]) {
        for &unit in units {
            self.win(unit, KIND_MISSION);
        }
    }

    /// Takes back [`Self::complete_missions`]: the missions of `units` not won on the card are as they were read.
    pub fn undo_missions(&mut self, units: &[usize]) {
        for &unit in units {
            if !self.won_on_card(unit) {
                self.restore(unit);
            }
        }
    }

    /// A race record unit as it was read from the card.
    fn restore(&mut self, unit: usize) {
        let at = RACE_UNITS + 4 * unit;
        put32(&mut self.payload, at, get32(&self.read_payload, at));
    }

    /// Whether `event` is won, by the game's rule: a championship by its own record, the others by all of their races.
    pub fn event_won(&self, event: &Event) -> bool {
        event_won_in(&self.payload, event)
    }

    /// Whether it was won when the save was read, before the changes not yet written.
    pub fn event_won_on_card(&self, event: &Event) -> bool {
        event_won_in(&self.read_payload, event)
    }

    /// Wins every race of `event`, and the championship. One already won stays as the player won it.
    pub fn complete_event(&mut self, event: &Event) {
        if self.event_won(event) {
            return;
        }
        for &unit in event.races.iter().chain(&event.championship) {
            self.win(unit, KIND_EVENT);
        }
    }

    /// Takes back [`Self::complete_event`]: an event not won on the card is as it was read.
    pub fn undo_event(&mut self, event: &Event) {
        if self.event_won_on_card(event) {
            return;
        }
        for &unit in event.races.iter().chain(&event.championship) {
            self.restore(unit);
        }
    }

    /// Whether the game already gave `prize`: its present page gives a car the medals earn once,
    /// when Gran Turismo mode opens.
    pub fn prize_given(&self, prize: Prize) -> bool {
        self.present_given(prize.bit())
    }

    fn present_given(&self, bit: usize) -> bool {
        self.payload[PRESENTS + bit / 8] & (1 << (bit % 8)) != 0
    }

    /// Clears a bit of the presents given: the game gives that present again. No bit is ever set, so no prize can be
    /// kept from the player.
    fn give_again(&mut self, bit: usize) {
        self.payload[PRESENTS + bit / 8] &= !(1 << (bit % 8));
    }

    /// Whether every mission of a set is won.
    fn set_won(&self, set: usize, disc: &Disc) -> bool {
        let set = &MISSION_SETS[set];
        disc.missions
            .get(set.first - 1..set.last)
            .is_some_and(|units| units.iter().all(|&unit| self.won(unit)))
    }

    /// Whether the present page already saw a won event. It moves the win of a race to the result shown on the map (bits
    /// 12-15), and gives the car when it moves the last one. Of a championship it looks only at the own record, gives the
    /// car for a win there as the latest result (bits 8-11), and empties that result.
    fn event_given(&self, event: &Event) -> bool {
        let unit = |unit: usize| get32(&self.payload, RACE_UNITS + 4 * unit);
        match event.championship {
            Some(own) => unit(own) >> 8 & 15 != 0,
            None => event.races.iter().all(|&race| unit(race) >> 12 & 15 == 0),
        }
    }

    /// Whether the medals of `licenses` earn `prize`.
    pub fn prize_earned(&self, prize: Prize, licenses: &[License]) -> bool {
        license_of(prize, licenses).is_some_and(|license| {
            !license.tests.is_empty()
                && license
                    .tests
                    .iter()
                    .all(|test| self.medal(test) >= prize.earned.medal())
        })
    }

    /// Whether a place of the garage holds the car of id `id` (the low word of its code).
    fn in_garage(&self, id: u32) -> bool {
        (0..GARAGE_PLACES).any(|i| {
            let at = GARAGE_LIST + GARAGE_PLACE * i;
            let code = u64::from_le_bytes(self.payload[at..at + 8].try_into().unwrap());
            code != u64::MAX && code as u32 == id && self.payload[at + 8] & 1 != 0
        })
    }

    /// Whether a place of the garage holds that car in that paint.
    fn in_garage_painted(&self, id: u32, paint: u32) -> bool {
        (0..GARAGE_PLACES).any(|i| car_at(&self.payload, i) == Some((id, paint)))
    }

    /// The black race cars that the garage does not hold, by their places in [`BLACK_CARS`].
    pub fn missing_black(&self, disc: &Disc) -> Vec<usize> {
        let missing = |id: Option<u32>| id.is_some_and(|id| !self.in_garage_painted(id, BLACK));
        (0..BLACK_CARS.len())
            .filter(|&car| missing(disc.black_cars[car]))
            .collect()
    }

    /// Puts the missing black race cars in the garage, new, as the game leaves a prize car there. A full garage takes
    /// no more.
    pub fn receive_black(&mut self, disc: &Disc) {
        for car in self.missing_black(disc) {
            let free = |place: &usize| {
                let at = GARAGE_LIST + GARAGE_PLACE * place;
                self.payload[at..at + 8] == [0xFF; 8]
            };
            let (Some(id), Some(place)) = (disc.black_cars[car], (0..GARAGE_PLACES).find(free))
            else {
                return;
            };
            let BlackCar { power, weight, .. } = BLACK_CARS[car];
            let day = self.days();
            let at = GARAGE_LIST + GARAGE_PLACE * place;
            let how = 1 | BLACK << 2 | power << 9;
            for (i, v) in [id, 0, how, weight, day, 0, NO_RECORD, 0]
                .into_iter()
                .enumerate()
            {
                put32(&mut self.payload, at + 4 * i, v);
            }
        }
    }

    /// Whether so many thousandths of the game are completed, as Home counts them.
    fn completed(&self, from: usize, disc: &Disc) -> bool {
        let units = disc.completion();
        let won = units.iter().filter(|&&unit| self.won(unit)).count();
        !units.is_empty() && won * 1000 / units.len() >= from
    }

    /// Marks the car of id `id` as sold, for the tests in the game.
    #[cfg(test)]
    pub fn sell(&mut self, id: u32) {
        for i in 0..GARAGE_PLACES {
            let at = GARAGE_LIST + GARAGE_PLACE * i;
            if get32(&self.payload, at) == id {
                self.payload[at + 8] &= !1;
            }
        }
    }

    /// The prize cars earned and already given that the garage does not hold (sold). A prize whose car the disc's table
    /// does not name is never counted.
    pub fn missing<'a>(&self, disc: &'a Disc) -> Missing<'a> {
        let sold = |id: Option<u32>| id.is_some_and(|id| !self.in_garage(id));
        Missing {
            licenses: self.missing_prizes(&disc.licenses),
            sets: (0..MISSION_SETS.len())
                .filter(|&set| {
                    self.set_won(set, disc)
                        && self.present_given(MISSION_PRESENTS + set)
                        && sold(disc.mission_prizes[set])
                })
                .collect(),
            completion: (0..COMPLETION_PRIZES.len())
                .filter(|&i| {
                    let CompletionPrize { from, paint, .. } = COMPLETION_PRIZES[i];
                    self.present_given(COMPLETION_PRESENTS + i)
                        && self.completed(from, disc)
                        && disc.completion_prizes[i]
                            .is_some_and(|id| !self.in_garage_painted(id, paint))
                })
                .collect(),
            events: disc
                .events()
                .filter(|e| self.event_won(e) && self.event_given(e) && sold(e.prize))
                .collect(),
        }
    }

    /// The prize cars earned that the game gives when Gran Turismo mode next opens.
    pub fn waiting(&self, disc: &Disc) -> usize {
        let sets = (0..MISSION_SETS.len())
            .filter(|&set| self.set_won(set, disc) && !self.present_given(MISSION_PRESENTS + set));
        let events = disc
            .events()
            .filter(|e| self.event_won(e) && !self.event_given(e));
        let completion = (0..COMPLETION_PRIZES.len()).filter(|&i| {
            disc.completion_prizes[i].is_some()
                && !self.present_given(COMPLETION_PRESENTS + i)
                && self.completed(COMPLETION_PRIZES[i].from, disc)
        });
        self.waiting_prizes(&disc.licenses) + sets.count() + events.count() + completion.count()
    }

    /// The license cars of [`Self::missing`].
    fn missing_prizes(&self, licenses: &[License]) -> Vec<Prize> {
        PRIZES
            .into_iter()
            .filter(|&prize| self.prize_earned(prize, licenses) && self.prize_given(prize))
            .filter(|&prize| {
                license_of(prize, licenses)
                    .and_then(|license| license.prizes[prize.earned as usize])
                    .is_some_and(|id| !self.in_garage(id))
            })
            .collect()
    }

    /// The license cars of [`Self::waiting`].
    fn waiting_prizes(&self, licenses: &[License]) -> usize {
        PRIZES
            .into_iter()
            .filter(|&prize| self.prize_earned(prize, licenses) && !self.prize_given(prize))
            .count()
    }

    /// Has the game give the missing prize cars again, the next time Gran Turismo mode opens: clears the licenses',
    /// missions' and completion's bits, and makes a race of each event, or a championship's own record, a win the present page has yet to
    /// look at. The best results stay.
    pub fn receive_missing(&mut self, disc: &Disc) {
        let missing = self.missing(disc);
        for prize in missing.licenses {
            self.give_again(prize.bit());
        }
        for set in missing.sets {
            self.give_again(MISSION_PRESENTS + set);
        }
        for prize in missing.completion {
            self.give_again(COMPLETION_PRESENTS + prize);
        }
        for event in missing.events {
            let at = RACE_UNITS + 4 * event.championship.unwrap_or(event.races[0]);
            let rest = get32(&self.payload, at) & !0xFFFF;
            put32(&mut self.payload, at, rest | 0xF000 | KIND_EVENT);
        }
    }

    /// What changed since the save was read, of what an achievement can depend on (#376).
    pub fn changes(&self) -> Changes {
        let best = |payload: &[u8], unit: usize| match get32(payload, RACE_UNITS + 4 * unit) {
            v if v & 15 == 0 => 15,
            v => (v >> 4) & 15,
        };
        let days = get32(&self.read_payload, TODAY).saturating_sub(FIRST_DAY);
        Changes {
            career: get32(&self.payload, GARAGE_KEY),
            results: (0..RACE_UNIT_COUNT)
                .map(|u| (u, best(&self.read_payload, u), best(&self.payload, u)))
                .filter(|(_, old, new)| old != new)
                .collect(),
            days: (days != self.days()).then_some((days, self.days())),
            cars: (0..GARAGE_PLACES)
                .filter(|&i| car_at(&self.read_payload, i).is_none())
                .filter_map(|i| car_at(&self.payload, i))
                .collect(),
        }
    }

    pub fn changed(&self) -> bool {
        self.payload != self.read_payload || self.header != self.read_header
    }

    /// The same game state (payload and garage header) as `other`.
    pub fn same_as(&self, other: &Gt4Save) -> bool {
        // The payload's own CRC is made again at the write; compare past it.
        self.payload[0x10..] == other.payload[0x10..] && self.header == other.header
    }

    /// The files to write back, each the same length as before: the game data file when its
    /// payload changed, the garage file with its new header when the credits changed. Each is
    /// read back before it is returned.
    pub fn files(&self, dir: &SaveDir) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut out = Vec::new();
        if self.payload != self.read_payload {
            let mut payload = self.payload.clone();
            let crc = codec::crc32(&payload[0x10..PAYLOAD]);
            put32(&mut payload, 8, crc);
            let data = codec::scramble(&payload[..PAYLOAD], 0, self.random, self.data_how);
            match codec::unscramble(&data, 0) {
                Some((back, _, _)) if back == payload => {}
                _ => {
                    return Err(t(
                        "o arquivo do jogo novo não lê de volta",
                        "the new game data file does not read back",
                    )
                    .into());
                }
            }
            out.push((FOLDER.to_string(), data));
        }
        if self.header != self.read_header {
            let mut garage = file(dir, GARAGE)?.to_vec();
            let mut coded = self.header;
            codec::encode_header(&mut coded, self.key, self.header_how);
            if codec::decode_header(&coded, self.key).map(|h| h.0) != Some(self.header) {
                return Err(t(
                    "o cabeçalho novo do garage não lê de volta",
                    "the new garage header does not read back",
                )
                .into());
            }
            garage[..0x40].copy_from_slice(&coded);
            out.push((GARAGE.to_string(), garage));
        }
        Ok(out)
    }
}

/// The most letters the game's name page takes.
pub const NAME_LETTERS: usize = 10;

/// A car in the garage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Owned {
    pub id: u32,
    pub paint: u32,
    /// In PS; the game brings it up to date only when the player gets in or out of the car.
    pub power: f32,
    /// In kg.
    pub weight: u32,
    pub meters: u32,
}

/// A day of the diary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub day: u32,
    pub what: Happened,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Happened {
    /// A day passed, or one of a kind not known.
    Nothing,
    /// The car's id and how: 1 new, 2 used, 3 a trade, 4 a present.
    Got(u32, u8),
    /// The car's id and the price, which stops at 65,535.
    Sold(u32, u16),
    /// The race's id, the place from 0 (15 unfinished), the best lap in ms and whether it ended a championship, won.
    Race(u32, u8, Option<u32>, bool),
    /// The test's race, the result as the game keeps it and the time in ms.
    License(u32, u8, Option<u32>),
    /// The mission's race, the place from 0 (15 unfinished) and the time in ms.
    Mission(u32, u8, Option<u32>),
    /// Wheels or a wing bought.
    Part,
    /// A run alone: 1 practice, 5 Photo Travel, 6 a machine test.
    Run(u8),
}

/// The career's totals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub points: u64,
    pub prize_money: u64,
    pub prize_cars: u32,
    /// Finishes from first to sixth, then the unfinished.
    pub places: [u32; 7],
    /// Driven in A-spec and in B-spec.
    pub meters: (u64, u64),
}

/// The B-Spec driver's skill, as Home and the Status page show it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Driver {
    /// Up to 10,000.
    pub level: u32,
    /// Up to 100 each.
    pub machine: u32,
    pub course: u32,
    pub battle: u32,
}

impl Driver {
    /// Two tables of the experience with the machine and the course, up to 1,024 a cell, and one of battles, up to 256.
    /// Only the cells near the diagonal count; two of the others keep the distance driven.
    fn of(table: &[u32; 192]) -> Self {
        const FULL: u32 = 59_160;
        let near = |i: usize| i.saturating_sub(4)..(i + 5).min(8);
        // A row's weight (0x00623E40).
        let weight = |row: usize| row as u32 + 8;
        let first = |at: usize| table[at].min(1024) + table[64 + at].min(1024);
        let battle = |at: usize| table[128 + at].min(256);
        let driven = |scale: u32| [120, 184].map(|at| table[at] * scale / FULL);

        let (mut machine, mut course) = (0, 0);
        let (mut battles, mut all, mut full) = (0, 0, 0);
        for i in 0..8 {
            let column: u32 = near(i).map(|row| first(row * 8 + i) * weight(row)).sum();
            machine += column * 125 / near(i).map(|row| 2048 * weight(row)).sum::<u32>();
            let cells = near(i).len() as u32;
            let row: u32 = near(i).map(|n| first(i * 8 + n)).sum::<u32>() * weight(i);
            course += row * 125 / (2048 * weight(i) * cells);
            let won = near(i).map(|n| battle(i * 8 + n)).sum::<u32>() * weight(i);
            battles += won;
            all += u64::from(row + 4 * won);
            full += weight(i) * cells;
        }
        let [a, b] = driven(1000);
        let course = (course * 70 + a * 20 + b * 10) / 100;
        let battle = (battles * 1000 / (256 * full) * 70 + b * 30) / 100;
        let [a, b] = driven(10_000);
        let level = (all * 10_000 / u64::from(3072 * full)) as u32;
        let level = (level * 70 + a * 20 + b * 10) / 100;
        Self {
            level: level.min(10_000),
            machine: machine.min(1000) / 10,
            course: course.min(1000) / 10,
            battle: battle.min(1000) / 10,
        }
    }
}

/// A name, or a name being typed, the game takes: ASCII letters and digits, at most
/// [`NAME_LETTERS`].
pub fn valid_name(name: &str) -> bool {
    name.len() <= NAME_LETTERS && name.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A program day number as a date: the proleptic Gregorian ordinal + 1,721,424 (0x5797A8), the
/// ordinal 1 being 0001-01-01.
pub fn civil(day: u32) -> (i32, u32, u32) {
    // Days since 1970-01-01: the ordinal of 1970-01-01 is 719,163.
    let z = day as i64 - 1_721_424 - 719_163 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32;
    (y, m, d)
}

/// Today's date on the Mac's clock, as the game dates a ranking entry.
pub fn clock_date() -> (u16, u8, u8) {
    // SAFETY: time and localtime_r only write the values passed.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        (
            (tm.tm_year + 1900) as u16,
            (tm.tm_mon + 1) as u8,
            tm.tm_mday as u8,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memcard::SaveFile;
    use std::collections::BTreeSet;

    #[test]
    fn first_day_is_the_second_of_april_2005() {
        assert_eq!(civil(FIRST_DAY), (2005, 4, 2));
        assert_eq!(civil(FIRST_DAY + 365), (2006, 4, 2));
    }

    fn save_file(name: &str, data: Vec<u8>) -> SaveFile {
        SaveFile {
            name: name.into(),
            mode: 0x8497,
            created: [0; 8],
            modified: [0; 8],
            data,
        }
    }

    /// A made-up game: a payload with the program's header, a garage header of its key.
    fn made_up() -> SaveDir {
        let mut payload = vec![0u8; PAYLOAD];
        put32(&mut payload, 0, MAGIC);
        put32(&mut payload, 4, (PAYLOAD as u32 - 0x10).wrapping_neg());
        payload[NAME..NAME + 4].copy_from_slice(b"Kaz\0");
        put32(&mut payload, TODAY, FIRST_DAY + 10);
        put32(&mut payload, DIARY_COUNT, 10);
        put32(&mut payload, GARAGE_KEY, 0x5EED_1234);
        put32(&mut payload, GARAGE_SERIAL, 1);
        for unit in 0..768 {
            put32(&mut payload, RACE_UNITS + 4 * unit, FRESH_UNIT);
        }
        for record in 0..125 {
            for i in 0..RANK_ENTRIES {
                let o = LICENSE_RECORDS + record * LICENSE_RECORD + i * RANK_ENTRY;
                put32(&mut payload, o, NO_TIME);
                payload[o + 8] = 15;
                payload[o + 9..o + 17].copy_from_slice(b"--------");
            }
        }
        let crc = codec::crc32(&payload[0x10..]);
        put32(&mut payload, 8, crc);
        let mut header = [0u8; 0x40];
        header[4..8].copy_from_slice(&50_000u32.to_le_bytes());
        put32(&mut header, 0x2C, 0);
        put32(&mut header, 0x30, 1);
        put32(&mut header, 0x38, 0x5EED_1234);
        put32(&mut header, 0x3C, 77);
        codec::encode_header(&mut header, 0x5EED_1234, Product::Console);
        let mut garage = vec![0xA5u8; 0x40 + 0x500];
        garage[..0x40].copy_from_slice(&header);
        SaveDir {
            name: FOLDER.into(),
            mode: 0x8427,
            created: [0; 8],
            modified: [0; 8],
            files: vec![
                save_file(GARAGE, garage),
                save_file(FOLDER, codec::scramble(&payload, 0, 99, Product::Console)),
            ],
        }
    }

    fn test(unit: usize, ranking: usize) -> LicenseTest {
        LicenseTest {
            label: "l0b0001".into(),
            unit,
            ranking,
            limits: [60_000, 62_000, 65_000],
        }
    }

    fn reread(dir: &SaveDir, save: &Gt4Save) -> (SaveDir, Gt4Save) {
        let mut dir = dir.clone();
        for (name, data) in save.files(&dir).unwrap() {
            let file = dir.files.iter_mut().find(|f| f.name == name).unwrap();
            assert_eq!(file.data.len(), data.len());
            file.data = data;
        }
        let again = Gt4Save::read(&dir).unwrap();
        (dir, again)
    }

    #[test]
    fn credits_change_only_the_garage_header() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        assert_eq!(
            (save.name().as_str(), save.credits(), save.days()),
            ("Kaz", 50_000, 10)
        );
        assert!(save.files(&dir).unwrap().is_empty());
        save.set_credits(5_000_000_000);
        let files = save.files(&dir).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, GARAGE);
        assert_eq!(files[0].1[0x40..], file(&dir, GARAGE).unwrap()[0x40..]);
        let (_, again) = reread(&dir, &save);
        assert_eq!(again.credits(), MAX_CREDITS);
    }

    #[test]
    fn names_follow_the_name_page() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        for bad in ["", "Ariel Senna", "Ariel_1", "ÁriEl", "ABCDEFGHIJK"] {
            assert!(!save.set_name(bad), "{bad}");
        }
        assert_eq!(save.name(), "Kaz");
        assert!(save.set_name("Ayrton1960"));
        let (_, again) = reread(&dir, &save);
        assert_eq!(again.name(), "Ayrton1960");
        let mut again = again;
        assert!(again.set_name("Ana"));
        assert_eq!(&again.payload[NAME..NAME + 3], b"Ana");
        assert!(again.payload[NAME + 3..NAME + 0x20].iter().all(|&b| b == 0));
    }

    #[test]
    fn days_go_on_and_back_through_the_diary() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        save.set_days(400);
        assert_eq!(save.changes().days, Some((10, 400)));
        assert_eq!((save.days(), get32(&save.payload, DIARY_COUNT)), (400, 400));
        save.set_days(3);
        assert_eq!((save.days(), get32(&save.payload, DIARY_COUNT)), (3, 3));
        save.set_days(4000);
        assert_eq!(
            (save.days(), get32(&save.payload, DIARY_COUNT)),
            (4000, 2922)
        );
        let (_, again) = reread(&dir, &save);
        assert_eq!(again.days(), 4000);
    }

    #[test]
    fn prizes_are_the_bits_the_present_page_reads() {
        // Found on the disc: 116 the Lupo (B got), 117 the Sunfire (A got), 128 the Jensen (IB
        // gold), 130 the Model T (S gold).
        let bits: Vec<usize> = PRIZES.iter().map(|p| p.bit()).collect();
        assert_eq!(bits, (116..=130).collect::<Vec<_>>());
        assert_eq!(PRIZES[1].car, "Pontiac Sunfire GXP Concept '02");
        assert_eq!(PRIZES[12].car, "Jensen Interceptor MkIII '74");
    }

    /// The game's evaluator has the same list (#412), to tell the cars that come from wins of the editor.
    #[test]
    fn the_prize_cars_are_the_ones_the_game_knows() {
        let listed: Vec<&str> = include_str!("../../../../gt4/achievements/prizes.hpp")
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with('{'))
            .collect();
        let mut ours = Vec::new();
        for p in PRIZES {
            let medal = 11 - p.earned as u32;
            let license = disc::CATEGORIES[p.license].0;
            ours.push(format!("{{\"{license}\", {medal}, \"{}\"}},", p.label));
        }
        ours.extend(disc::mission_prizes());
        for p in COMPLETION_PRIZES {
            ours.push(format!("{{{}, \"{}\"}},", p.from / 10, p.label));
        }
        let halls = halls::HALLS.iter().chain(&halls::MAKERS);
        let events = halls.flat_map(|hall| hall.events);
        ours.extend(events.map(|e| format!("{{\"{}\", \"{}\"}},", e.label, e.prize)));
        ours.extend(disc::special_prizes());
        assert_eq!(listed, ours);
    }

    /// License B with two tests and ids 10, 11, 12 for its three cars.
    fn license_b() -> License {
        let mut tests = vec![test(590, 0), test(591, 1)];
        tests[1].label = "l0b0002".into();
        License {
            category: "l0b",
            tests,
            prizes: [Some(10), Some(11), Some(12)],
        }
    }

    fn disc_of(licenses: &[License]) -> Disc {
        Disc {
            licenses: licenses.to_vec(),
            missions: (675..709).collect(),
            mission_prizes: [Some(20), Some(21), Some(22), Some(23), None],
            completion_prizes: [Some(30), Some(31), Some(32)],
            black_cars: [Some(40), Some(41), Some(42), Some(43)],
            special: Default::default(),
            halls: Default::default(),
            makers: Default::default(),
        }
    }

    #[test]
    fn mission_and_event_cars_sold_come_again() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let event = |races: &[usize], prize| Event {
            label: String::new(),
            races: races.to_vec(),
            championship: None,
            prize: Some(prize),
        };
        let mut disc = disc_of(&[]);
        disc.completion_prizes = [None; 3];
        disc.special[0] = vec![
            event(&[521, 524], 30),
            event(&[527, 530], 31),
            event(&[569], 32),
        ];
        // Sets 1, 2 and 5 and the first two events; set 3 is short of a mission.
        save.complete_missions(&disc.missions[..23]);
        save.complete_missions(&disc.missions[29..]);
        for event in &disc.special[0][..2] {
            save.complete_event(event);
        }
        assert_eq!((save.missing(&disc).len(), save.waiting(&disc)), (0, 5));

        // As the game leaves them once given; the first set's and the second event's cars are kept.
        for bit in [164, 165, 168] {
            save.payload[PRESENTS + bit / 8] |= 1 << (bit % 8);
        }
        for unit in [521, 524, 527, 530] {
            put32(&mut save.payload, RACE_UNITS + 4 * unit, 0x0010_0F02);
        }
        put_car(&mut save, 0, 20, true);
        put_car(&mut save, 1, 31, true);
        put_car(&mut save, 2, 21, false);
        save.read_payload = save.payload.clone();
        // The fifth set's car is not in the disc's table: never counted.
        let missing = save.missing(&disc);
        assert_eq!(missing.sets, [1]);
        assert_eq!(missing.events, [&disc.special[0][0]]);
        assert_eq!((missing.len(), save.waiting(&disc)), (2, 0));

        save.receive_missing(&disc);
        assert_eq!((save.missing(&disc).len(), save.waiting(&disc)), (0, 2));
        let unit = |unit: usize| get32(&save.payload, RACE_UNITS + 4 * unit);
        assert_eq!((unit(521), unit(524)), (0x0010_F002, 0x0010_0F02));
        assert!(save.present_given(164) && !save.present_given(165) && save.present_given(168));
        // Nothing for the Editor tag: the results are the same.
        assert!(save.changes().results.is_empty());
    }

    fn put_car(save: &mut Gt4Save, place: usize, id: u32, in_use: bool) {
        let at = GARAGE_LIST + GARAGE_PLACE * place;
        save.payload[at..at + 8]
            .copy_from_slice(&(0x0000_0007_0000_0000u64 | id as u64).to_le_bytes());
        save.payload[at + 8] = if in_use { 0x0B } else { 0x0A };
    }

    #[test]
    fn the_cars_of_the_completion_sold_come_again() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        // The missions alone are the whole game here: 34 of them, so 9 are 25 % and 17 are 50 %.
        let disc = disc_of(&[]);
        for unit in 675..683 {
            save.win(unit, KIND_MISSION);
        }
        assert_eq!(save.waiting(&disc), 0);
        for unit in 683..709 {
            save.win(unit, KIND_MISSION);
        }
        let given = |save: &Gt4Save| [169, 170, 171].map(|bit| save.present_given(bit));
        let sets = MISSION_SETS.len();
        assert_eq!(save.waiting(&disc), sets + 3);
        for bit in (MISSION_PRESENTS..MISSION_PRESENTS + sets).chain(169..172) {
            save.payload[PRESENTS + bit / 8] |= 1 << (bit % 8);
        }
        // The Nuvolari kept, the Jaguar sold; the Formula Gran Turismo there is not the black one.
        put_car(&mut save, 0, 30, true);
        save.payload[GARAGE_LIST + 8] = 1;
        put_car(&mut save, 1, 31, false);
        put_car(&mut save, 2, 32, true);
        assert_eq!(save.missing(&disc).completion, vec![1, 2]);
        save.receive_missing(&disc);
        assert_eq!(given(&save), [true, false, false]);
        // The black one.
        save.payload[GARAGE_LIST + GARAGE_PLACE * 2 + 8] = 1 | 10 << 2;
        save.payload[PRESENTS + 171 / 8] |= 1 << (171 % 8);
        assert!(save.missing(&disc).completion.is_empty());
    }

    #[test]
    fn the_black_cars_go_to_the_garage() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let end = GARAGE_LIST + GARAGE_PLACE * GARAGE_PLACES;
        save.payload[GARAGE_LIST..end].fill(0xFF);
        save.read_payload = save.payload.clone();
        let disc = disc_of(&[]);
        // The ordinary 787B is another car; the R92CP is there, in black.
        put_car(&mut save, 0, 40, true);
        put_car(&mut save, 1, 41, true);
        for (place, paint) in [(0, 0), (1, 1)] {
            let at = GARAGE_LIST + GARAGE_PLACE * place + 8;
            put32(&mut save.payload, at, 1 | paint << 2);
        }
        save.read_payload = save.payload.clone();
        assert_eq!(save.missing_black(&disc), vec![0, 2, 3]);
        save.receive_black(&disc);
        assert!(save.missing_black(&disc).is_empty());
        assert_eq!(save.changes().cars, vec![(40, 1), (42, 1), (43, 1)]);
        // As the game leaves a prize car: in use, its paint, power and weight, the day, no record.
        let at = GARAGE_LIST + GARAGE_PLACE * 2;
        let words: Vec<u32> = (0..8).map(|i| get32(&save.payload, at + 4 * i)).collect();
        assert_eq!(
            words,
            [40, 0, 1 | 1 << 2 | 80298 << 9, 830, 10, 0, 0x3FF, 0]
        );
        // A second time gives nothing.
        let before = save.payload.clone();
        save.receive_black(&disc);
        assert!(save.payload == before);
        // A full garage takes no more.
        save.payload[GARAGE_LIST..end].fill(0);
        let full = save.payload.clone();
        save.receive_black(&disc);
        assert!(save.payload == full);
    }

    #[test]
    fn missing_prizes_are_given_earned_and_not_in_the_garage() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let licenses = [license_b()];
        let (lupo, kusabi, s500) = (PRIZES[0], PRIZES[5], PRIZES[10]);
        for test in &licenses[0].tests {
            save.set_medal(test, Medal::Gold, (2026, 12, 3));
        }
        // A new save: nothing given yet, the game gives the three cars itself.
        assert!(save.missing_prizes(&licenses).is_empty());
        assert_eq!(save.waiting_prizes(&licenses), 3);
        for &p in &[lupo, kusabi, s500] {
            let bit = p.bit();
            save.payload[PRESENTS + bit / 8] |= 1 << (bit % 8);
        }
        // Given; the Kusabi kept, the Lupo sold (its place kept), the S500 gone.
        put_car(&mut save, 0, 11, true);
        put_car(&mut save, 1, 10, false);
        assert_eq!(save.missing_prizes(&licenses), vec![lupo, s500]);
        assert_eq!(save.waiting_prizes(&licenses), 0);
        save.receive_missing(&disc_of(&licenses));
        assert!(save.missing_prizes(&licenses).is_empty());
        assert!(!save.prize_given(lupo) && save.prize_given(kusabi) && !save.prize_given(s500));
        assert_eq!(save.waiting_prizes(&licenses), 2);
        // Only bits 116 and 126 changed in the presents block.
        let (_, again) = reread(&dir, &save);
        let given: Vec<usize> = (0..0x74 * 8)
            .filter(|b| again.payload[PRESENTS + b / 8] & (1 << (b % 8)) != 0)
            .collect();
        assert_eq!(given, vec![kusabi.bit()]);
    }

    #[test]
    fn bronze_earns_only_the_license_car() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let licenses = [license_b()];
        for test in &licenses[0].tests {
            save.set_medal(test, Medal::Bronze, (2026, 12, 3));
        }
        // Every bit set (a save whose cars were all sold): only the Lupo is earned, so only it
        // is missing; silver and gold stay as they are until the medals earn them.
        for p in PRIZES {
            let bit = p.bit();
            save.payload[PRESENTS + bit / 8] |= 1 << (bit % 8);
        }
        assert_eq!(save.missing_prizes(&licenses), vec![PRIZES[0]]);
        save.receive_missing(&disc_of(&licenses));
        assert!(!save.prize_given(PRIZES[0]));
        assert!(PRIZES[1..].iter().all(|&p| save.prize_given(p)));
        // One test without a medal: the license is not got, nothing is earned.
        save.set_medal(&licenses[0].tests[1], Medal::None, (2026, 12, 3));
        assert!(!save.prize_earned(PRIZES[0], &licenses));
        assert_eq!(save.waiting_prizes(&licenses), 0);
    }

    #[test]
    fn the_b_spec_driver_has_the_level_the_game_shows() {
        assert_eq!(Driver::of(&[0; 192]), Driver::default());
        let full = Driver {
            level: 10_000,
            machine: 100,
            course: 100,
            battle: 100,
        };
        assert_eq!(Driver::of(&[u16::MAX.into(); 192]), full);
        // Three made-up drivers written on a card, and what the game's Status page showed for each.
        let shown = [[2623, 23, 25, 21], [5009, 52, 50, 56], [7084, 59, 67, 62]];
        for (k, [level, machine, course, battle]) in (1..).zip(shown) {
            let mut x = 12345 * k;
            let table = std::array::from_fn(|n| {
                x = u32::wrapping_mul(x, 1_103_515_245).wrapping_add(12345);
                let value = match n {
                    120 | 184 => (x >> 12) % (25_000 * k),
                    0..128 => (x >> 16) % (500 * k),
                    _ => (x >> 16) % (400 * k / 3),
                };
                value.min(u16::MAX.into())
            });
            let driver = Driver {
                level,
                machine,
                course,
                battle,
            };
            assert_eq!(Driver::of(&table), driver);
        }
    }

    #[test]
    fn a_car_has_its_best_machine_test() {
        let mut save = Gt4Save::read(&made_up()).unwrap();
        let mut rank = |test: usize, ranking: [(u32, u32); 4]| {
            for n in 0..RANK_ENTRIES {
                let (value, car) = ranking[n.min(3)];
                let at = MACHINE_TESTS + MACHINE_TABLE * test + MACHINE_ENTRY * n;
                put32(&mut save.payload, at, value);
                put32(&mut save.payload, at + 8, car);
            }
        };
        let none = (0, u32::MAX);
        rank(0, [(9_500, 7), (9_750, 7), (10_250, 9), none]);
        let speed = |speed: f32, car| (speed.to_bits(), car);
        rank(
            TOP_SPEED,
            [speed(100., 7), speed(90., 9), speed(80., 7), none],
        );
        assert_eq!(save.machine_test(0), [(7, 9.5, 9_500), (9, 10.25, 10_250)]);
        assert_eq!(
            save.machine_test(TOP_SPEED),
            [(7, 360., 100f32.to_bits()), (9, 324., 90f32.to_bits())]
        );
    }

    #[test]
    fn medals_set_the_record_and_the_ranking() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let b1 = test(5, 0);
        assert_eq!((save.medal(&b1), save.best_time(&b1)), (Medal::None, None));
        save.set_medal(&b1, Medal::Silver, (2026, 12, 2));
        assert_eq!(
            (save.medal(&b1), save.best_time(&b1)),
            (Medal::Silver, Some(62_000))
        );
        save.set_medal(&b1, Medal::Gold, (2026, 12, 2));
        assert_eq!(
            (save.medal(&b1), save.best_time(&b1)),
            (Medal::Gold, Some(60_000))
        );
        // Down to bronze: the gold and silver times go.
        save.set_medal(&b1, Medal::Bronze, (2026, 12, 2));
        assert_eq!(
            (save.medal(&b1), save.best_time(&b1)),
            (Medal::Bronze, Some(65_000))
        );
        assert_eq!(
            save.changes(),
            Changes {
                career: 0x5EED_1234,
                results: vec![(5, 15, 11)],
                ..Changes::default()
            }
        );
        let (dir, again) = reread(&dir, &save);
        assert_eq!(again.changes().results, []);
        assert_eq!(again.medal(&b1), Medal::Bronze);
        let mut save = again;
        save.set_medal(&b1, Medal::None, (2026, 12, 2));
        assert_eq!((save.medal(&b1), save.best_time(&b1)), (Medal::None, None));
        // Only the game data changes; the garage file is not written.
        let files = save.files(&dir).unwrap();
        assert_eq!(
            files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
            [FOLDER]
        );
    }

    #[test]
    fn missions_and_events_change_only_their_units() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let event = Event {
            label: "rh_capri_e_0001".into(),
            races: vec![527, 530],
            championship: None,
            prize: None,
        };
        let at = |unit: usize| RACE_UNITS + 4 * unit;
        // Third in one mission, with points kept above the results; one race of the event won, and seen by the game.
        put32(&mut save.payload, at(676), 0x0025_F223);
        put32(&mut save.payload, at(527), 0x0040_0F02);
        save.read_payload = save.payload.clone();
        assert!(!save.won(675) && !save.won(676) && save.won(527) && !save.event_won(&event));
        assert!(!save.changed());

        save.complete_missions(&[675, 676]);
        save.complete_event(&event);
        assert!(save.won(675) && save.won(676) && save.event_won(&event));
        let unit = |unit: usize| get32(&save.payload, at(unit));
        assert_eq!((unit(675), unit(676)), (0xF003, 0x0025_F003));
        assert_eq!((unit(527), unit(530)), (0x0040_0F02, 0xF002));
        let changed: BTreeSet<usize> = (0..PAYLOAD)
            .filter(|&i| save.payload[i] != save.read_payload[i])
            .map(|i| i & !3)
            .collect();
        assert_eq!(changed, [at(530), at(675), at(676)].into());
        // The Editor tag's record, with the place each had before.
        assert_eq!(
            save.changes().results,
            [(530, 15, 0), (675, 15, 0), (676, 2, 0)]
        );

        // Again changes nothing, and the written save reads back.
        let (_, again) = reread(&dir, &save);
        assert!(again.same_as(&save) && again.event_won(&event));
        let mut twice = again.clone();
        twice.complete_missions(&[675, 676]);
        twice.complete_event(&event);
        assert!(!twice.changed());
    }

    #[test]
    fn a_championship_is_won_by_its_own_record() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let championship = |unit: usize| Event {
            label: "pr_tuning_0500".into(),
            races: (unit + 1..unit + 6).collect(),
            championship: Some(unit),
            prize: None,
        };
        let (new, won) = (championship(55), championship(74));
        // Won by the player on points, second in its last race.
        let unit = |save: &Gt4Save, unit: usize| get32(&save.payload, RACE_UNITS + 4 * unit);
        put32(&mut save.payload, RACE_UNITS + 4 * 74, 0x0F02);
        put32(&mut save.payload, RACE_UNITS + 4 * 79, 0x1F12);
        save.read_payload = save.payload.clone();
        assert!(!save.event_won(&new) && save.event_won(&won));
        save.complete_event(&won);
        assert!(!save.changed());

        // Every race alone is not the title.
        for race in &new.races {
            save.win(*race, KIND_EVENT);
        }
        assert!(!save.event_won(&new));
        save.complete_event(&new);
        assert!(save.event_won(&new));
        assert!((55..61).all(|u| unit(&save, u) == 0xF002));
        assert_eq!(save.changes().results.len(), 6);

        // Its car: to receive, then given as the game leaves it, then sold and to receive again.
        let mut disc = disc_of(&[]);
        disc.halls[1] = vec![Event {
            prize: Some(40),
            ..new
        }];
        assert_eq!((save.missing(&disc).len(), save.waiting(&disc)), (0, 1));
        put32(&mut save.payload, RACE_UNITS + 4 * 55, 0xFF02);
        assert_eq!((save.missing(&disc).len(), save.waiting(&disc)), (1, 0));
        save.receive_missing(&disc);
        assert_eq!((save.missing(&disc).len(), save.waiting(&disc)), (0, 1));
        assert_eq!(unit(&save, 55), 0xF002);
    }

    #[test]
    fn what_was_completed_is_undone_until_it_is_written() {
        let dir = made_up();
        let mut save = Gt4Save::read(&dir).unwrap();
        let event = |races: [usize; 2], championship| Event {
            label: "pr_tuning_0500".into(),
            races: races.into(),
            championship,
            prize: None,
        };
        // The card has a mission and a race won, and a race lost.
        put32(&mut save.payload, RACE_UNITS + 4 * 675, 0x0003);
        put32(&mut save.payload, RACE_UNITS + 4 * 530, 0x1002);
        put32(&mut save.payload, RACE_UNITS + 4 * 531, 0x1332);
        save.read_payload = save.payload.clone();
        let (half, title) = (event([530, 531], None), event([56, 57], Some(55)));
        save.complete_missions(&[675, 676]);
        save.complete_event(&half);
        save.complete_event(&title);
        assert!(save.event_won(&half) && !save.event_won_on_card(&half));
        save.undo_event(&half);
        assert!(!save.event_won(&half) && save.event_won(&title));
        save.undo_event(&title);
        save.undo_missions(&[675, 676]);
        assert!(save.won(675) && !save.won(676) && !save.changed());

        // Once written it is the card's: undoing leaves it won.
        save.complete_event(&title);
        let (_, mut written) = reread(&dir, &save);
        written.undo_event(&title);
        assert!(written.event_won(&title) && !written.changed());
    }

    #[test]
    fn refuses_a_damaged_save_or_another_garage() {
        let mut dir = made_up();
        dir.files[1].data[0x2000] ^= 1;
        assert!(Gt4Save::read(&dir).is_err());
        // The garage header has no CRC: another game's garage is told by its key.
        let mut dir = made_up();
        let mut header = [0u8; 0x40];
        put32(&mut header, 0x30, 1);
        put32(&mut header, 0x38, 0x5EED_1235);
        codec::encode_header(&mut header, 0x5EED_1235, Product::Console);
        dir.files[0].data[..0x40].copy_from_slice(&header);
        assert!(Gt4Save::read(&dir).is_err());
    }

    /// Reads the player's card when `GT4_CARD` names a copy of it (`cargo test -- --ignored`):
    /// the save reads, and written again unchanged it is the same bytes.
    #[test]
    #[ignore]
    fn reads_a_card_made_by_the_game() {
        let path = std::env::var("GT4_CARD").expect("GT4_CARD");
        let card = std::fs::read(path).unwrap();
        let dirs = crate::memcard::saves_in(&card).unwrap();
        let dir = dirs.iter().find(|d| d.name == FOLDER).expect("no GT4 save");
        let save = Gt4Save::read(dir).unwrap();
        eprintln!(
            "{} credits {} day {:?} ({} days), products {:?}/{:?}",
            save.name(),
            save.credits(),
            save.date(),
            save.days(),
            save.data_how,
            save.header_how
        );
        // Written again as it was read: the same files.
        let data = file(dir, FOLDER).unwrap();
        let mut payload = save.payload.clone();
        let crc = codec::crc32(&payload[0x10..PAYLOAD]);
        put32(&mut payload, 8, crc);
        assert_eq!(
            codec::scramble(&payload[..PAYLOAD], 0, save.random, save.data_how),
            data
        );
        let mut header = save.header;
        codec::encode_header(&mut header, save.key, save.header_how);
        assert_eq!(&header[..], &file(dir, GARAGE).unwrap()[..0x40]);
        if let Ok(iso) = std::env::var("GT4_ISO") {
            for license in disc::read(std::path::Path::new(&iso)).unwrap().licenses {
                let medals: Vec<String> = license
                    .tests
                    .iter()
                    .map(|t| {
                        format!(
                            "{:?}{}",
                            save.medal(t),
                            save.best_time(t)
                                .map(|ms| format!(" {ms}"))
                                .unwrap_or_default()
                        )
                    })
                    .collect();
                eprintln!("{}: {}", license.category, medals.join(", "));
            }
        }
    }
}
