//! Writes save directories into a card image (#179): allocates clusters in the
//! FAT, writes the directory entries and the data, and recomputes the ECC of
//! every page it touches. The game's `mcman` checks that ECC when it reads, so
//! a page without it reads as damaged.
//!
//! The layout follows what GT4's own format and saves leave on a card in
//! `gt4-run` (checked on a real card on 2026-11-27): the superblock below, the
//! `.` entry of a save pointing back at its slot in the root, `..` with the same
//! mode as `.`, free FAT entries as `0x7FFFFFFF`.

use std::collections::BTreeSet;

use prep::i18n::t;
use prep::tr;

use super::{CARD_BYTES, DATA, DIRECTORY, EXISTS, FILE, Fs, Geometry, MAGIC, PAGE, PAGES, SaveDir};

/// FAT entry bits: in use, and the end of a chain.
const IN_USE: u32 = 0x8000_0000;
const CHAIN_END: u32 = 0xFFFF_FFFF;
const FREE: u32 = 0x7FFF_FFFF;
/// `rwx`, 0x400 and "exists" with the directory bit: the mode of `.` and `..`.
const DIR_MODE: u16 = 0x8427;
const ROOT_DOTDOT_MODE: u16 = 0xA426;

pub struct Writer {
    data: Vec<u8>,
    geometry: Geometry,
    root: u32,
    /// The whole FAT, by cluster relative to the allocatable area.
    fat: Vec<u32>,
    /// The absolute cluster of each FAT cluster, and the ones changed.
    fat_clusters: Vec<u32>,
    dirty: BTreeSet<usize>,
}

impl Writer {
    /// Opens a card image; an empty or unformatted one is formatted first.
    pub fn open(mut data: Vec<u8>) -> Result<Self, String> {
        if data.is_empty() || !data.starts_with(MAGIC) {
            data = format(now());
        }
        if data.len() != CARD_BYTES {
            return Err(tr!(
                "o card tem {} bytes, e não {CARD_BYTES}",
                "the card has {} bytes instead of {CARD_BYTES}",
                data.len()
            ));
        }
        let corrupt = || -> String {
            t(
                "o sistema de arquivos do card está corrompido",
                "the card's file system is corrupted",
            )
            .into()
        };
        let (geometry, root) = Fs { data: &data }.geometry().ok_or_else(corrupt)?;
        if geometry.cluster_bytes() < 2 * DATA
            || (geometry.alloc_offset as usize + geometry.alloc_end as usize)
                * geometry.pages_per_cluster
                > PAGES
        {
            return Err(corrupt());
        }
        let per = geometry.cluster_bytes() / 4;
        let ifc = cluster(&data, &geometry, geometry.ifc).ok_or_else(corrupt)?;
        let count = (geometry.alloc_end as usize).div_ceil(per);
        if count > per {
            return Err(corrupt());
        }
        let mut fat_clusters = Vec::with_capacity(count);
        let mut fat = Vec::with_capacity(count * per);
        for index in 0..count {
            let at = u32le(&ifc, index * 4);
            let bytes = cluster(&data, &geometry, at).ok_or_else(corrupt)?;
            fat_clusters.push(at);
            fat.extend((0..per).map(|i| u32le(&bytes, i * 4)));
        }
        Ok(Self {
            data,
            geometry,
            root,
            fat,
            fat_clusters,
            dirty: BTreeSet::new(),
        })
    }

    /// Writes `save` in the root; a directory of the same name is replaced. After an
    /// error the image may be half-changed: drop the writer.
    pub fn put(&mut self, save: &SaveDir) -> Result<(), String> {
        check_name(&save.name)?;
        for file in &save.files {
            check_name(&file.name)?;
        }
        let corrupt = || -> String {
            t(
                "o sistema de arquivos do card está corrompido",
                "the card's file system is corrupted",
            )
            .into()
        };
        let per_cluster = self.geometry.cluster_bytes() / DATA;
        let root_dot = self.entry(self.root, 0).ok_or_else(corrupt)?;
        let count = u32le(&root_dot, 4) as usize;
        let mut slot = None;
        let mut hole = None;
        for index in 2..count {
            let entry = self.entry(self.root, index).ok_or_else(corrupt)?;
            let mode = u16le(&entry, 0);
            if mode & EXISTS == 0 {
                hole.get_or_insert(index);
            } else if super::name(&entry) == save.name {
                if mode & DIRECTORY == 0 {
                    return Err(tr!(
                        "já há um arquivo chamado {} no card",
                        "there is already a file named {} on the card",
                        save.name
                    ));
                }
                self.remove(&entry).ok_or_else(corrupt)?;
                slot = Some(index);
            }
        }
        let slot = slot.or(hole);
        let grows_root = slot.is_none() && count.is_multiple_of(per_cluster);

        let cluster_bytes = self.geometry.cluster_bytes();
        let dir_clusters = (save.files.len() + 2).div_ceil(per_cluster);
        let file_clusters: usize = save
            .files
            .iter()
            .map(|f| f.data.len().div_ceil(cluster_bytes))
            .sum();
        let need = dir_clusters + file_clusters + usize::from(grows_root);
        let free = self.free_clusters();
        if need > free {
            let kib = |clusters: usize| clusters * cluster_bytes / 1024;
            return Err(tr!(
                "não cabe no card: {} precisa de {} KiB e há {} KiB livres",
                "it does not fit: {} needs {} KiB and the card has {} KiB free",
                save.name,
                kib(need),
                kib(free)
            ));
        }

        let index = slot.unwrap_or(count);
        let dir_chain = self.alloc(dir_clusters);
        let dir_first = dir_chain[0];
        let mut entries = vec![
            entry(
                DIR_MODE,
                0,
                save.created,
                self.root,
                index as u32,
                save.created,
                ".",
            ),
            entry(DIR_MODE, 0, save.created, 0, 0, save.created, ".."),
        ];
        for file in &save.files {
            let chain = self.alloc(file.data.len().div_ceil(cluster_bytes));
            for (cluster, chunk) in chain.iter().zip(file.data.chunks(cluster_bytes)) {
                let mut bytes = chunk.to_vec();
                bytes.resize(cluster_bytes, 0);
                self.write_cluster(self.geometry.alloc_offset + cluster, &bytes);
            }
            entries.push(entry(
                (file.mode | EXISTS | FILE) & !DIRECTORY,
                file.data.len() as u32,
                file.created,
                chain.first().copied().unwrap_or(CHAIN_END),
                0,
                file.modified,
                &file.name,
            ));
        }
        for (cluster, chunk) in dir_chain.iter().zip(entries.chunks(per_cluster)) {
            let mut bytes = vec![0u8; cluster_bytes];
            for (i, e) in chunk.iter().enumerate() {
                bytes[i * DATA..(i + 1) * DATA].copy_from_slice(e);
            }
            self.write_cluster(self.geometry.alloc_offset + cluster, &bytes);
        }
        let mode = (save.mode | EXISTS | DIRECTORY) & !FILE;
        let dir_entry = entry(
            mode,
            (save.files.len() + 2) as u32,
            save.created,
            dir_first,
            0,
            save.modified,
            &save.name,
        );
        if slot.is_none() {
            if grows_root {
                let last = *self.chain(self.root).ok_or_else(corrupt)?.last().unwrap();
                let new = self.alloc(1)[0];
                self.set_fat(last, IN_USE | new);
                self.write_cluster(self.geometry.alloc_offset + new, &vec![0u8; cluster_bytes]);
            }
            let mut root_dot = root_dot;
            root_dot[4..8].copy_from_slice(&(count as u32 + 1).to_le_bytes());
            self.set_entry(self.root, 0, &root_dot)
                .ok_or_else(corrupt)?;
        }
        self.set_entry(self.root, index, &dir_entry)
            .ok_or_else(corrupt)?;
        Ok(())
    }

    /// The card with the FAT written back.
    pub fn finish(mut self) -> Vec<u8> {
        let per = self.geometry.cluster_bytes() / 4;
        for index in std::mem::take(&mut self.dirty) {
            let bytes: Vec<u8> = self.fat[index * per..(index + 1) * per]
                .iter()
                .flat_map(|e| e.to_le_bytes())
                .collect();
            self.write_cluster(self.fat_clusters[index], &bytes);
        }
        self.data
    }

    /// Frees the files and the directory of a root entry.
    fn remove(&mut self, dir: &[u8]) -> Option<()> {
        let first = u32le(dir, 0x10);
        for index in 2..u32le(dir, 4) as usize {
            let file = self.entry(first, index)?;
            if u16le(&file, 0) & EXISTS != 0 && u32le(&file, 4) > 0 {
                for cluster in self.chain(u32le(&file, 0x10))? {
                    self.set_fat(cluster, FREE);
                }
            }
        }
        for cluster in self.chain(first)? {
            self.set_fat(cluster, FREE);
        }
        Some(())
    }

    fn free_clusters(&self) -> usize {
        self.fat[..self.geometry.alloc_end as usize]
            .iter()
            .filter(|&&e| e & IN_USE == 0)
            .count()
    }

    /// Takes `n` free clusters, lowest first, and links them; the caller checked
    /// that there are enough.
    fn alloc(&mut self, n: usize) -> Vec<u32> {
        let chain: Vec<u32> = (0..self.geometry.alloc_end)
            .filter(|&c| self.fat[c as usize] & IN_USE == 0)
            .take(n)
            .collect();
        for (i, &cluster) in chain.iter().enumerate() {
            let next = chain.get(i + 1).map_or(CHAIN_END, |&next| IN_USE | next);
            self.set_fat(cluster, next);
        }
        chain
    }

    fn set_fat(&mut self, cluster: u32, value: u32) {
        self.fat[cluster as usize] = value;
        self.dirty
            .insert(cluster as usize / (self.geometry.cluster_bytes() / 4));
    }

    fn chain(&self, first: u32) -> Option<Vec<u32>> {
        let mut chain = vec![first];
        let mut current = first;
        loop {
            let entry = *self.fat.get(current as usize)?;
            if entry & IN_USE == 0 {
                return None;
            }
            let next = entry & !IN_USE;
            // `0xFFFFFFFF` ends the chain.
            if next == CHAIN_END & !IN_USE {
                return Some(chain);
            }
            if chain.len() > self.geometry.alloc_end as usize {
                return None;
            }
            chain.push(next);
            current = next;
        }
    }

    /// Where entry `index` of the directory that starts at `first` is: the
    /// absolute cluster and the offset in it.
    fn entry_at(&self, first: u32, index: usize) -> Option<(u32, usize)> {
        let per_cluster = self.geometry.cluster_bytes() / DATA;
        let cluster = *self.chain(first)?.get(index / per_cluster)?;
        Some((
            self.geometry.alloc_offset + cluster,
            index % per_cluster * DATA,
        ))
    }

    fn entry(&self, first: u32, index: usize) -> Option<Vec<u8>> {
        let (at, offset) = self.entry_at(first, index)?;
        let bytes = cluster(&self.data, &self.geometry, at)?;
        Some(bytes[offset..offset + DATA].to_vec())
    }

    fn set_entry(&mut self, first: u32, index: usize, entry: &[u8]) -> Option<()> {
        let (at, offset) = self.entry_at(first, index)?;
        let mut bytes = cluster(&self.data, &self.geometry, at)?;
        bytes[offset..offset + DATA].copy_from_slice(entry);
        self.write_cluster(at, &bytes);
        Some(())
    }

    fn write_cluster(&mut self, at: u32, bytes: &[u8]) {
        let first = at as usize * self.geometry.pages_per_cluster;
        for (i, page) in bytes.chunks(DATA).enumerate() {
            write_page(&mut self.data, first + i, page);
        }
    }
}

/// Replaces the data of the file `file` in the root directory `dir` with `bytes` of the same
/// length, in place: only the pages whose bytes change are written (with their ECC); the entries
/// and the FAT stay as they are (#227).
pub fn overwrite(data: &mut [u8], dir: &str, file: &str, bytes: &[u8]) -> Result<(), String> {
    let corrupt = || -> String {
        t(
            "o sistema de arquivos do card está corrompido",
            "the card's file system is corrupted",
        )
        .into()
    };
    let fs = Fs { data };
    let (geometry, root) = fs.geometry().ok_or_else(corrupt)?;
    // A directory's entry count is its own entry's length (the root's, its "." entry's).
    let find = |first: u32, count: u32, name: &str, kind: u16| -> Result<Option<Vec<u8>>, String> {
        for index in 2..count as usize {
            let entry = fs.entry(&geometry, first, index).ok_or_else(corrupt)?;
            let mode = u16le(&entry, 0);
            if mode & EXISTS != 0 && mode & kind != 0 && super::name(&entry) == name {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    };
    let missing = || {
        tr!(
            "{}/{} não está no card",
            "{}/{} is not on the card",
            dir,
            file
        )
    };
    let dot = fs.entry(&geometry, root, 0).ok_or_else(corrupt)?;
    let folder = find(root, u32le(&dot, 4), dir, DIRECTORY)?.ok_or_else(missing)?;
    let entry = find(u32le(&folder, 0x10), u32le(&folder, 4), file, FILE)?.ok_or_else(missing)?;
    if u32le(&entry, 4) as usize != bytes.len() {
        return Err(tr!(
            "{}/{} mudaria de tamanho",
            "{}/{} would change its size",
            dir,
            file
        ));
    }
    let chain = fs
        .chain(&geometry, u32le(&entry, 0x10))
        .ok_or_else(corrupt)?;
    let per = geometry.pages_per_cluster;
    if chain.len() * per * DATA < bytes.len() {
        return Err(corrupt());
    }
    let offset = geometry.alloc_offset;
    for (n, chunk) in bytes.chunks(DATA).enumerate() {
        let page = (offset + chain[n / per]) as usize * per + n % per;
        let mut new = data[page * PAGE..page * PAGE + DATA].to_vec();
        new[..chunk.len()].copy_from_slice(chunk);
        if new[..] != data[page * PAGE..page * PAGE + DATA] {
            write_page(data, page, &new);
        }
    }
    Ok(())
}

fn cluster(data: &[u8], geometry: &Geometry, at: u32) -> Option<Vec<u8>> {
    let first = at as usize * geometry.pages_per_cluster;
    if first + geometry.pages_per_cluster > PAGES {
        return None;
    }
    Some(
        (first..first + geometry.pages_per_cluster)
            .flat_map(|page| data[page * PAGE..page * PAGE + DATA].iter().copied())
            .collect(),
    )
}

/// Writes a page's 512 bytes and its spare area: 3 bytes of ECC per 128 bytes,
/// then 4 zero bytes.
fn write_page(data: &mut [u8], page: usize, bytes: &[u8]) {
    let at = page * PAGE;
    data[at..at + DATA].copy_from_slice(bytes);
    for (i, chunk) in bytes.chunks(128).enumerate() {
        data[at + DATA + i * 3..at + DATA + i * 3 + 3].copy_from_slice(&ecc(chunk));
    }
    data[at + DATA + 12..at + PAGE].fill(0);
}

/// The Hamming code of 128 bytes the PS2 card keeps in the spare area: column
/// parity, then the line parity of the odd and of the even bits of the index.
fn ecc(chunk: &[u8]) -> [u8; 3] {
    const MASKS: [u8; 7] = [0x55, 0x33, 0x0F, 0x00, 0xAA, 0xCC, 0xF0];
    let parity = |b: u8| b.count_ones() & 1 == 1;
    let (mut column, mut line0, mut line1) = (0x77u8, 0x7Fu8, 0x7Fu8);
    for (i, &b) in chunk.iter().enumerate() {
        for (bit, &mask) in MASKS.iter().enumerate() {
            if parity(b & mask) {
                column ^= 1 << bit;
            }
        }
        if parity(b) {
            line0 ^= !(i as u8);
            line1 ^= i as u8;
        }
    }
    [column, line0 & 0x7F, line1 & 0x7F]
}

/// A 512-byte directory entry.
fn entry(
    mode: u16,
    length: u32,
    created: [u8; 8],
    cluster: u32,
    dir_entry: u32,
    modified: [u8; 8],
    name: &str,
) -> [u8; DATA] {
    let mut e = [0u8; DATA];
    e[0..2].copy_from_slice(&mode.to_le_bytes());
    e[4..8].copy_from_slice(&length.to_le_bytes());
    e[0x08..0x10].copy_from_slice(&created);
    e[0x10..0x14].copy_from_slice(&cluster.to_le_bytes());
    e[0x14..0x18].copy_from_slice(&dir_entry.to_le_bytes());
    e[0x18..0x20].copy_from_slice(&modified);
    e[0x40..0x40 + name.len()].copy_from_slice(name.as_bytes());
    e
}

fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 31
        || name == "."
        || name == ".."
        || name.contains(['/', '\0'])
    {
        return Err(tr!(
            "nome inválido no save: {name:?}",
            "invalid name in the save: {name:?}"
        ));
    }
    Ok(())
}

/// An 8 MiB card formatted the way GT4's format leaves it in `gt4-run`: 2-page
/// clusters, the indirect FAT at cluster 8, 32 FAT clusters, the allocatable
/// area from cluster 41 to 8176, erase blocks 1022 and 1023 kept for `mcman`'s
/// backups, and a root with only `.` and `..`.
pub fn format(now: [u8; 8]) -> Vec<u8> {
    let mut data = vec![0xFF; CARD_BYTES];
    let mut sb = [0u8; DATA];
    sb[..35].copy_from_slice(b"Sony PS2 Memory Card Format 1.2.0.0");
    let put16 =
        |sb: &mut [u8; DATA], at: usize, v: u16| sb[at..at + 2].copy_from_slice(&v.to_le_bytes());
    let put32 =
        |sb: &mut [u8; DATA], at: usize, v: u32| sb[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put16(&mut sb, 0x28, DATA as u16); // page length
    put16(&mut sb, 0x2A, 2); // pages per cluster
    put16(&mut sb, 0x2C, 16); // pages per erase block
    put16(&mut sb, 0x2E, 0xFF00);
    put32(&mut sb, 0x30, 8192); // clusters per card
    put32(&mut sb, 0x34, 41); // first allocatable cluster
    put32(&mut sb, 0x38, 8135); // allocatable clusters
    put32(&mut sb, 0x3C, 0); // root directory
    put32(&mut sb, 0x40, 1023); // backup erase blocks
    put32(&mut sb, 0x44, 1022);
    put32(&mut sb, 0x50, 8); // indirect FAT clusters
    sb[0xD0..0x150].fill(0xFF); // no bad erase blocks
    sb[0x150] = 2; // card type
    sb[0x151] = 0x2B; // card flags
    // What GT4's format writes after the flags, as read off a card it formatted.
    put32(&mut sb, 0x154, 0x400);
    put32(&mut sb, 0x158, 0x100);
    put32(&mut sb, 0x15C, 8);
    put32(&mut sb, 0x160, 0xFFFF_FFFF);
    put32(&mut sb, 0x170, 0x1F41);
    sb[0x17C..].fill(0xFF);
    write_page(&mut data, 0, &sb);
    for page in 1..16 {
        write_page(&mut data, page, &[0xFF; DATA]);
    }
    let cluster_bytes = 2 * DATA;
    let mut ifc = vec![0xFF; cluster_bytes];
    for i in 0..32u32 {
        ifc[i as usize * 4..i as usize * 4 + 4].copy_from_slice(&(9 + i).to_le_bytes());
    }
    let mut fat: Vec<u32> = (0..32 * 256)
        .map(|c| if c < 8135 { FREE } else { CHAIN_END })
        .collect();
    fat[0] = CHAIN_END; // the root
    let pages = |cluster: usize| cluster * 2;
    for (i, page) in ifc.chunks(DATA).enumerate() {
        write_page(&mut data, pages(8) + i, page);
    }
    let fat: Vec<u8> = fat.iter().flat_map(|e| e.to_le_bytes()).collect();
    for (i, page) in fat.chunks(DATA).enumerate() {
        write_page(&mut data, pages(9) + i, page);
    }
    let mut root = vec![0u8; cluster_bytes];
    root[..DATA].copy_from_slice(&entry(DIR_MODE, 2, now, 0, 0, now, "."));
    root[DATA..].copy_from_slice(&entry(ROOT_DOTDOT_MODE, 0, now, 0, 0, now, ".."));
    for (i, page) in root.chunks(DATA).enumerate() {
        write_page(&mut data, pages(41) + i, page);
    }
    data
}

/// The PS2's clock now: Japan time, as `[0, second, minute, hour, day, month, year]`.
pub fn now() -> [u8; 8] {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    sod(secs + 9 * 3600)
}

/// Seconds since 1970 (already in the wanted time zone) to a `sod`.
pub fn sod(secs: i64) -> [u8; 8] {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let year = (year as u16).to_le_bytes();
    [
        0,
        (rem % 60) as u8,
        (rem / 60 % 60) as u8,
        (rem / 3600) as u8,
        day as u8,
        month as u8,
        year[0],
        year[1],
    ]
}

fn u16le(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32le(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::super::{SaveFile, read, saves_in};
    use super::*;

    fn save(name: &str, sizes: &[usize]) -> SaveDir {
        let date = sod(1_793_708_130 + 9 * 3600);
        SaveDir {
            name: name.into(),
            mode: DIR_MODE,
            created: date,
            modified: date,
            files: sizes
                .iter()
                .enumerate()
                .map(|(i, &size)| SaveFile {
                    name: format!("file{i}"),
                    mode: 0x8497,
                    created: date,
                    modified: date,
                    data: (0..size).map(|b| (b * 7 + i) as u8).collect(),
                })
                .collect(),
        }
    }

    fn ecc_ok(data: &[u8], page: usize) -> bool {
        let at = page * PAGE;
        (0..4).all(|i| {
            ecc(&data[at + i * 128..at + (i + 1) * 128])
                == data[at + DATA + i * 3..at + DATA + i * 3 + 3]
        })
    }

    #[test]
    fn ecc_of_known_chunks() {
        // An erased chunk, as mcman writes it on the unused pages of a block.
        assert_eq!(ecc(&[0xFF; 128]), [0x77, 0x7F, 0x7F]);
        assert_eq!(ecc(&[0; 128]), [0x77, 0x7F, 0x7F]);
        // Bit 0 of byte 0: the column masks 0x55, 0x33 and 0x0F see it, and so
        // does the line parity of the complemented index.
        let mut chunk = [0u8; 128];
        chunk[0] = 1;
        assert_eq!(ecc(&chunk), [0x70, 0x00, 0x7F]);
    }

    #[test]
    fn formats_a_blank_card() {
        let data = format(sod(0));
        let card = read(&data).unwrap();
        assert!(card.formatted);
        assert!(card.saves.is_empty());
        assert_eq!(card.free_kib, 8134);
        assert!(ecc_ok(&data, 0) && ecc_ok(&data, 16) && ecc_ok(&data, 82));
    }

    #[test]
    fn puts_and_replaces_saves() {
        let mut writer = Writer::open(Vec::new()).unwrap();
        writer
            .put(&save("BASCUS-97328GAMEDATA", &[1_280_064, 9796, 964, 0]))
            .unwrap();
        writer.put(&save("BESLES-00000OTHER", &[100])).unwrap();
        let data = writer.finish();
        let dirs = saves_in(&data).unwrap();
        assert_eq!(dirs.len(), 2);
        assert_eq!(
            dirs[0],
            save("BASCUS-97328GAMEDATA", &[1_280_064, 9796, 964, 0])
        );
        assert_eq!(dirs[1], save("BESLES-00000OTHER", &[100]));

        // A smaller save of the same name takes its place and frees the rest.
        let before = read(&data).unwrap().free_kib;
        let mut writer = Writer::open(data).unwrap();
        writer.put(&save("BASCUS-97328GAMEDATA", &[2048])).unwrap();
        let data = writer.finish();
        let card = read(&data).unwrap();
        assert_eq!(card.saves.len(), 2);
        assert_eq!(card.saves[0].name, "BASCUS-97328GAMEDATA");
        // The old one took 3 directory clusters and 1251 + 10 + 1 of data; the new one 2 + 2.
        assert_eq!(card.free_kib, before + 3 + 1262 - 4);
        assert_eq!(
            saves_in(&data).unwrap()[0],
            save("BASCUS-97328GAMEDATA", &[2048])
        );
        // Every written page carries its ECC.
        for page in 0..PAGES {
            if data[page * PAGE + DATA..page * PAGE + PAGE] != [0xFF; 16] {
                assert!(ecc_ok(&data, page), "page {page}");
            }
        }
    }

    #[test]
    fn grows_the_root_and_refuses_what_does_not_fit() {
        let mut writer = Writer::open(Vec::new()).unwrap();
        for i in 0..5 {
            writer
                .put(&save(&format!("BASLUS-0000{i}"), &[10]))
                .unwrap();
        }
        assert!(
            writer
                .put(&save("BIG", &[9 * 1024 * 1024]))
                .unwrap_err()
                .contains("KiB")
        );
        let names: Vec<String> = saves_in(&writer.finish())
            .unwrap()
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(
            names,
            (0..5)
                .map(|i| format!("BASLUS-0000{i}"))
                .collect::<Vec<_>>()
        );
    }

    /// `GT4_CARD=<card.ps2> cargo test -- --ignored`: writes the card's own saves
    /// back over themselves in a copy, and checks they read back the same, with
    /// the ECC of every page right.
    #[test]
    #[ignore]
    fn rewrites_a_real_card() {
        let data = std::fs::read(std::env::var("GT4_CARD").unwrap()).unwrap();
        let saves = saves_in(&data).unwrap();
        assert!(!saves.is_empty());
        let free = read(&data).unwrap().free_kib;
        let mut writer = Writer::open(data).unwrap();
        for save in &saves {
            writer.put(save).unwrap();
        }
        let data = writer.finish();
        assert_eq!(saves_in(&data).unwrap(), saves);
        assert_eq!(read(&data).unwrap().free_kib, free);
        for page in 0..PAGES {
            if data[page * PAGE + DATA..page * PAGE + PAGE] != [0xFF; 16] {
                assert!(ecc_ok(&data, page), "page {page}");
            }
        }
        // The same saves on a card this module formats: `GT4_CARD_FRESH=<out.ps2>`
        // keeps it, for a game run that loads it.
        let mut writer = Writer::open(Vec::new()).unwrap();
        for save in &saves {
            writer.put(save).unwrap();
        }
        let fresh = writer.finish();
        assert_eq!(saves_in(&fresh).unwrap(), saves);
        if let Ok(out) = std::env::var("GT4_CARD_FRESH") {
            std::fs::write(out, &fresh).unwrap();
        }
    }

    #[test]
    fn sod_dates() {
        // 2026-11-03 21:15:30 in the zone already applied.
        assert_eq!(sod(1_793_740_530), [0, 30, 15, 21, 3, 11, 0xEA, 0x07]);
        assert_eq!(sod(0), [0, 0, 0, 0, 1, 1, 0xB2, 0x07]);
    }
}
