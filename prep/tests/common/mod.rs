//! Builds small ISO 9660 images for the tests, without game data.

use std::path::PathBuf;

pub const SECTOR: usize = 2048;

#[derive(Default)]
pub struct Dir {
    pub files: Vec<(String, Vec<u8>)>,
    pub dirs: Vec<(String, Dir)>,
}

impl Dir {
    pub fn file(mut self, name: &str, data: impl Into<Vec<u8>>) -> Dir {
        self.files.push((name.to_string(), data.into()));
        self
    }

    pub fn dir(mut self, name: &str, dir: Dir) -> Dir {
        self.dirs.push((name.to_string(), dir));
        self
    }
}

/// One layer: 16 empty sectors, the primary descriptor, the terminator and then
/// the directories and files. The sectors are relative to the start of the layer.
pub fn layer(volume: &str, root: &Dir) -> Vec<u8> {
    let mut out = vec![0; 18 * SECTOR];
    let (lba, size) = place(root, &mut out, 18);
    let total = out.len() / SECTOR;
    let pvd = &mut out[16 * SECTOR..17 * SECTOR];
    pvd[..7].copy_from_slice(b"\x01CD001\x01");
    let mut name = [b' '; 32];
    name[..volume.len()].copy_from_slice(volume.as_bytes());
    pvd[40..72].copy_from_slice(&name);
    both(&mut pvd[80..88], total as u32);
    pvd[156..190].copy_from_slice(&record(&[0], lba, size, true));
    out[17 * SECTOR..17 * SECTOR + 7].copy_from_slice(b"\xffCD001\x01");
    out
}

/// Writes the directory (and everything below it) at the end of `out` and returns its sector
/// and size.
fn place(dir: &Dir, out: &mut Vec<u8>, parent: u32) -> (u32, u32) {
    let names: Vec<(String, bool)> = dir
        .dirs
        .iter()
        .map(|(n, _)| (n.clone(), true))
        .chain(dir.files.iter().map(|(n, _)| (format!("{n};1"), false)))
        .collect();
    let lengths: Vec<usize> = std::iter::once(34)
        .chain(std::iter::once(34))
        .chain(names.iter().map(|(n, _)| record_len(n.len())))
        .collect();
    let mut size = 0;
    for &length in &lengths {
        if size % SECTOR + length > SECTOR {
            size = size.next_multiple_of(SECTOR);
        }
        size += length;
    }
    let size = size.next_multiple_of(SECTOR);
    let lba = (out.len() / SECTOR) as u32;
    out.resize(out.len() + size, 0);

    let mut children = Vec::new();
    for (_, child) in &dir.dirs {
        children.push(place(child, out, lba));
    }
    for (_, data) in &dir.files {
        let at = (out.len() / SECTOR) as u32;
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(SECTOR), 0);
        children.push((at, data.len() as u32));
    }

    let mut records = vec![
        record(&[0], lba, size as u32, true),
        record(&[1], parent, SECTOR as u32, true),
    ];
    for ((name, is_dir), (at, length)) in names.iter().zip(&children) {
        records.push(record(name.as_bytes(), *at, *length, *is_dir));
    }
    let mut offset = lba as usize * SECTOR;
    let start = offset;
    for data in records {
        if (offset - start) % SECTOR + data.len() > SECTOR {
            offset = start + (offset - start).next_multiple_of(SECTOR);
        }
        out[offset..offset + data.len()].copy_from_slice(&data);
        offset += data.len();
    }
    (lba, size as u32)
}

fn record_len(name: usize) -> usize {
    (33 + name).next_multiple_of(2)
}

fn record(name: &[u8], lba: u32, size: u32, dir: bool) -> Vec<u8> {
    let mut data = vec![0; record_len(name.len())];
    data[0] = data.len() as u8;
    both(&mut data[2..10], lba);
    both(&mut data[10..18], size);
    data[25] = if dir { 2 } else { 0 };
    data[28] = 1;
    data[32] = name.len() as u8;
    data[33..33 + name.len()].copy_from_slice(name);
    data
}

fn both(out: &mut [u8], value: u32) {
    out[..4].copy_from_slice(&value.to_le_bytes());
    out[4..8].copy_from_slice(&value.to_be_bytes());
}

pub fn write(name: &str, data: &[u8]) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, data).unwrap();
    path
}
