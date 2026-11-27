//! Memory card in PCSX2's format, the same as `gt4-run`'s: the raw image of
//! 8 MiB with ECC, 16,384 pages of 528 bytes (512 of data and 16 of ECC).
//! This module reads the file system, to list the saves; [`write`] adds a save
//! directory to a card (#179), and [`savefile`] reads saves exported by PS2
//! save tools (`.psu`, `.max`, `.cbs`, `.xps`/`.sps`) or another card.

mod lzari;
pub mod savefile;
mod write;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use prep::i18n::t;
use prep::tr;

pub const PAGE: usize = 528;
pub const DATA: usize = 512;
pub const PAGES: usize = 0x4000;
pub const CARD_BYTES: usize = PAGE * PAGES;
const MAGIC: &[u8] = b"Sony PS2 Memory Card Format ";
/// Bits of an entry's mode.
const EXISTS: u16 = 0x8000;
const DIRECTORY: u16 = 0x0020;
const FILE: u16 = 0x0010;

/// A save as it travels between cards and save files: one directory in the
/// card's root with its files. Dates are the PS2's 8-byte `sod`, in Japan time.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveDir {
    pub name: String,
    pub mode: u16,
    pub created: [u8; 8],
    pub modified: [u8; 8],
    pub files: Vec<SaveFile>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SaveFile {
    pub name: String,
    pub mode: u16,
    pub created: [u8; 8],
    pub modified: [u8; 8],
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// Directory name, like `BASCUS-97328GT4`.
    pub name: String,
    /// Date of the last write in ISO 8601; the PS2 writes in Japan time.
    pub modified: String,
    pub kib: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub formatted: bool,
    pub saves: Vec<Save>,
    pub free_kib: u32,
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub path: PathBuf,
    pub name: String,
    pub saves: usize,
}

/// Checks the size and reads the card. `Err` with the message for the player.
pub fn read(data: &[u8]) -> Result<Card, String> {
    if data.len() != CARD_BYTES {
        return Err(if data.len() == PAGES * DATA {
            t("card de 8 MiB sem ECC: o gt4-run usa o formato do PCSX2, com ECC (8.650.752 bytes)", "8 MiB card without ECC: gt4-run uses the PCSX2 format, with ECC (8,650,752 bytes)")
                .into()
        } else {
            tr!(
                "não é um memory card do PCSX2: tem {} bytes, e não {CARD_BYTES}",
                "not a PCSX2 memory card: {} bytes instead of {CARD_BYTES}",
                data.len()
            )
        });
    }
    let fs = Fs { data };
    let page0 = fs.page(0);
    if !page0.starts_with(MAGIC) {
        return Ok(Card {
            formatted: false,
            saves: Vec::new(),
            free_kib: 0,
        });
    }
    fs.card().ok_or_else(|| {
        t(
            "o sistema de arquivos do card está corrompido",
            "the card's file system is corrupted",
        )
        .into()
    })
}

pub fn read_file(path: &Path) -> Result<Card, String> {
    read(&fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?)
}

/// Copies the card to `backups/memcard-YYYYMMDD-HHMMSS.ps2`.
pub fn backup(card: &Path, root: &Path) -> Result<PathBuf, String> {
    if !card.is_file() {
        return Err(t(
            "ainda não há memory card: o jogo cria um ao salvar",
            "there is no memory card yet: the game creates one when it saves",
        )
        .into());
    }
    let dir = root.join("backups");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut target = dir.join(format!("memcard-{}.ps2", timestamp()));
    let mut n = 2;
    while target.exists() {
        target = dir.join(format!("memcard-{}-{n}.ps2", timestamp()));
        n += 1;
    }
    copy(card, &target)?;
    Ok(target)
}

pub fn backups(root: &Path) -> Vec<Backup> {
    let mut list: Vec<Backup> = fs::read_dir(root.join("backups"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ps2"))
        .map(|path| Backup {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            saves: read_file(&path).map_or(0, |card| card.saves.len()),
            path,
        })
        .collect();
    list.sort_by(|a, b| b.name.cmp(&a.name));
    list
}

/// Swaps the game's card for `source`, after a backup of the current one.
pub fn import(source: &Path, card: &Path, root: &Path) -> Result<Option<PathBuf>, String> {
    read_file(source)?;
    let saved = if card.is_file() {
        Some(backup(card, root)?)
    } else {
        None
    };
    copy(source, card)?;
    Ok(saved)
}

pub fn export(card: &Path, target: &Path) -> Result<(), String> {
    if !card.is_file() {
        return Err(t(
            "ainda não há memory card: o jogo cria um ao salvar",
            "there is no memory card yet: the game creates one when it saves",
        )
        .into());
    }
    copy(card, target)
}

/// Writes `saves` into the game's card, replacing directories of the same name; the
/// current card becomes a backup first. Without a card, or with an unformatted one,
/// starts from a card formatted the way the game's own format leaves it.
pub fn import_saves(
    saves: &[SaveDir],
    card: &Path,
    root: &Path,
) -> Result<Option<PathBuf>, String> {
    let data = if card.is_file() {
        let data = fs::read(card).map_err(|error| format!("{}: {error}", card.display()))?;
        read(&data)?;
        data
    } else {
        Vec::new()
    };
    let mut writer = write::Writer::open(data)?;
    for save in saves {
        writer.put(save)?;
    }
    let data = writer.finish();
    // What was written must read back, with every save in place.
    let check = read(&data)?;
    for save in saves {
        if !check.saves.iter().any(|s| s.name == save.name) {
            return Err(tr!(
                "{} não ficou no card",
                "{} is not on the card after the write",
                save.name
            ));
        }
    }
    let saved = if card.is_file() {
        Some(backup(card, root)?)
    } else {
        None
    };
    let partial = card.with_extension("ps2.partial");
    fs::write(&partial, &data)
        .and_then(|()| fs::rename(&partial, card))
        .map_err(|error| format!("{}: {error}", card.display()))?;
    Ok(saved)
}

/// The save directories of a card image, with their files.
pub fn saves_in(data: &[u8]) -> Result<Vec<SaveDir>, String> {
    let card = read(data)?;
    if !card.formatted {
        return Err(t("o card não está formatado", "the card is not formatted").into());
    }
    Fs { data }.save_dirs().ok_or_else(|| {
        t(
            "o sistema de arquivos do card está corrompido",
            "the card's file system is corrupted",
        )
        .into()
    })
}

/// Writes alongside and renames: the card is never left half-written.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let partial = to.with_extension("ps2.partial");
    fs::copy(from, &partial)
        .and_then(|_| fs::rename(&partial, to))
        .map_err(|error| format!("{} → {}: {error}", from.display(), to.display()))
}

pub(crate) fn timestamp() -> String {
    Command::new("date")
        .arg("+%Y%m%d-%H%M%S")
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "sem-data".into())
}

struct Fs<'a> {
    data: &'a [u8],
}

impl Fs<'_> {
    fn page(&self, page: usize) -> &[u8] {
        &self.data[page * PAGE..page * PAGE + DATA]
    }

    fn u16(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn u32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// The superblock's geometry and the root directory's first cluster.
    fn geometry(&self) -> Option<(Geometry, u32)> {
        let sb = self.page(0);
        let pages_per_cluster = Self::u16(sb, 0x2A) as usize;
        if Self::u16(sb, 0x28) as usize != DATA || pages_per_cluster == 0 {
            return None;
        }
        let geometry = Geometry {
            pages_per_cluster,
            alloc_offset: Self::u32(sb, 0x34),
            alloc_end: Self::u32(sb, 0x38),
            ifc: Self::u32(sb, 0x50),
        };
        Some((geometry, Self::u32(sb, 0x3C)))
    }

    /// Every directory in the root, with its files' data.
    fn save_dirs(&self) -> Option<Vec<SaveDir>> {
        let (geometry, root_cluster) = self.geometry()?;
        let root = self.entry(&geometry, root_cluster, 0)?;
        let count = Self::u32(&root, 4) as usize;
        let mut dirs = Vec::new();
        for index in 2..count {
            let entry = self.entry(&geometry, root_cluster, index)?;
            let mode = Self::u16(&entry, 0);
            if mode & EXISTS == 0 || mode & DIRECTORY == 0 {
                continue;
            }
            let first = Self::u32(&entry, 0x10);
            let mut files = Vec::new();
            for file_index in 2..Self::u32(&entry, 4) as usize {
                let file = self.entry(&geometry, first, file_index)?;
                let mode = Self::u16(&file, 0);
                if mode & EXISTS == 0 || mode & FILE == 0 {
                    continue;
                }
                let length = Self::u32(&file, 4) as usize;
                let mut data = Vec::with_capacity(length);
                if length > 0 {
                    for cluster in self.chain(&geometry, Self::u32(&file, 0x10))? {
                        data.extend(self.cluster(&geometry, geometry.alloc_offset + cluster)?);
                    }
                }
                if data.len() < length {
                    return None;
                }
                data.truncate(length);
                files.push(SaveFile {
                    name: name(&file),
                    mode,
                    created: file[0x08..0x10].try_into().unwrap(),
                    modified: file[0x18..0x20].try_into().unwrap(),
                    data,
                });
            }
            dirs.push(SaveDir {
                name: name(&entry),
                mode,
                created: entry[0x08..0x10].try_into().unwrap(),
                modified: entry[0x18..0x20].try_into().unwrap(),
                files,
            });
        }
        Some(dirs)
    }

    fn card(&self) -> Option<Card> {
        let (geometry, root_cluster) = self.geometry()?;
        let root = self.entry(&geometry, root_cluster, 0)?;
        let count = Self::u32(&root, 4) as usize;
        let mut saves = Vec::new();
        // The first two entries are "." and "..".
        for index in 2..count {
            let entry = self.entry(&geometry, root_cluster, index)?;
            let mode = Self::u16(&entry, 0);
            if mode & EXISTS == 0 || mode & DIRECTORY == 0 {
                continue;
            }
            let first = Self::u32(&entry, 0x10);
            let files = Self::u32(&entry, 4) as usize;
            let mut kib = self.chain(&geometry, first)?.len() as u32 * geometry.kib_per_cluster();
            for file_index in 2..files {
                let file = self.entry(&geometry, first, file_index)?;
                if Self::u16(&file, 0) & EXISTS != 0 {
                    kib += Self::u32(&file, 4).div_ceil(geometry.cluster_bytes() as u32)
                        * geometry.kib_per_cluster();
                }
            }
            saves.push(Save {
                name: name(&entry),
                modified: date(&entry[0x18..0x20]),
                kib,
            });
        }
        let free = (0..geometry.alloc_end)
            .filter(|&cluster| {
                self.fat(&geometry, cluster)
                    .is_some_and(|e| e & 0x8000_0000 == 0)
            })
            .count() as u32;
        Some(Card {
            formatted: true,
            saves,
            free_kib: free * geometry.kib_per_cluster(),
        })
    }

    /// Data of an absolute cluster.
    fn cluster(&self, geometry: &Geometry, cluster: u32) -> Option<Vec<u8>> {
        let first = cluster as usize * geometry.pages_per_cluster;
        if first + geometry.pages_per_cluster > PAGES {
            return None;
        }
        Some(
            (first..first + geometry.pages_per_cluster)
                .flat_map(|page| self.page(page).iter().copied())
                .collect(),
        )
    }

    /// FAT entry of a cluster relative to the start of the allocatable area.
    fn fat(&self, geometry: &Geometry, cluster: u32) -> Option<u32> {
        let per = geometry.cluster_bytes() as u32 / 4;
        let indirect = self.cluster(geometry, geometry.ifc)?;
        let fat_index = (cluster / per) as usize;
        if fat_index >= per as usize {
            return None;
        }
        let fat_cluster = Self::u32(&indirect, fat_index * 4);
        let fat = self.cluster(geometry, fat_cluster)?;
        Some(Self::u32(&fat, (cluster % per) as usize * 4))
    }

    /// Relative clusters of the chain that starts at `first`.
    fn chain(&self, geometry: &Geometry, first: u32) -> Option<Vec<u32>> {
        let mut chain = vec![first];
        let mut current = first;
        loop {
            let entry = self.fat(geometry, current)?;
            if entry & 0x8000_0000 == 0 {
                return None;
            }
            let next = entry & 0x7FFF_FFFF;
            if next == 0x7FFF_FFFF {
                return Some(chain);
            }
            if chain.len() > geometry.alloc_end as usize {
                return None;
            }
            chain.push(next);
            current = next;
        }
    }

    /// Entry `index` (512 bytes) of the directory that starts at the
    /// relative cluster `first`.
    fn entry(&self, geometry: &Geometry, first: u32, index: usize) -> Option<Vec<u8>> {
        let per_cluster = geometry.cluster_bytes() / DATA;
        let chain = self.chain(geometry, first)?;
        let cluster = *chain.get(index / per_cluster)?;
        let data = self.cluster(geometry, geometry.alloc_offset + cluster)?;
        let at = index % per_cluster * DATA;
        Some(data[at..at + DATA].to_vec())
    }
}

/// An entry's name: 32 bytes at 0x40, ended by a zero.
fn name(entry: &[u8]) -> String {
    let field = &entry[0x40..0x60];
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

struct Geometry {
    pages_per_cluster: usize,
    alloc_offset: u32,
    alloc_end: u32,
    ifc: u32,
}

impl Geometry {
    fn cluster_bytes(&self) -> usize {
        self.pages_per_cluster * DATA
    }

    fn kib_per_cluster(&self) -> u32 {
        (self.cluster_bytes() / 1024).max(1) as u32
    }
}

/// The PS2's `sod`: [_, second, minute, hour, day, month, year (u16)], in JST.
fn date(sod: &[u8]) -> String {
    let year = u16::from_le_bytes([sod[6], sod[7]]);
    format!(
        "{year:04}-{:02}-{:02}T{:02}:{:02}:{:02}+09:00",
        sod[5], sod[4], sod[3], sod[2], sod[1]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card formatted the way the PS2 does it, with one save directory.
    fn card(saves: &[&str]) -> Vec<u8> {
        let mut data = vec![0xFF; CARD_BYTES];
        let mut write = |cluster: usize, offset: usize, bytes: &[u8]| {
            // 2-page cluster; offset within the 1024 bytes of data
            let page = cluster * 2 + offset / DATA;
            let at = page * PAGE + offset % DATA;
            data[at..at + bytes.len()].copy_from_slice(bytes);
        };
        let mut sb = vec![0u8; 0x154];
        sb[..MAGIC.len()].copy_from_slice(MAGIC);
        sb[0x28..0x2A].copy_from_slice(&512u16.to_le_bytes());
        sb[0x2A..0x2C].copy_from_slice(&2u16.to_le_bytes());
        sb[0x2C..0x2E].copy_from_slice(&16u16.to_le_bytes());
        sb[0x34..0x38].copy_from_slice(&41u32.to_le_bytes());
        sb[0x38..0x3C].copy_from_slice(&100u32.to_le_bytes());
        sb[0x3C..0x40].copy_from_slice(&0u32.to_le_bytes());
        sb[0x50..0x54].copy_from_slice(&8u32.to_le_bytes());
        write(0, 0, &sb);
        // Indirect FAT at cluster 8 points to the FAT at 9.
        write(8, 0, &9u32.to_le_bytes());
        let mut fat = vec![0x7FFF_FFFFu32; 256];
        // root: clusters 0 and 1 (4 entries: ".", "..", saves); each save uses 1 cluster
        fat[0] = 0x8000_0001;
        fat[1] = 0xFFFF_FFFF;
        for (i, _) in saves.iter().enumerate() {
            fat[2 + i] = 0xFFFF_FFFF;
        }
        let fat: Vec<u8> = fat.iter().flat_map(|e| e.to_le_bytes()).collect();
        write(9, 0, &fat);
        let entry = |mode: u16, length: u32, cluster: u32, name: &str| {
            let mut e = vec![0u8; DATA];
            e[0..2].copy_from_slice(&mode.to_le_bytes());
            e[4..8].copy_from_slice(&length.to_le_bytes());
            e[0x10..0x14].copy_from_slice(&cluster.to_le_bytes());
            e[0x18..0x20].copy_from_slice(&[0, 30, 15, 21, 3, 11, 0xEA, 0x07]);
            e[0x40..0x40 + name.len()].copy_from_slice(name.as_bytes());
            e
        };
        let mut root = vec![
            entry(0x8427, 2 + saves.len() as u32, 0, "."),
            entry(0xA426, 0, 0, ".."),
        ];
        for (i, name) in saves.iter().enumerate() {
            root.push(entry(0x8427, 2, 2 + i as u32, name));
        }
        for (i, e) in root.iter().enumerate() {
            write(41 + i / 2, i % 2 * DATA, e);
        }
        for i in 0..saves.len() {
            write(41 + 2 + i, 0, &entry(0x8427, 2, 2 + i as u32, "."));
        }
        data
    }

    #[test]
    fn lists_saves() {
        let card = read(&card(&["BASCUS-97328GT4", "BESLES-12345"])).unwrap();
        assert!(card.formatted);
        assert_eq!(
            card.saves
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["BASCUS-97328GT4", "BESLES-12345"]
        );
        assert_eq!(card.saves[0].modified, "2026-11-03T21:15:30+09:00");
        assert_eq!(card.saves[0].kib, 1);
        // 100 allocatable clusters, 2 for the root and 1 per save
        assert_eq!(card.free_kib, 96);
    }

    #[test]
    fn blank_and_wrong_size() {
        prep::i18n::set(prep::i18n::Lang::Pt);
        let blank = read(&vec![0xFF; CARD_BYTES]).unwrap();
        assert!(!blank.formatted);
        assert!(
            read(&vec![0; PAGES * DATA])
                .unwrap_err()
                .contains("sem ECC")
        );
        assert!(read(&[0; 10]).unwrap_err().contains("10 bytes"));
    }

    /// `GT4_CARD=<card.ps2> cargo test -- --ignored`: reads a real card.
    #[test]
    #[ignore]
    fn real_card() {
        let path = std::env::var("GT4_CARD").expect("GT4_CARD");
        println!("{:#?}", read_file(Path::new(&path)).unwrap());
    }
}
