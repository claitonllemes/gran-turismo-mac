//! The game's cars as the player's disc has them, for the Career page (#427, #429, #430): their names, makers, years and prices, the
//! dealers' list, the hundred weeks of the used car lots, and what each event asks of a car. Nothing of the disc is kept in
//! this repository: it is read from the player's ISO when the page opens.
//!
//! - `GENERIC_CAR`, 24 bytes a car: u32 its row in `DEFAULT_PARTS`, u32 + 0x08 the price (0 is "Not for sale"), u16 + 0x0C the
//!   year, u8 + 0x0E the country, u8 + 0x0F the maker, u8 + 0x11 the kind (100 more when the power is not shown), and bit 4 of
//!   u8 + 0x12 for an open car.
//! - `CAR_NAME_american`: u32 + 0x00 the full name, a place in the strings of `american_StrDB.sdb`: `GTST`, u32 count, then from
//!   0x10 the offsets and the strings, each after a u16 with its length.
//! - `DEFAULT_PARTS`: pairs of u32 (row, table); in the row of `DRIVETRAIN` (table 0x0A) u8 + 0x10 is the drivetrain, and in the
//!   one of `CHASSIS` (table 6) u16 + 0x00 is the length in mm. In the one of `ENGINE` (table 0x0C) is the torque curve as
//!   the car leaves the factory: u8 + 0x54 the points, u8 + 0x55 on their rpm / 100, u16 + 0x1E on their torque in
//!   kgfm x 100. Its peak power is the one the game shows for a car with no parts.
//! - The lists are compiled scripts: `projects/gtmode/US_carlist.adc`, a list a maker, and `usedcar/US_usedNNNN.adc`, a week each,
//!   the three lots' lists of cars. They are lists of the cars' labels, so only the few instructions that make a list are read.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use prep::iso::Image;
use prep::tr;
use prep::vol::Volume;

use super::Owned;
use super::disc::{Table, le16, le32, parse_labels};

/// The used car lots change every week and start again after these.
pub const WEEKS: usize = 100;
/// The three lots, by the years of their cars.
pub const LOTS: usize = 3;
const CHASSIS: u32 = 6;
const DRIVETRAIN: u32 = 0x0A;
const ENGINE: u32 = 0x0C;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    Fr,
    Ff,
    Awd,
    Mr,
    Rr,
}

impl Drive {
    pub fn name(self) -> &'static str {
        match self {
            Drive::Fr => "FR",
            Drive::Ff => "FF",
            Drive::Awd => "4WD",
            Drive::Mr => "MR",
            Drive::Rr => "RR",
        }
    }

    /// Of a `DRIVETRAIN` row, which counts from 0; an event's rule counts from 1.
    fn of(code: u8) -> Option<Drive> {
        [Drive::Fr, Drive::Ff, Drive::Awd, Drive::Mr, Drive::Rr]
            .get(code as usize)
            .copied()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Car {
    pub id: u32,
    pub name: String,
    pub maker: &'static str,
    pub year: u16,
    /// 0 when it has none.
    pub price: u32,
    pub country: u8,
    pub drive: Option<Drive>,
    /// 0 a road car, 1 a race car, 2 a tuned one, 3 a concept.
    pub kind: u8,
    pub open: bool,
    /// In mm.
    pub length: u16,
    /// In the dealers' list, for sale or only shown.
    pub dealer: bool,
    /// The factory engine's torque curve: rpm and kgfm.
    pub engine: Vec<(f32, f32)>,
}

/// What an event asks of a car and of the player; what is not asked is `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    /// The license, from 1 (B).
    pub license: Option<u8>,
    pub years: (Option<u16>, Option<u16>),
    pub drive: Option<Drive>,
    /// 1 without a turbo, 2 turbo, 3 supercharger.
    pub aspiration: Option<u8>,
    /// 1 a road car, 2 a race car, 3 an open one.
    pub kind: Option<u8>,
    /// Least power, in PS.
    pub power: Option<u32>,
    /// Most weight, in kg.
    pub weight: Option<u32>,
    /// The most length, in mm.
    pub length: Option<u16>,
    /// 1 Japan, 2 United States, 3 United Kingdom, 4 Italy, 5 France, 6 Germany, 7 Europe.
    pub country: Option<u8>,
    /// The only cars allowed.
    pub cars: Option<HashSet<u32>>,
    /// The laps of the first race; 0 against the clock.
    pub laps: u8,
}

impl Rules {
    /// The rules of a single race or a championship with the launcher's classic events up to 1979 (#423), as
    /// `gt4/event_rules.cpp` changes them in the race of this `RACE` id.
    pub fn classics_to_1979(&mut self, race: u32) {
        let classic = matches!(race, 2862..=2867 | 3004..=3009);
        if classic && self.years.1 == Some(1970) {
            self.years.1 = Some(1979);
        }
    }

    /// Takes off the rules about the car; the license and the laps stay.
    pub fn any_car(&mut self) {
        *self = Rules {
            license: self.license,
            laps: self.laps,
            ..Rules::default()
        };
    }

    /// Whether a car of the garage passes every rule this can check: its model's, the power and the weight.
    /// Not the engine's: the save's list does not say what is fitted, and its power may be old.
    pub fn takes(&self, car: &Car, owned: &Owned) -> bool {
        self.takes_model(car)
            && self.power.is_none_or(|ps| owned.power >= ps as f32)
            && self.weight.is_none_or(|kg| owned.weight <= kg)
    }

    /// Whether a model passes the rules on the list of cars, the year, the drivetrain, the country, the kind and the length.
    pub fn takes_model(&self, car: &Car) -> bool {
        self.cars.as_ref().is_none_or(|cars| cars.contains(&car.id))
            && self.years.0.is_none_or(|year| car.year >= year)
            && self.years.1.is_none_or(|year| car.year <= year)
            && self.drive.is_none_or(|drive| car.drive == Some(drive))
            && self.country.is_none_or(|c| from_country(car.country, c))
            && self.length.is_none_or(|most| car.length <= most)
            && self.kind.is_none_or(|kind| match kind {
                1 => car.kind == 0,
                2 => car.kind == 1,
                _ => car.open,
            })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    /// By name, inside each maker by name too.
    pub cars: Vec<Car>,
    /// The cars of the lots in each week.
    pub weeks: Vec<[Vec<u32>; LOTS]>,
    /// By the race's place in the `RACE` table, its unit in the save.
    pub rules: Vec<Rules>,
    /// The `RACE` ids, in order: a race's place among them is its unit.
    races: Vec<u32>,
}

impl World {
    /// Only the races' ids, in order.
    #[cfg(test)]
    pub fn of_races(races: Vec<u32>) -> Self {
        Self {
            races,
            ..Self::default()
        }
    }

    pub fn car(&self, id: u32) -> Option<&Car> {
        self.cars.iter().find(|car| car.id == id)
    }

    /// The `RACE` id of the race of a unit.
    pub fn race_id(&self, unit: usize) -> Option<u32> {
        self.races.get(unit).copied()
    }

    /// The unit of the race the diary names by its id.
    pub fn unit(&self, race: u32) -> Option<usize> {
        self.races.binary_search(&race).ok()
    }

    /// The first day from `day` (1 the first one) that a used car lot has the car, and the lot.
    pub fn next_used(&self, id: u32, day: u32) -> Option<(u32, usize)> {
        let week = day.saturating_sub(1) / 7;
        (week..week + WEEKS as u32).find_map(|week| {
            let lots = self.weeks.get(week as usize % WEEKS)?;
            let lot = lots.iter().position(|cars| cars.contains(&id))?;
            Some(((week * 7 + 1).max(day), lot))
        })
    }
}

/// Whether a car of country `car` passes an event's rule, which counts the countries in another order; 7 is Europe.
fn from_country(car: u8, rule: u8) -> bool {
    match rule {
        1 => car == 2,
        2 => car == 3,
        3 => car == 4,
        4 => car == 7,
        5 => car == 6,
        6 => car == 5,
        // With Belgium, the Netherlands, Sweden and Spain, of a car each or two.
        _ => (4..=7).contains(&car) || (10..=13).contains(&car),
    }
}

/// A maker's name by its number on the disc.
fn maker(id: u8) -> &'static str {
    match id {
        2 => "Acura",
        3 => "Alfa Romeo",
        4 => "Aston Martin",
        5 => "Audi",
        6 => "BMW",
        7 => "Chevrolet",
        8 => "Chrysler",
        9 => "Citroen",
        10 => "Daihatsu",
        11 => "Dodge",
        12 => "Fiat",
        13 | 78 => "Ford",
        14 => "Gillet",
        15 => "Honda",
        16 => "Hyundai",
        17 => "Jaguar",
        18 => "Lancia",
        19 => "Lister",
        20 => "Lotus",
        22 => "Mazda",
        23 => "Mercedes-Benz",
        24 => "MG",
        25 => "Mitsubishi",
        26 => "Nissan",
        27 => "Opel",
        28 => "Pagani",
        29 => "Panoz",
        30 => "Peugeot",
        31 => "Polyphony Digital",
        32 => "Renault",
        33 => "RUF",
        34 => "Shelby",
        35 => "Subaru",
        36 => "Suzuki",
        38 => "Tommy kaira",
        39 => "Toyota",
        40 => "TVR",
        42 => "Volkswagen",
        43 => "ASL",
        44 => "DOME",
        45 => "Infiniti",
        46 => "Lexus",
        47 => "MINI",
        48 => "Pontiac",
        49 => "Spyker",
        50 => "Cadillac",
        51 => "Plymouth",
        52 => "Isuzu",
        53 => "Autobianchi",
        54 => "Ginetta",
        55 => "Saleen",
        57 => "Jay Leno",
        58 => "Buick",
        59 => "Callaway",
        60 => "DMC",
        61 => "Eagle",
        62 => "Mercury",
        63 => "Triumph",
        64 => "Volvo",
        65 => "Hommell",
        66 => "Jensen",
        67 => "Marcos",
        68 => "Scion",
        69 => "Cizeta",
        70 => "FPV",
        71 => "Caterham",
        72 => "AC Cars",
        73 => "Bentley",
        74 => "Seat",
        75 => "Land Rover",
        76 => "Holden",
        77 => "Nike",
        79 => "Chaparral",
        81 => "Proto Motors",
        _ => "",
    }
}

/// Reads the disc at `iso`.
pub fn read(iso: &Path) -> Result<World, String> {
    let fail = |error: String| tr!("disco: {}", "disc: {}", error);
    let image = Image::open(iso).map_err(|e| fail(e.to_string()))?;
    let volume = Volume::open(&image).map_err(|e| fail(e.to_string()))?;
    let get = |folder: &str, name: &str| {
        let wanted = |f: &&prep::vol::File| f.path.starts_with(folder) && f.path.ends_with(name);
        let file = volume.files().iter().find(wanted);
        let file = file.ok_or_else(|| fail(tr!("sem {}", "no {}", name)))?;
        volume.read(file).map_err(|e| fail(e.to_string()))
    };
    let table = |name: &str| get("specdb/", &format!("/{name}.dbt"));
    let labels = |name: &str| parse_labels(&get("specdb/", &format!("/{name}.idi"))?).map_err(fail);
    let ids: HashMap<String, u32> = labels("GENERIC_CAR")?.into_iter().collect();
    let names = labels("CAR_NAME_american")?;
    let mut cars = cars(
        &ids,
        &names,
        [
            &table("GENERIC_CAR")?,
            &table("CAR_NAME_american")?,
            &table("DEFAULT_PARTS")?,
            &table("DRIVETRAIN")?,
            &table("CHASSIS")?,
            &table("ENGINE")?,
        ],
        &strings(&get("specdb/", "/american_StrDB.sdb")?).map_err(fail)?,
    )
    .map_err(fail)?;
    let known = |labels: Vec<String>| -> Vec<u32> {
        labels.iter().filter_map(|l| ids.get(l).copied()).collect()
    };
    let shown = lists(&get("projects/gtmode/", "US_carlist.adc")?).map_err(fail)?;
    let shown = shown.into_iter().filter(|l| DEALERS.contains(&&*l.module));
    let dealers = known(shown.flat_map(|list| list.texts).collect());
    let dealers: HashSet<u32> = dealers.into_iter().collect();
    for car in &mut cars {
        car.dealer = dealers.contains(&car.id);
    }
    let mut weeks = Vec::with_capacity(WEEKS);
    for week in 0..WEEKS {
        let found = lists(&get("usedcar/", &format!("US_used{week:04}.adc"))?).map_err(fail)?;
        let mut lots: [Vec<u32>; LOTS] = Default::default();
        for list in found {
            let lot = (0..LOTS).find(|lot| list.name == format!("usedcar_{lot:02}_carlist"));
            if let Some(lot) = lot {
                lots[lot] = known(list.texts);
            }
        }
        weeks.push(lots);
    }
    let (rules, races) = rules(&table("RACE")?, &table("ALLOW_ENTRY")?).map_err(fail)?;
    Ok(World {
        cars,
        weeks,
        rules,
        races,
    })
}

/// The cars, from `[GENERIC_CAR, CAR_NAME, DEFAULT_PARTS, DRIVETRAIN, CHASSIS, ENGINE]`.
fn cars(
    ids: &HashMap<String, u32>,
    names: &[(String, u32)],
    tables: [&[u8]; 6],
    strings: &[String],
) -> Result<Vec<Car>, String> {
    let [generic, name, parts, drivetrain, chassis, engine] = tables;
    let (chassis, engine) = (Table::parse(chassis)?, Table::parse(engine)?);
    let (generic, name) = (Table::parse(generic)?, Table::parse(name)?);
    let (parts, drivetrain) = (Table::parse(parts)?, Table::parse(drivetrain)?);
    let names: HashMap<&str, u32> = names.iter().map(|(l, id)| (l.as_str(), *id)).collect();
    let mut cars = Vec::with_capacity(ids.len());
    for (label, &id) in ids {
        let row = generic.by_id(id)?.ok_or("GENERIC_CAR: no row")?;
        let text = match names.get(label.as_str()) {
            Some(&at) => match name.by_id(at)? {
                Some(row) => strings.get(le32(&row, 0)? as usize),
                None => None,
            },
            None => None,
        };
        let fitted = parts.by_id(le32(&row, 0)?)?.unwrap_or_default();
        let part = |table: u32, rows: &Table| {
            let mut pairs = fitted.as_chunks::<8>().0.iter();
            match pairs.find(|pair| le32(*pair, 4) == Ok(table)) {
                Some(pair) => rows.by_id(le32(pair, 0)?),
                None => Ok(None),
            }
        };
        let drive = part(DRIVETRAIN, &drivetrain)?;
        let body = part(CHASSIS, &chassis)?.ok_or("CHASSIS: no row")?;
        cars.push(Car {
            id,
            name: text.map_or_else(|| label.clone(), |text| tidy(text)),
            // Alpine and the Sileighty have no maker on the disc.
            maker: match maker(row[0x0F]) {
                "" if label.starts_with('a') => "Alpine",
                "" => "Sileighty",
                maker => maker,
            },
            year: le16(&row, 0x0C)?,
            price: le32(&row, 0x08)?,
            country: row[0x0E],
            drive: drive.and_then(|row| Drive::of(row[0x10])),
            kind: row[0x11] % 100,
            open: row[0x12] & 0x10 != 0,
            length: le16(&body, 0)?,
            dealer: false,
            engine: match part(ENGINE, &engine)? {
                Some(row) => curve(&row)?,
                None => Vec::new(),
            },
        });
    }
    cars.sort_by(|a, b| (&a.name, a.id).cmp(&(&b.name, b.id)));
    Ok(cars)
}

/// The torque curve of an `ENGINE` row.
fn curve(row: &[u8]) -> Result<Vec<(f32, f32)>, String> {
    let points = row.get(0x54).map_or(0, |n| *n as usize);
    let rpm = row.get(0x55..0x55 + points).ok_or("ENGINE: no curve")?;
    let points = rpm.iter().enumerate();
    let points = points.map(|(n, rpm)| {
        let torque = le16(row, 0x1E + 2 * n)?;
        Ok((*rpm as f32 * 100., torque as f32 / 100.))
    });
    points.collect()
}

/// A car's name as written here: the disc has a year as `04, more than one space in some names, and "Mazda Mazda6".
fn tidy(name: &str) -> String {
    let name = name
        .replace('`', "'")
        .replace("Mazda Mazda ", "Mazda ")
        .replace("Mazda Mazda6", "Mazda6");
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ")
}

/// The strings of a `GTST` file.
fn strings(d: &[u8]) -> Result<Vec<String>, String> {
    if !d.starts_with(b"GTST") {
        return Err("not a GTST string list".into());
    }
    let count = le32(d, 4)? as usize;
    let base = 0x10 + 4 * count;
    (0..count)
        .map(|i| {
            let at = base + le32(d, 0x10 + 4 * i)? as usize;
            let text = d.get(at + 2..at + 2 + le16(d, at)? as usize);
            let text = text.ok_or("GTST string out of range")?;
            let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
            Ok(String::from_utf8_lossy(&text[..end]).into_owned())
        })
        .collect()
}

/// What each race asks, by its place in the table, and the races' ids.
fn rules(race: &[u8], allowed: &[u8]) -> Result<(Vec<Rules>, Vec<u32>), String> {
    let (race, allowed) = (Table::parse(race)?, Table::parse(allowed)?);
    let some = |value: u8| (value != 0).then_some(value);
    let mut rules = Vec::with_capacity(race.ids.len());
    for index in 0..race.ids.len() {
        let row = race.row(index)?;
        let year = |at| le16(&row, at).map(|year| (year != 0).then_some(year));
        let cars = match le32(&row, 0x08)? {
            u32::MAX => None,
            id => allowed.by_id(id)?,
        };
        let cars = cars.map(|list| {
            let codes = list
                .as_chunks::<8>()
                .0
                .iter()
                .filter_map(|c| le32(c, 0).ok());
            codes.filter(|&id| id != u32::MAX && id != 0).collect()
        });
        rules.push(Rules {
            license: some(row[0x45]),
            years: (year(0x38)?, year(0x3A)?),
            drive: row[0x46].checked_sub(1).and_then(Drive::of),
            aspiration: some(row[0x48]),
            kind: some(row[0x49]),
            power: some(row[0x92]).map(|n| n as u32 * 10),
            weight: some(row[0x94]).map(|n| n as u32 * 10),
            length: some(row[0x95]).map(|n| n as u16 * 100),
            country: some(row[0x96]),
            cars,
            laps: row[0x43],
        });
    }
    Ok((rules, race.ids))
}

/// A list of a script: the module it is in, its name and its texts.
#[derive(Debug, PartialEq)]
struct List {
    module: String,
    name: String,
    texts: Vec<String>,
}

/// The dealers' modules: the new cars, the makers' old ones and the tuners' finished ones. The same script has the prizes and the rivals.
const DEALERS: [&str; 3] = ["NewCarData", "LegendCarData", "CompleteCarData"];

/// The lists of texts a compiled script makes, by their names: after the header, u32 the number of instructions, then for each its line
/// (u32), its code (u8) and what the code takes.
fn lists(d: &[u8]) -> Result<Vec<List>, String> {
    let bad = || "adc: not a list of cars".to_string();
    let text = |at: &mut usize| -> Result<String, String> {
        let len = le16(d, *at)? as usize;
        let bytes = d.get(*at + 2..*at + 2 + len).ok_or_else(bad)?;
        *at += 2 + len;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(len);
        Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
    };
    let word = |at: &mut usize| -> Result<u32, String> {
        *at += 4;
        le32(d, *at - 4)
    };
    let mut at = 8;
    text(&mut at)?;
    at += 12;
    let count = word(&mut at)?;
    let (mut out, mut module) = (Vec::new(), String::new());
    let (mut name, mut texts) = (String::new(), Vec::new());
    for _ in 0..count {
        at += 5;
        match *d.get(at - 1).ok_or_else(bad)? {
            // A name for what comes next.
            28 => (name, texts) = (text(&mut at)?, Vec::new()),
            29 => texts.push(text(&mut at)?),
            // The list of the last n values.
            0 => {
                let n = word(&mut at)? as usize;
                let from = texts.len().checked_sub(n).ok_or_else(bad)?;
                out.push(List {
                    module: module.clone(),
                    name: name.clone(),
                    texts: texts.split_off(from),
                });
            }
            21 => {
                for _ in 0..word(&mut at)? {
                    module = text(&mut at)?;
                }
            }
            36 => {
                for _ in 0..word(&mut at)? {
                    text(&mut at)?;
                }
                word(&mut at)?;
            }
            12 => {
                word(&mut at)?;
            }
            27 => at += 1,
            1 | 23 | 24 => {}
            _ => return Err(bad()),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u16 + 1).to_le_bytes());
        out.extend(s.as_bytes());
        out.push(0);
    }

    #[test]
    fn reads_the_lists_of_a_script() {
        let mut d = b"ADCH005\0".to_vec();
        text(&mut d, "used.ad");
        d.extend([0; 12]);
        let mut code: Vec<(u8, Vec<u8>)> = Vec::new();
        let string = |s: &str| {
            let mut out = Vec::new();
            text(&mut out, s);
            out
        };
        code.push((21, [vec![1, 0, 0, 0], string("UsedCarData")].concat()));
        code.push((28, string("usedcar_00_carlist")));
        code.push((29, string("miata_us_89")));
        code.push((29, string("crx_15i_83")));
        code.push((0, 2u32.to_le_bytes().to_vec()));
        code.push((1, vec![]));
        code.push((24, vec![]));
        d.extend((code.len() as u32).to_le_bytes());
        for (op, operands) in code {
            d.extend(1u32.to_le_bytes());
            d.push(op);
            d.extend(operands);
        }
        let list = List {
            module: "UsedCarData".into(),
            name: "usedcar_00_carlist".into(),
            texts: vec!["miata_us_89".into(), "crx_15i_83".into()],
        };
        assert_eq!(lists(&d).unwrap(), vec![list]);
        d.truncate(d.len() - 8);
        assert!(lists(&d).is_err());
    }

    #[test]
    fn a_name_is_tidied() {
        assert_eq!(
            tidy("Mitsubishi CZ-3    Tarmac `01"),
            "Mitsubishi CZ-3 Tarmac '01"
        );
        assert_eq!(tidy("Mazda Mazda 323F `93"), "Mazda 323F '93");
        assert_eq!(tidy("Mazda Mazda6 Concept `01"), "Mazda6 Concept '01");
    }

    #[test]
    fn an_event_takes_the_cars_its_rules_say() {
        let car = Car {
            id: 1,
            name: "A German open car".into(),
            maker: "",
            year: 1998,
            price: 0,
            country: 5,
            drive: Some(Drive::Rr),
            kind: 0,
            open: true,
            length: 3_655,
            dealer: false,
            engine: Vec::new(),
        };
        let owned = Owned {
            id: 1,
            paint: 0,
            power: 500.,
            weight: 1_000,
            meters: 0,
        };
        let is = |set: &dyn Fn(&mut Rules)| {
            let mut rules = Rules::default();
            set(&mut rules);
            rules.takes(&car, &owned)
        };
        assert!(is(&|_| ()));
        // Limits take the exact value.
        assert!(is(&|r| r.power = Some(500)) && !is(&|r| r.power = Some(510)));
        assert!(is(&|r| r.weight = Some(1_000)) && !is(&|r| r.weight = Some(990)));
        assert!(is(&|r| r.years = (Some(1998), Some(1998))) && !is(&|r| r.years.1 = Some(1997)));
        assert!(is(&|r| r.length = Some(3_700)) && !is(&|r| r.length = Some(3_600)));
        // Germany and Europe, not Italy.
        assert!(is(&|r| r.country = Some(6)) && is(&|r| r.country = Some(7)));
        assert!(!is(&|r| r.country = Some(4)));
        // A road car and an open one, not a race car.
        assert!(is(&|r| r.kind = Some(1)) && is(&|r| r.kind = Some(3)));
        assert!(!is(&|r| r.kind = Some(2)));
        assert!(is(&|r| r.cars = Some([1].into())) && !is(&|r| r.cars = Some([2].into())));
    }

    #[test]
    fn a_used_car_comes_back_after_a_hundred_weeks() {
        let mut weeks = vec![<[Vec<u32>; LOTS]>::default(); WEEKS];
        weeks[99][2].push(7);
        let world = World {
            weeks,
            ..Default::default()
        };
        assert_eq!(world.next_used(7, 1), Some((694, 2)));
        assert_eq!(world.next_used(7, 697), Some((697, 2)));
        assert_eq!(world.next_used(7, 701), Some((1394, 2)));
        assert_eq!(world.next_used(8, 1), None);
    }

    /// Reads the player's disc when `GT4_ISO` names it (`cargo test -- --ignored`).
    #[test]
    fn an_engine_has_its_torque_at_each_rpm() {
        let mut row = vec![0; 0x71];
        row[0x54] = 2;
        row[0x55..0x57].copy_from_slice(&[10, 15]);
        row[0x1E..0x22].copy_from_slice(&[0x2C, 0x01, 0x90, 0x01]);
        assert_eq!(curve(&row).unwrap(), [(1000., 3.), (1500., 4.)]);
        assert!(curve(&row[..0x55]).is_err());
    }

    #[test]
    #[ignore]
    fn reads_the_cars_from_the_disc() {
        let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
        let world = read(Path::new(&iso)).unwrap();
        let disc = super::super::disc::read(Path::new(&iso)).unwrap();
        assert_eq!(world.cars.len(), 722);
        assert!(world.cars.iter().all(|c| c.drive.is_some()));
        let sold = world.cars.iter().filter(|c| c.dealer && c.price > 0);
        assert_eq!(
            (world.cars.iter().filter(|c| c.dealer).count(), sold.count()),
            (447, 412)
        );
        let used: HashSet<u32> = world.weeks.iter().flatten().flatten().copied().collect();
        assert_eq!(used.len(), 274);
        // Every car comes from somewhere.
        let mut prizes: HashSet<u32> = disc.events().filter_map(|e| e.prize).collect();
        prizes.extend(disc.licenses.iter().flat_map(|l| l.prizes).flatten());
        prizes.extend(disc.mission_prizes.iter().flatten());
        prizes.extend(disc.completion_prizes.iter().flatten());
        for car in &world.cars {
            let bought = car.dealer && car.price > 0 || used.contains(&car.id);
            assert!(bought || prizes.contains(&car.id), "{}", car.name);
        }
        for event in disc.events() {
            eprintln!("{} {:?}", event.label, world.rules[event.races[0]]);
        }
    }
}
