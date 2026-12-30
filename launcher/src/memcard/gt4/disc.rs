//! The license tests, the missions and the events as the player's disc defines them (#227, #380):
//! each one's place among the save's race record units and the tests' gold, silver and bronze times, read from the
//! `RACE` table of the car database in `GT4.VOL`; and the ids of all their prize cars in its car table (#249).
//! Nothing of the disc is kept in this repository: the launcher reads it from the player's ISO when the save editor
//! opens.
//!
//! The volume is read by `prep::vol`; the `GTDB` / `GTID` layouts follow GT4 Revisited's
//! `docs/FORMATS.md` and `docs/formats/database.md` (MIT, see `codec.rs`).

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use prep::i18n::t;
use prep::iso::Image;
use prep::tr;
use prep::vol::Volume;

use super::halls::{self, HALLS, Hall, MAKERS};

/// The license categories the save editor offers, as the program names their tests' labels, with
/// the number of tests each has.
pub const CATEGORIES: [(&str, usize); 6] = [
    ("l0b", 16),
    ("l0a", 16),
    ("lib", 16),
    ("lia", 16),
    ("l0s", 16),
    ("l0c", 5),
];

/// The driving missions, `l0m0001` on.
pub const MISSIONS: usize = 34;

/// A set of missions, by the first and the last number, and the car the game gives for first place in all of them: its
/// name in the game and its label in the car table.
pub struct MissionSet {
    pub first: usize,
    pub last: usize,
    pub car: &'static str,
    label: &'static str,
}

impl MissionSet {
    const fn new(first: usize, last: usize, car: &'static str, label: &'static str) -> Self {
        Self {
            first,
            last,
            car,
            label,
        }
    }
}

/// The five sets, in the order of their presents.
pub const MISSION_SETS: [MissionSet; 5] = [
    MissionSet::new(1, 10, "DMC DeLorean S2 '04", "dmc12_stage2_04"),
    MissionSet::new(11, 20, "Jay Leno Tank Car '03", "tank_car_03"),
    MissionSet::new(21, 24, "Pagani Zonda LM Race Car '01", "zonda_race_00"),
    MissionSet::new(25, 29, "Toyota 7 Race Car '70", "toyota7_70"),
    MissionSet::new(30, 34, "Nissan R89C Race Car '89", "r89c_89"),
];

/// The Special Condition events, in the order of the game's hall, each with its prize car's label a level. An event has
/// a label a level too: `rh_capri_e_0001`.
const SPECIAL: [(&str, [&str; 3]); 11] = [
    (
        "assisi",
        [
            "cien_dmv_02",
            "delta_hf_integrale_wrc_92",
            "delta_s4_wrc_85",
        ],
    ),
    (
        "capri",
        ["rsc_tmv_lm_01", "impreza_wrc_prot_01", "rs200_rally_85"],
    ),
    (
        "grandcanyon",
        ["rs200_84", "cz3_tar_wrc_01", "starion_4wd_gpb_84"],
    ),
    (
        "icerace",
        [
            "rsc_tmv_01",
            "lancer_evo4_wrc_97",
            "bluebird_1600sss_rally_69",
        ],
    ),
    (
        "nursnow",
        ["infiniti_fx45_dmv_02", "impreza_wrc_01", "stratos_wrc_77"],
    ),
    (
        "paris_rally",
        [
            "a310_1600ve_73",
            "_5_maxi_turbo_rally_85",
            "_205_t16_wrc_ev2_86",
        ],
    ),
    (
        "smtsouth",
        ["cz3_tar_tmv_01", "celica_wrc_95", "_240rs_gpb_rally_85"],
    ),
    (
        "tahiti_maze",
        ["_5_turbo_80", "escort_wrc_98", "pajero_parisdakar_rally_85"],
    ),
    (
        "tsukuba_wet",
        [
            "rx8_concept_01",
            "mazda6_tmv_n1_01",
            "ford_gt_concept_dmv_02",
        ],
    ),
    (
        "yosemite_dirt",
        [
            "land_range_stormer_04",
            "impreza_wrc_99",
            "escudo_pikespeak_98",
        ],
    ),
    (
        "yosemite_dirt_short",
        ["hcd6_concept_01", "celica_st185_wrc_95", "pajero_evo_sp_03"],
    ),
];

/// The levels of a Special Condition event, as its labels name them: Easy, Normal and Hard.
const LEVELS: [&str; 3] = ["e", "n", "h"];

/// The save keeps 768 race record units; a unit is the race's place among the `RACE` table's ids.
pub const RACE_UNITS: usize = 768;

#[derive(Clone, Debug, PartialEq)]
pub struct LicenseTest {
    /// `l0b0001`.
    pub label: String,
    /// The race record unit (payload 0x13AC0 + 4 x unit).
    pub unit: usize,
    /// The license ranking (payload 0x26BA0 + 0x1F8 x ranking).
    pub ranking: usize,
    /// Gold, silver and bronze limits in ms; 0 when the test has none (a coffee break).
    pub limits: [u32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct License {
    /// `l0b`.
    pub category: &'static str,
    pub tests: Vec<LicenseTest>,
    /// The prize cars' ids in the disc's car table (the low word of a car's code in the save),
    /// for the license got, silver and gold in all its tests; `None` for a coffee break or a car
    /// the table does not name.
    pub prizes: [Option<u32>; 3],
}

/// An event: the race record units of its races and, for a championship, its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// `rh_capri_e_0001`, the label of its first race, or the one its races count from: `am_sunday_0000`.
    pub label: String,
    pub races: Vec<usize>,
    /// A championship's own unit: first place there wins it, whatever its races say.
    pub championship: Option<usize>,
    /// Its prize car's id in the disc's car table; `None` when the table does not name it.
    pub prize: Option<u32>,
}

/// What the save editor needs of the player's disc.
#[derive(Clone, Debug, PartialEq)]
pub struct Disc {
    /// The license tests, by category.
    pub licenses: Vec<License>,
    /// The missions' race record units, the first one's first.
    pub missions: Vec<usize>,
    /// The prize cars' ids of [`MISSION_SETS`]; `None` when the car table does not name one.
    pub mission_prizes: [Option<u32>; 5],
    /// The ids of the cars of [`super::COMPLETION_PRIZES`] and of [`super::BLACK_CARS`].
    pub completion_prizes: [Option<u32>; 3],
    pub black_cars: [Option<u32>; 4],
    /// The Special Condition events on Easy, Normal and Hard.
    pub special: [Vec<Event>; 3],
    /// The events of [`HALLS`], in the same order.
    pub halls: [Vec<Event>; HALLS.len()],
    /// The makers' events, as [`MAKERS`] has them.
    pub makers: [Vec<Event>; MAKERS.len()],
}

impl Disc {
    /// Every event: the Special Condition ones, the halls' and the makers'.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        let lists = self.special.iter().chain(&self.halls).chain(&self.makers);
        lists.flatten()
    }

    /// The race record units that Home's "Complete" counts: every race, each championship's own and the missions. The
    /// licenses are out.
    pub fn completion(&self) -> BTreeSet<usize> {
        let events = self
            .events()
            .flat_map(|e| e.races.iter().chain(&e.championship));
        events.chain(&self.missions).copied().collect()
    }
}

/// The license tests, the missions and the events of the disc at `iso`.
pub fn read(iso: &Path) -> Result<Disc, String> {
    let fail = |error: String| tr!("disco: {}", "disc: {}", error);
    let image = Image::open(iso).map_err(|e| fail(e.to_string()))?;
    let volume = Volume::open(&image).map_err(|e| fail(e.to_string()))?;
    let find = |name: &str| {
        volume
            .files()
            .iter()
            .find(|f| f.path.starts_with("specdb/") && f.path.ends_with(name))
            .ok_or_else(|| fail(tr!("sem {}", "no {}", name)))
    };
    let read = |file| volume.read(file).map_err(|e| fail(e.to_string()));
    let table = read(find("/RACE.dbt")?)?;
    let labels = read(find("/RACE.idi")?)?;
    let mut disc = from_tables(&table, &labels, "us").map_err(fail)?;
    let cars = parse_labels(&read(find("/GENERIC_CAR.idi")?)?).map_err(fail)?;
    prize_ids(&mut disc, &cars);
    Ok(disc)
}

/// Every label of a table of the disc at `iso` (`RACE`, `GENERIC_CAR`).
#[cfg(test)]
pub fn labels(iso: &Path, table: &str) -> Result<Vec<String>, String> {
    let image = Image::open(iso).map_err(|e| e.to_string())?;
    let volume = Volume::open(&image).map_err(|e| e.to_string())?;
    let name = format!("/{table}.idi");
    let file = volume
        .files()
        .iter()
        .find(|f| f.path.starts_with("specdb/") && f.path.ends_with(&name))
        .ok_or("no such table")?;
    let labels = parse_labels(&volume.read(file).map_err(|e| e.to_string())?)?;
    Ok(labels.into_iter().map(|l| l.0).collect())
}

/// Fills the prize cars' ids from the car table's labels.
fn prize_ids(disc: &mut Disc, cars: &[(String, u32)]) {
    let id = |label: &str| cars.iter().find(|car| car.0 == label).map(|car| car.1);
    for prize in super::PRIZES {
        let category = CATEGORIES[prize.license].0;
        let Some(license) = disc.licenses.iter_mut().find(|l| l.category == category) else {
            continue;
        };
        license.prizes[prize.earned as usize] = id(prize.label);
    }
    disc.mission_prizes = MISSION_SETS.map(|set| id(set.label));
    disc.completion_prizes = super::COMPLETION_PRIZES.map(|prize| id(prize.label));
    disc.black_cars = super::BLACK_CARS.map(|car| id(car.label));
    for (level, events) in disc.special.iter_mut().enumerate() {
        for (event, (_, labels)) in events.iter_mut().zip(SPECIAL) {
            event.prize = id(labels[level]);
        }
    }
    let halls = disc.halls.iter_mut().zip(&HALLS);
    for (events, hall) in halls.chain(disc.makers.iter_mut().zip(&MAKERS)) {
        for (event, listed) in events.iter_mut().zip(hall.events) {
            event.prize = id(listed.prize);
        }
    }
}

/// The `RACE` table with its labels.
struct Races<'a> {
    table: Table<'a>,
    labels: HashMap<String, u32>,
    region: &'a str,
}

impl Races<'_> {
    /// The race record unit of `label`: its row's place in the table.
    fn unit(&self, label: &str) -> Option<usize> {
        let unit = self.table.ids.binary_search(self.labels.get(label)?).ok()?;
        (unit < RACE_UNITS).then_some(unit)
    }

    /// A license test's or a mission's unit, by the program's lookup (0x430D20): the label as it is, under the
    /// region, then under "jp".
    fn unit_here(&self, label: &str) -> Option<usize> {
        self.unit(label)
            .or_else(|| self.unit(&format!("{}{label}", self.region)))
            .or_else(|| self.unit(&format!("jp{label}")))
    }

    /// The event of `label`: its races are the label with its last two digits from 01 on, the rule of the game's
    /// scripts. A championship without its own unit is no event.
    fn event(&self, label: String) -> Option<Event> {
        let base = &label[..label.len() - 2];
        let races: Vec<usize> = (1..99)
            .map_while(|n| self.unit(&format!("{base}{n:02}")))
            .collect();
        let championship = match halls::championship(&label) {
            true => Some(self.unit(&label)?),
            false => None,
        };
        (!races.is_empty()).then_some(Event {
            label,
            races,
            championship,
            prize: None,
        })
    }
}

/// What the editor needs from the `RACE` table and its labels; `region` is the program's ("us").
fn from_tables(table: &[u8], labels: &[u8], region: &str) -> Result<Disc, String> {
    let races = Races {
        table: Table::parse(table)?,
        labels: parse_labels(labels)?.into_iter().collect(),
        region,
    };
    let mut licenses = Vec::new();
    for (index, (category, count)) in CATEGORIES.iter().enumerate() {
        let mut tests = Vec::new();
        for n in 1..=*count {
            let label = format!("{category}{n:04}");
            let Some(unit) = races.unit_here(&label) else {
                continue;
            };
            let row = races.table.row(unit)?;
            // +0x1A, +0x1C, +0x1E the milliseconds; +0x76 .. +0x7B the minutes and seconds.
            let limits = std::array::from_fn(|m| {
                let ms = u16::from_le_bytes([row[0x1A + 2 * m], row[0x1B + 2 * m]]) as u32;
                row[0x76 + 2 * m] as u32 * 60_000 + row[0x77 + 2 * m] as u32 * 1_000 + ms
            });
            tests.push(LicenseTest {
                ranking: ranking(index, n),
                label,
                unit,
                limits,
            });
        }
        if !tests.is_empty() {
            licenses.push(License {
                category,
                tests,
                prizes: [None; 3],
            });
        }
    }
    if licenses.is_empty() {
        return Err(t(
            "nenhum teste de licença na tabela RACE",
            "no license test in the RACE table",
        )
        .into());
    }
    // All or nothing: a set short of a mission, or a level short of an event, would show as completed when it is not.
    let missing = |what: &str| {
        tr!(
            "{} não está na tabela RACE",
            "{} is not in the RACE table",
            what
        )
    };
    let mission = |n| {
        let label = format!("l0m{n:04}");
        races.unit_here(&label).ok_or_else(|| missing(&label))
    };
    let missions = (1..=MISSIONS).map(mission).collect::<Result<_, _>>()?;
    let mut special: [Vec<Event>; 3] = Default::default();
    for (events, level) in special.iter_mut().zip(LEVELS) {
        for (name, _) in SPECIAL {
            let label = format!("rh_{name}_{level}_0001");
            events.push(races.event(label.clone()).ok_or_else(|| missing(&label))?);
        }
    }
    let list = |halls: &[Hall; 7]| -> Result<[Vec<Event>; 7], String> {
        let mut lists: [Vec<Event>; 7] = Default::default();
        for (events, hall) in lists.iter_mut().zip(halls) {
            for listed in hall.events {
                let event = races.event(listed.label.to_string());
                events.push(event.ok_or_else(|| missing(listed.label))?);
            }
        }
        Ok(lists)
    };
    let (halls, makers) = (list(&HALLS)?, list(&MAKERS)?);
    Ok(Disc {
        licenses,
        missions,
        mission_prizes: [None; 5],
        completion_prizes: [None; 3],
        black_cars: [None; 4],
        special,
        halls,
        makers,
    })
}

/// A test's license ranking (0x4323D0): 16 a category for B, A, IB, IA and S, then the coffee
/// breaks from 80.
fn ranking(category: usize, n: usize) -> usize {
    if category < 5 {
        category * 16 + n - 1
    } else {
        79 + n
    }
}

pub(super) fn le32(d: &[u8], at: usize) -> Result<u32, String> {
    d.get(at..at + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| "short read".to_string())
}

pub(super) fn le16(d: &[u8], at: usize) -> Result<u16, String> {
    d.get(at..at + 2)
        .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| "short read".to_string())
}

/// A `GTDB` table: `{u32 id, u32 offset}[rows]` by id, a dictionary of codes, up to 64 plain rows,
/// then each row packed as codes read from the low bit of each byte.
pub(super) struct Table<'a> {
    data: &'a [u8],
    pub(super) ids: Vec<u32>,
    offsets: Vec<u32>,
    row_size: usize,
    prefix: &'a [u8],
    long_codes: Vec<(u32, u8, u32)>,
    plain: &'a [u8],
    plain_rows: usize,
    stream: usize,
}

impl<'a> Table<'a> {
    pub(super) fn parse(d: &'a [u8]) -> Result<Self, String> {
        if !d.starts_with(b"GTDB") {
            return Err("RACE.dbt: not a GTDB table".into());
        }
        let rows = le32(d, 8)? as usize;
        let row_size = le32(d, 12)? as usize;
        if row_size == 0 || row_size > 0x10000 || rows * 8 > d.len() {
            return Err("RACE.dbt: bad header".into());
        }
        let ids = (0..rows)
            .map(|r| le32(d, 0x10 + 8 * r))
            .collect::<Result<Vec<_>, _>>()?;
        let offsets = (0..rows)
            .map(|r| le32(d, 0x14 + 8 * r))
            .collect::<Result<Vec<_>, _>>()?;
        let o = 0x10 + 8 * rows;
        let dict_size = le32(d, o)? as usize;
        let codes = le32(d, o + 4)? as usize;
        let prefix = d
            .get(o + 8..o + 8 + 512)
            .ok_or("RACE.dbt: short dictionary")?;
        let mut long_codes = Vec::new();
        for i in 0..codes {
            let c = o + 8 + 512 + 8 * i;
            let bits = *d.get(c).ok_or("RACE.dbt: short dictionary")?;
            if bits > 8 {
                long_codes.push((bits as u32, d[c + 1], le32(d, c + 4)?));
            }
        }
        let plain_at = o + dict_size;
        let plain_size = le32(d, plain_at)? as usize;
        let plain_rows = le32(d, plain_at + 4)? as usize;
        if plain_size < 8
            || plain_rows * row_size > plain_size - 8
            || plain_at + plain_size > d.len()
        {
            return Err("RACE.dbt: bad plain rows".into());
        }
        if !ids.is_sorted() {
            return Err("RACE.dbt: rows not in id order".into());
        }
        Ok(Self {
            data: d,
            ids,
            offsets,
            row_size,
            prefix,
            long_codes,
            plain: &d[plain_at + 8..plain_at + 8 + plain_rows * row_size],
            plain_rows,
            stream: plain_at + plain_size,
        })
    }

    /// The row of `id`, when the table has it.
    pub(super) fn by_id(&self, id: u32) -> Result<Option<Vec<u8>>, String> {
        match self.ids.binary_search(&id) {
            Ok(index) => self.row(index).map(Some),
            Err(_) => Ok(None),
        }
    }

    pub(super) fn row(&self, index: usize) -> Result<Vec<u8>, String> {
        let bad = || "RACE.dbt: bad row".to_string();
        let start = self.stream + self.offsets[index] as usize;
        let mut pos = (start + 1) * 8;
        let peek = |pos: usize, n: usize| {
            (0..n).fold(0u32, |v, i| {
                let p = pos + i;
                let bit = self.data.get(p / 8).map_or(0, |b| (b >> (p & 7)) & 1);
                v | (bit as u32) << i
            })
        };
        let mut code = || -> Result<u8, String> {
            let next = peek(pos, 8) as usize;
            let bits = self.prefix[next * 2 + 1];
            if bits != 0 {
                pos += bits as usize;
                return Ok(self.prefix[next * 2]);
            }
            let v = peek(pos, 24);
            for &(bits, byte, code) in &self.long_codes {
                if v & ((1 << bits) - 1) == code {
                    pos += bits as usize;
                    return Ok(byte);
                }
            }
            Err(bad())
        };
        let head = code()?;
        let (kind, base) = (head >> 6, (head & 63) as usize);
        let mut out = vec![0u8; self.row_size];
        if kind != 1 {
            if base >= self.plain_rows {
                return Err(bad());
            }
            out.copy_from_slice(&self.plain[base * self.row_size..(base + 1) * self.row_size]);
        }
        match kind {
            0 => {}
            1 => {
                for byte in &mut out {
                    *byte = code()?;
                }
            }
            2 => {
                let mask = (0..self.row_size.div_ceil(8))
                    .map(|_| code())
                    .collect::<Result<Vec<_>, _>>()?;
                for (k, byte) in out.iter_mut().enumerate() {
                    if mask[k / 8] >> (k & 7) & 1 != 0 {
                        *byte = code()?;
                    }
                }
            }
            _ => return Err(bad()),
        }
        Ok(out)
    }
}

/// A `GTID` label list: `"GTID", u32 count, u32 0, u32 table`, `{u32 label offset, u32 row id}`,
/// then the labels, each `u16 length` and its bytes (the terminator counted).
pub(super) fn parse_labels(d: &[u8]) -> Result<Vec<(String, u32)>, String> {
    if !d.starts_with(b"GTID") {
        return Err("not a GTID label list".into());
    }
    let n = le32(d, 4)? as usize;
    let base = 0x10 + 8 * n;
    (0..n)
        .map(|i| {
            let at = base + le32(d, 0x10 + 8 * i)? as usize;
            let len = le16(d, at)? as usize;
            let bytes = d
                .get(at + 2..at + 2 + len)
                .ok_or("GTID label out of range")?;
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            Ok((
                String::from_utf8_lossy(&bytes[..end]).into_owned(),
                le32(d, 0x14 + 8 * i)?,
            ))
        })
        .collect()
}

/// The rows of the driving missions' cars, as the game's list has them.
#[cfg(test)]
pub fn mission_prizes() -> Vec<String> {
    let row = |set: &MissionSet| format!("{{{}, {}, \"{}\"}},", set.first, set.last, set.label);
    MISSION_SETS.iter().map(row).collect()
}

/// The rows of the Special Condition events' cars, as the game's list has them.
#[cfg(test)]
pub fn special_prizes() -> Vec<String> {
    let rows = |(level, name): (usize, &&str)| {
        let row = |(event, cars): &(&str, [&str; 3])| {
            format!("{{\"rh_{event}_{name}_0001\", \"{}\"}},", cars[level])
        };
        SPECIAL.iter().map(row).collect::<Vec<_>>()
    };
    LEVELS.iter().enumerate().flat_map(rows).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the player's disc when `GT4_ISO` names it (`cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn reads_the_tests_missions_and_events_from_the_disc() {
        let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
        let disc = read(Path::new(&iso)).unwrap();
        // What Home's "Complete" is out of, in the game's own script.
        assert_eq!(disc.completion().len(), 589);
        let Disc {
            licenses,
            missions,
            mission_prizes,
            completion_prizes,
            black_cars,
            special,
            halls,
            makers,
        } = disc;
        for license in &licenses {
            for test in &license.tests {
                eprintln!(
                    "{} unit {} ranking {} {:?}",
                    test.label, test.unit, test.ranking, test.limits
                );
            }
        }
        eprintln!("missions {missions:?}");
        for event in special.iter().flatten() {
            eprintln!("{} units {:?}", event.label, event.races);
        }
        for event in halls.iter().chain(&makers).flatten() {
            let Event {
                label,
                races,
                championship,
                ..
            } = event;
            eprintln!("{label} units {races:?} championship {championship:?}");
        }
        assert_eq!(missions, (675..709).collect::<Vec<_>>());
        // Two races an event, one in Tsukuba Wet; no race in two events.
        assert!(special.iter().flatten().all(|event| {
            event.races.len() == 2 - event.label.contains("tsukuba_wet") as usize
        }));
        let units: BTreeSet<_> = special.iter().flatten().flat_map(|e| &e.races).collect();
        assert_eq!(units.len(), 3 * 21);
        assert_eq!(licenses.len(), 6);
        // Every prize car is in the car table.
        assert!(mission_prizes.iter().all(Option::is_some));
        assert!(completion_prizes.iter().all(Option::is_some));
        assert!(black_cars.iter().all(Option::is_some));
        let events = special.iter().chain(&halls).chain(&makers).flatten();
        assert!(events.clone().all(|event| event.prize.is_some()));
        assert_eq!(events.count(), 143);
        assert!(
            licenses[..5]
                .iter()
                .all(|l| l.prizes.iter().all(Option::is_some))
        );
        assert!(
            licenses
                .iter()
                .all(|l| l.tests.iter().all(|t| t.limits[0] <= t.limits[1]))
        );
    }
}
