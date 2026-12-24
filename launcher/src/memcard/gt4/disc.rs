//! The license tests as the player's disc defines them (#227): each test's place among the save's
//! race record units and its gold, silver and bronze times, read from the `RACE` table of the car
//! database in `GT4.VOL`; and the ids of the license prize cars in its car table (#249). Nothing of the disc is kept in this repository: the launcher reads it
//! from the player's ISO when the save editor opens.
//!
//! The volume is read by `prep::vol`; the `GTDB` / `GTID` layouts follow GT4 Revisited's
//! `docs/FORMATS.md` and `docs/formats/database.md` (MIT, see `codec.rs`).

use std::path::Path;

use prep::i18n::t;
use prep::iso::Image;
use prep::tr;
use prep::vol::Volume;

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

/// The license tests of the disc at `iso`, by category.
pub fn licenses(iso: &Path) -> Result<Vec<License>, String> {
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
    let mut licenses = from_tables(&table, &labels, "us").map_err(fail)?;
    let cars = parse_labels(&read(find("/GENERIC_CAR.idi")?)?).map_err(fail)?;
    prize_ids(&mut licenses, &cars);
    Ok(licenses)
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

/// Fills each license's prize car ids from the car table's labels.
fn prize_ids(licenses: &mut [License], cars: &[(String, u32)]) {
    for prize in super::PRIZES {
        let category = CATEGORIES[prize.license].0;
        let Some(license) = licenses.iter_mut().find(|l| l.category == category) else {
            continue;
        };
        license.prizes[prize.earned as usize] = cars
            .iter()
            .find(|(label, _)| label == prize.label)
            .map(|&(_, id)| id);
    }
}

/// The license tests from the `RACE` table and its labels; `region` is the program's ("us").
pub fn from_tables(table: &[u8], labels: &[u8], region: &str) -> Result<Vec<License>, String> {
    let table = Table::parse(table)?;
    let labels = parse_labels(labels)?;
    let mut out = Vec::new();
    for (index, (category, count)) in CATEGORIES.iter().enumerate() {
        let mut tests = Vec::new();
        for n in 1..=*count {
            let label = format!("{category}{n:04}");
            // The program's lookup (0x430D20): as it is, under the region, then under "jp".
            let id = [
                label.clone(),
                format!("{region}{label}"),
                format!("jp{label}"),
            ]
            .iter()
            .find_map(|tried| labels.iter().find(|(name, _)| name == tried).map(|e| e.1));
            let Some(id) = id else { continue };
            let Ok(unit) = table.ids.binary_search(&id) else {
                continue;
            };
            if unit >= RACE_UNITS {
                continue;
            }
            let row = table.row(unit)?;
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
            out.push(License {
                category,
                tests,
                prizes: [None; 3],
            });
        }
    }
    if out.is_empty() {
        return Err(t(
            "nenhum teste de licença na tabela RACE",
            "no license test in the RACE table",
        )
        .into());
    }
    Ok(out)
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

fn le32(d: &[u8], at: usize) -> Result<u32, String> {
    d.get(at..at + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| "short read".to_string())
}

fn le16(d: &[u8], at: usize) -> Result<u16, String> {
    d.get(at..at + 2)
        .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| "short read".to_string())
}

/// A `GTDB` table: `{u32 id, u32 offset}[rows]` by id, a dictionary of codes, up to 64 plain rows,
/// then each row packed as codes read from the low bit of each byte.
struct Table<'a> {
    data: &'a [u8],
    ids: Vec<u32>,
    offsets: Vec<u32>,
    row_size: usize,
    prefix: &'a [u8],
    long_codes: Vec<(u32, u8, u32)>,
    plain: &'a [u8],
    plain_rows: usize,
    stream: usize,
}

impl<'a> Table<'a> {
    fn parse(d: &'a [u8]) -> Result<Self, String> {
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

    fn row(&self, index: usize) -> Result<Vec<u8>, String> {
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
fn parse_labels(d: &[u8]) -> Result<Vec<(String, u32)>, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the player's disc when `GT4_ISO` names it (`cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn reads_the_license_tests_from_the_disc() {
        let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
        let licenses = licenses(Path::new(&iso)).unwrap();
        for license in &licenses {
            for test in &license.tests {
                eprintln!(
                    "{} unit {} ranking {} {:?}",
                    test.label, test.unit, test.ranking, test.limits
                );
            }
        }
        assert_eq!(licenses.len(), 6);
        // Every prize car is in the car table.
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
