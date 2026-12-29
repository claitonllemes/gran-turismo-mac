//! Memory card in PCSX2's format, the same as `gt4-run`'s: the raw image of
//! 8 MiB with ECC, 16,384 pages of 528 bytes (512 of data and 16 of ECC).
//! This module reads the file system, to list the saves; [`write`] adds a save
//! directory to a card (#179), and [`savefile`] reads saves exported by PS2
//! save tools (`.psu`, `.max`, `.cbs`, `.xps`/`.sps`) or another card.

pub mod edits;
pub mod gt4;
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
    /// `None` for a backup the player made, which the limit never removes.
    pub kind: Option<Kind>,
    pub bytes: u64,
}

/// Why the launcher backed the card up by itself: before it changed the card. These backups
/// are kept up to the player's limit; the name ends in the kind, `memcard-…-save.ps2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Before a save was imported into the card.
    Save,
    /// Before the whole card was replaced by another `.ps2`.
    Card,
    /// Before a backup was restored over the card.
    Restore,
    /// Before the save editor changed the GT4 save (#227).
    Edit,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Save, Kind::Card, Kind::Restore, Kind::Edit];

    fn suffix(self) -> &'static str {
        match self {
            Kind::Save => "save",
            Kind::Card => "card",
            Kind::Restore => "restore",
            Kind::Edit => "edit",
        }
    }

    /// The kind a backup's file name ends in; `None` for a manual backup.
    fn of(name: &str) -> Option<Kind> {
        let stem = name.strip_suffix(".ps2")?;
        Kind::ALL
            .into_iter()
            .find(|kind| stem.ends_with(&format!("-{}", kind.suffix())))
    }
}

/// What a backup left in the backups folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub path: PathBuf,
    /// `false` when the card was the same as the newest backup, which `path` names: nothing was
    /// copied.
    pub new: bool,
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

/// Copies the card to `backups/memcard-YYYYMMDD-HHMMSS[-kind].ps2`, unless it is the same as
/// the newest backup: then that one already holds it and nothing is copied. A backup the launcher
/// makes by itself (`kind`) then drops the oldest of its kind past `keep`.
pub fn backup(
    card: &Path,
    root: &Path,
    kind: Option<Kind>,
    keep: Option<u32>,
) -> Result<Made, String> {
    if !card.is_file() {
        return Err(t(
            "ainda não há memory card: o jogo cria um ao salvar",
            "there is no memory card yet: the game creates one when it saves",
        )
        .into());
    }
    let data = fs::read(card).map_err(|error| format!("{}: {error}", card.display()))?;
    if let Some(newest) = names(root).into_iter().next() {
        let path = root.join("backups").join(newest);
        if fs::read(&path).is_ok_and(|old| old == data) {
            return Ok(Made { path, new: false });
        }
    }
    let dir = root.join("backups");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = timestamp();
    let suffix = kind
        .map(|kind| format!("-{}", kind.suffix()))
        .unwrap_or_default();
    // A second backup within the same second takes the number after the highest one of that
    // second, whatever their kinds, so the order of the names stays the order they were made
    // in, even after the limit removed some of them.
    let n = names(root)
        .iter()
        .map(|name| order(name))
        .filter(|(other, _)| *other == stamp)
        .map(|(_, n)| n + 1)
        .max()
        .unwrap_or(1);
    let target = if n == 1 {
        dir.join(format!("memcard-{stamp}{suffix}.ps2"))
    } else {
        dir.join(format!("memcard-{stamp}-{n}{suffix}.ps2"))
    };
    let partial = target.with_extension("ps2.partial");
    fs::write(&partial, &data)
        .and_then(|()| fs::rename(&partial, &target))
        .map_err(|error| format!("{}: {error}", target.display()))?;
    if kind.is_some() {
        prune(root, keep)?;
    }
    Ok(Made {
        path: target,
        new: true,
    })
}

/// The `.ps2` files in the backups folder, newest first, by the time in their names and then the
/// number a second backup within the same second gets (the file times are the card's own when
/// a backup was made by copying it).
fn names(root: &Path) -> Vec<String> {
    let mut list: Vec<String> = fs::read_dir(root.join("backups"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".ps2"))
        .collect();
    list.sort_by_cached_key(|name| std::cmp::Reverse(order(name)));
    list
}

/// `memcard-20261127-140903-2-save.ps2` → ("20261127-140903", 2); without a number, 1. A name in
/// another shape sorts by itself.
fn order(name: &str) -> (String, u32) {
    let Some(rest) = name.strip_prefix("memcard-") else {
        return (name.to_string(), 0);
    };
    let (stamp, tail) = rest.split_at(rest.len().min(15));
    let n = tail
        .strip_prefix('-')
        .and_then(|tail| tail.split(['-', '.']).next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    (stamp.to_string(), n)
}

/// Deletes the automatic backups past the `keep` newest; `None` keeps them all. The player's own
/// backups are never counted nor deleted. Returns how many went.
pub fn prune(root: &Path, keep: Option<u32>) -> Result<usize, String> {
    let Some(keep) = keep else {
        return Ok(0);
    };
    let old: Vec<String> = names(root)
        .into_iter()
        .filter(|name| Kind::of(name).is_some())
        .skip(keep as usize)
        .collect();
    for name in &old {
        let path = root.join("backups").join(name);
        fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(old.len())
}

pub fn backups(root: &Path) -> Vec<Backup> {
    names(root)
        .into_iter()
        .map(|name| {
            let path = root.join("backups").join(&name);
            Backup {
                saves: read_file(&path).map_or(0, |card| card.saves.len()),
                kind: Kind::of(&name),
                bytes: fs::metadata(&path).map_or(0, |meta| meta.len()),
                name,
                path,
            }
        })
        .collect()
}

/// Swaps the game's card for `source`, after a backup of the current one (of `kind`).
pub fn import(
    source: &Path,
    card: &Path,
    root: &Path,
    kind: Kind,
    keep: Option<u32>,
) -> Result<Option<PathBuf>, String> {
    read_file(source)?;
    let saved = if card.is_file() {
        Some(backup(card, root, Some(kind), keep)?.path)
    } else {
        None
    };
    copy(source, card)?;
    Ok(saved)
}

/// Moves a backup to the Trash, where the player can still take it back.
pub fn trash(path: &Path) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|error| format!("{}: {}", path.display(), error.localizedDescription()))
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
    keep: Option<u32>,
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
        Some(backup(card, root, Some(Kind::Save), keep)?.path)
    } else {
        None
    };
    let partial = card.with_extension("ps2.partial");
    fs::write(&partial, &data)
        .and_then(|()| fs::rename(&partial, card))
        .map_err(|error| format!("{}: {error}", card.display()))?;
    Ok(saved)
}

/// The GT4 save on the game's card, read for the save editor (#227), with its folder's files;
/// `None` when the card has no GT4 save (or no card yet). `Err` says why the save cannot be edited.
pub fn read_gt4(card: &Path) -> Result<Option<(SaveDir, gt4::Gt4Save)>, String> {
    if !card.is_file() {
        return Ok(None);
    }
    let data = fs::read(card).map_err(|error| format!("{}: {error}", card.display()))?;
    if !read(&data)?.formatted {
        return Ok(None);
    }
    let Some(dir) = saves_in(&data)?
        .into_iter()
        .find(|dir| dir.name == gt4::FOLDER)
    else {
        return Ok(None);
    };
    let save = gt4::Gt4Save::read(&dir)?;
    Ok(Some((dir, save)))
}

/// Writes the editor's changes into the game's card: the changed files' own pages, in place, with
/// their ECC; the directory, the FAT and every other save stay as they are. `read` is the folder
/// as the editor read it: a card that changed since (the game saved) is refused. The card
/// becomes a backup first. What was written must read back as the edited save.
pub fn write_gt4(
    card: &Path,
    root: &Path,
    keep: Option<u32>,
    read: &SaveDir,
    save: &gt4::Gt4Save,
) -> Result<Option<PathBuf>, String> {
    let files = save.files(read)?;
    if files.is_empty() {
        return Ok(None);
    }
    let mut data = fs::read(card).map_err(|error| format!("{}: {error}", card.display()))?;
    let before = saves_in(&data)?;
    if before.iter().find(|dir| dir.name == read.name) != Some(read) {
        return Err(t(
            "o save mudou no card desde que foi lido: abra o editor de novo",
            "the save changed on the card since it was read: open the editor again",
        )
        .into());
    }
    for (name, bytes) in &files {
        write::overwrite(&mut data, &read.name, name, bytes)?;
    }
    // Every other save the same; this one with the new files, and it reads as edited.
    let after = saves_in(&data)?;
    let mut expected = before.clone();
    let dir = expected
        .iter_mut()
        .find(|dir| dir.name == read.name)
        .unwrap();
    for (name, bytes) in &files {
        dir.files.iter_mut().find(|f| &f.name == name).unwrap().data = bytes.clone();
    }
    let edited = gt4::Gt4Save::read(dir)?;
    if after != expected || !edited.same_as(save) {
        return Err(t(
            "o card escrito não lê de volta igual: nada foi gravado",
            "the written card does not read back the same: nothing was written",
        )
        .into());
    }
    let saved = backup(card, root, Some(Kind::Edit), keep)?.path;
    // Before the card: a line about a result the card does not have counts for nothing in the game.
    edits::record(root, &save.changes())
        .map_err(|error| format!("{}: {error}", root.join(edits::FILE).display()))?;
    let partial = card.with_extension("ps2.partial");
    fs::write(&partial, &data)
        .and_then(|()| fs::rename(&partial, card))
        .map_err(|error| format!("{}: {error}", card.display()))?;
    Ok(Some(saved))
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

    /// An empty folder of its own under the system's temporary folder.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gt4-backups-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Makes a card to try in the game: copies `GT4_CARD` to `GT4_OUT` with the missions (`GT4_MISSIONS=1,2,30`) and
    /// the Special Condition levels (`GT4_SPECIAL=0,1,2`), the halls (`GT4_HALLS=0,6`, 7 to 13 the makers' countries) and single events of the halls
    /// (`GT4_EVENTS=en_nur24h_0001,pr_tuning_0500`) completed as the editor completes them, with `GT4_SOLD=<labels>` the
    /// prize cars of these events sold, with `GT4_RECEIVE` the missing prize cars to receive again, and with
    /// `GT4_BLACK` the missing black race cars in the garage.
    #[test]
    #[ignore]
    fn completes_missions_and_events_on_a_copy() {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name}"));
        let list = |name: &str| -> Vec<usize> {
            let value = std::env::var(name).unwrap_or_default();
            value.split(',').filter_map(|n| n.parse().ok()).collect()
        };
        let out = PathBuf::from(env("GT4_OUT"));
        let root = scratch("gt4-complete");
        fs::copy(env("GT4_CARD"), &out).unwrap();
        let disc = gt4::disc::read(Path::new(&env("GT4_ISO"))).unwrap();
        let (dir, mut save) = read_gt4(&out).unwrap().unwrap();
        let missions: Vec<usize> = list("GT4_MISSIONS")
            .iter()
            .map(|n| disc.missions[n - 1])
            .collect();
        save.complete_missions(&missions);
        for event in list("GT4_SPECIAL").iter().flat_map(|&l| &disc.special[l]) {
            save.complete_event(event);
        }
        let halls: Vec<_> = disc.halls.iter().chain(&disc.makers).collect();
        for event in list("GT4_HALLS").iter().flat_map(|&h| halls[h]) {
            save.complete_event(event);
        }
        let events = std::env::var("GT4_EVENTS").unwrap_or_default();
        for event in halls.into_iter().flatten() {
            if events.split(',').any(|label| label == event.label) {
                save.complete_event(event);
            }
        }
        let sold = std::env::var("GT4_SOLD").unwrap_or_default();
        for event in disc.events() {
            if sold.split(',').any(|label| label == event.label) {
                save.sell(event.prize.unwrap());
            }
        }
        eprintln!("waiting: {}", save.waiting(&disc));
        if std::env::var_os("GT4_RECEIVE").is_some() {
            eprintln!("missing: {:?}", save.missing(&disc));
            save.receive_missing(&disc);
        }
        if std::env::var_os("GT4_BLACK").is_some() {
            eprintln!("black cars missing: {:?}", save.missing_black(&disc));
            save.receive_black(&disc);
        }
        write_gt4(&out, &root, Some(5), &dir, &save).unwrap();
        let edits = fs::read_to_string(root.join(edits::FILE)).unwrap_or_default();
        fs::write(out.with_extension("edits.txt"), edits).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    /// Edits a copy of the player's card when `GT4_CARD` and `GT4_ISO` name them (`cargo test --
    /// --ignored`): the credits, the day and B-1's medal change, the other saves and every other
    /// file stay byte for byte, and only the two files' pages change.
    #[test]
    #[ignore]
    fn edits_the_gt4_save_in_place() {
        let root = scratch("gt4-edit");
        let card = root.join("memcard.ps2");
        fs::copy(std::env::var("GT4_CARD").expect("GT4_CARD"), &card).unwrap();
        let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
        let licenses = gt4::disc::read(Path::new(&iso)).unwrap().licenses;
        let before = fs::read(&card).unwrap();
        let (dir, mut save) = read_gt4(&card).unwrap().unwrap();
        let b1 = &licenses[0].tests[0];
        save.set_credits(12_345_678);
        save.set_days(save.days() + 400);
        save.set_medal(b1, gt4::Medal::Silver, (2026, 12, 2));
        let backup = write_gt4(&card, &root, Some(5), &dir, &save)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(&backup).unwrap(), before);
        let after = fs::read(&card).unwrap();
        let (_, again) = read_gt4(&card).unwrap().unwrap();
        assert_eq!(again.credits(), 12_345_678);
        assert_eq!(again.days(), save.days());
        assert_eq!(again.medal(b1), gt4::Medal::Silver);
        eprint!("{}", fs::read_to_string(root.join(edits::FILE)).unwrap());
        let (old, new) = (saves_in(&before).unwrap(), saves_in(&after).unwrap());
        assert_eq!(old.len(), new.len());
        for (o, n) in old.iter().zip(&new) {
            for (fo, fnew) in o.files.iter().zip(&n.files) {
                let edited =
                    o.name == gt4::FOLDER && (fo.name == gt4::FOLDER || fo.name == gt4::GARAGE);
                assert!(edited || fo == fnew, "{}/{} changed", o.name, fo.name);
            }
            assert_eq!(
                (&o.name, o.mode, o.created, o.modified),
                (&n.name, n.mode, n.created, n.modified)
            );
        }
        let pages = (0..PAGES)
            .filter(|p| before[p * PAGE..(p + 1) * PAGE] != after[p * PAGE..(p + 1) * PAGE])
            .count();
        eprintln!("{pages} pages changed, backup {}", backup.display());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn backup_names_carry_the_kind_and_sort_by_time() {
        assert_eq!(Kind::of("memcard-20261127-140903.ps2"), None);
        assert_eq!(Kind::of("memcard-20261127-140903-2.ps2"), None);
        assert_eq!(
            Kind::of("memcard-20261127-140903-save.ps2"),
            Some(Kind::Save)
        );
        assert_eq!(
            Kind::of("memcard-20261127-140903-3-restore.ps2"),
            Some(Kind::Restore)
        );
        assert_eq!(
            Kind::of("memcard-20261127-140903-card.ps2"),
            Some(Kind::Card)
        );
        assert!(
            order("memcard-20261127-140903-2-save.ps2") > order("memcard-20261127-140903-save.ps2")
        );
        assert!(order("memcard-20261127-140903.ps2") > order("memcard-20261127-140859-9.ps2"));
    }

    #[test]
    fn same_card_is_not_backed_up_twice() {
        let root = scratch("same");
        let card = root.join("memcard.ps2");
        fs::write(&card, b"first").unwrap();
        let one = backup(&card, &root, None, Some(5)).unwrap();
        assert!(one.new);
        let again = backup(&card, &root, Some(Kind::Save), Some(5)).unwrap();
        assert_eq!(
            again,
            Made {
                path: one.path.clone(),
                new: false
            }
        );
        fs::write(&card, b"second").unwrap();
        assert!(backup(&card, &root, None, Some(5)).unwrap().new);
        assert_eq!(backups(&root).len(), 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn limit_drops_only_the_oldest_automatic_backups() {
        let root = scratch("limit");
        let card = root.join("memcard.ps2");
        fs::write(&card, b"manual").unwrap();
        let manual = backup(&card, &root, None, Some(2)).unwrap().path;
        let mut kept = Vec::new();
        for i in 0..4 {
            fs::write(&card, format!("auto {i}")).unwrap();
            kept.push(
                backup(&card, &root, Some(Kind::Save), Some(2))
                    .unwrap()
                    .path,
            );
        }
        let list = backups(&root);
        let paths: Vec<&PathBuf> = list.iter().map(|b| &b.path).collect();
        assert_eq!(paths, [&kept[3], &kept[2], &manual]);
        assert_eq!(list[0].kind, Some(Kind::Save));
        assert_eq!(list[2].kind, None);
        // Lowering the limit drops more; None keeps the rest.
        assert_eq!(prune(&root, Some(1)).unwrap(), 1);
        assert_eq!(prune(&root, None).unwrap(), 0);
        assert_eq!(backups(&root).len(), 2);
        fs::remove_dir_all(&root).unwrap();
    }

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
