//! Reading GT4.VOL, the volume that holds the game's files (fonts, menus,
//! courses, cars), straight from the disc image.
//!
//! The layout is the one written down in GT4-revisited's `docs/FORMATS.md`
//! ("Volumes", MIT, https://github.com/matt-pulsipher/GT4-revisited); this is
//! our own reader of it.
//!
//! - The volume starts with a leftover table of contents (magic `0xACB990AD`,
//!   u16 2, u16 2) that the game does not read. The index it reads is on a
//!   later 0x800-byte page, found by its header (magic, u16 1, u16 3).
//! - The index is a header, a table of page ends (each XOR `0x14AC327A` times
//!   its position + 1) and the packed pages: raw DEFLATE streams that unpack
//!   to 0x800 bytes, every byte XOR 0x55.
//! - Entry pages (kind 0) hold key/value pairs: the key is the parent folder
//!   id (big endian) and the name, the value says folder (its id), file (page,
//!   time, size) or packed file (page, time, stored size, size).
//! - A file's data is at index start + (index pages + its page) x 0x800. A
//!   packed file is `C5 EE F7 FF`, minus its size as s32, then raw DEFLATE.

use std::collections::HashMap;

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

use crate::iso::{Entry, Image};
use crate::{Result, invalid};

pub const PAGE: u64 = 0x800;
const MAGIC: u32 = 0xACB9_90AD;
const END_KEY: u32 = 0x14AC_327A;
const PAGE_XOR: u8 = 0x55;
const PACKED: [u8; 4] = [0xC5, 0xEE, 0xF7, 0xFF];
const ROOT: u32 = 1;
/// How many pages to look through for the index header (it is on page 0x2159
/// of the retail volumes).
const INDEX_SEARCH: u64 = 1 << 16;
/// Pages read at a time while looking for the index.
const SEARCH_CHUNK: u64 = 512;
/// The largest unpacked file accepted (the biggest on the disc are tens of MB).
const MAX_FILE: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Path inside the volume, separated by `/`, with the case kept.
    pub path: String,
    /// Page of the data, counted from the end of the index.
    pub page: u32,
    /// Seconds since 1970.
    pub time: u32,
    /// Bytes on the disc.
    pub stored: u32,
    /// Bytes once unpacked (equal to `stored` when not packed).
    pub size: u32,
    pub packed: bool,
}

pub struct Volume<'a> {
    image: &'a Image,
    entry: Entry,
    /// Byte offset of the index inside the volume.
    index: u64,
    /// Pages the index takes.
    index_pages: u64,
    files: Vec<File>,
}

impl<'a> Volume<'a> {
    /// Opens `GT4.VOL` of the disc.
    pub fn open(image: &'a Image) -> Result<Volume<'a>> {
        let entry = image.find("GT4.VOL")?.ok_or_else(|| {
            invalid(crate::i18n::t(
                "o disco não tem GT4.VOL",
                "the disc has no GT4.VOL",
            ))
        })?;
        Volume::open_entry(image, entry)
    }

    /// Opens a volume file of the disc.
    pub fn open_entry(image: &'a Image, entry: Entry) -> Result<Volume<'a>> {
        let (index, header) = find_index(image, &entry)?;
        let size = u32_le(&header, 0x08) as u64;
        let index_pages = u32_le(&header, 0x0C) as u64;
        let page_size = u16_le(&header, 0x10) as u64;
        let count = u16_le(&header, 0x12) as usize;
        if page_size != PAGE
            || size < 0x40 + (count as u64 + 1) * 4
            || size > index_pages * PAGE
            || index + index_pages * PAGE > entry.size
        {
            return Err(bad_index(format!(
                "size {size}, {index_pages} pages, page size {page_size}, {count} packed pages"
            )));
        }
        let mut bytes = vec![0; size as usize];
        image.read_at(&entry, index, &mut bytes)?;
        let ends: Vec<usize> = (0..=count)
            .map(|i| (u32_le(&bytes, 0x40 + i * 4) ^ END_KEY.wrapping_mul(i as u32 + 1)) as usize)
            .collect();
        let mut pages = Vec::with_capacity(count);
        for i in 0..count {
            let stream = bytes
                .get(ends[i]..ends[i + 1])
                .ok_or_else(|| bad_index(format!("page {i} at {}..{}", ends[i], ends[i + 1])))?;
            pages.push(unpack_page(stream).ok_or_else(|| bad_index(format!("page {i}")))?);
        }
        let files = list(&pages)?;
        Ok(Volume {
            image,
            entry,
            index,
            index_pages,
            files,
        })
    }

    /// Every file, sorted by path.
    pub fn files(&self) -> &[File] {
        &self.files
    }

    /// Looks for a file by its path, case-insensitively.
    pub fn find(&self, path: &str) -> Option<&File> {
        let path = path.trim_matches('/');
        self.files
            .iter()
            .find(|file| file.path.eq_ignore_ascii_case(path))
    }

    /// The file's bytes, unpacked.
    pub fn read(&self, file: &File) -> Result<Vec<u8>> {
        let offset = self.index + (self.index_pages + file.page as u64) * PAGE;
        if offset + file.stored as u64 > self.entry.size {
            return Err(bad_file(file, "past the end of the volume"));
        }
        let mut stored = vec![0; file.stored as usize];
        self.image.read_at(&self.entry, offset, &mut stored)?;
        if !file.packed {
            return Ok(stored);
        }
        if stored.len() < 8 || stored[..4] != PACKED {
            return Err(bad_file(file, "no packed-file header"));
        }
        let size = (i32::from_le_bytes(stored[4..8].try_into().unwrap()) as i64).unsigned_abs();
        if size != file.size as u64 {
            return Err(bad_file(
                file,
                &format!("header says {size} bytes, index says {}", file.size),
            ));
        }
        let data =
            miniz_oxide::inflate::decompress_to_vec_with_limit(&stored[8..], file.size as usize)
                .map_err(|error| bad_file(file, &format!("{error:?}")))?;
        if data.len() != file.size as usize {
            return Err(bad_file(file, &format!("unpacked to {} bytes", data.len())));
        }
        Ok(data)
    }
}

/// The index's byte offset in the volume and its first page.
fn find_index(image: &Image, entry: &Entry) -> Result<(u64, Vec<u8>)> {
    let pages = (entry.size / PAGE).min(INDEX_SEARCH);
    let mut chunk = vec![0; (SEARCH_CHUNK * PAGE) as usize];
    // Page 0 is the leftover table of contents.
    let mut page = 1;
    while page < pages {
        let count = SEARCH_CHUNK.min(pages - page);
        let part = &mut chunk[..(count * PAGE) as usize];
        image.read_at(entry, page * PAGE, part)?;
        for (i, header) in part.as_chunks::<{ PAGE as usize }>().0.iter().enumerate() {
            if u32_le(header, 0) == MAGIC && u16_le(header, 4) == 1 && u16_le(header, 6) == 3 {
                return Ok(((page + i as u64) * PAGE, header.to_vec()));
            }
        }
        page += count;
    }
    Err(invalid(crate::tr!(
        "{}: índice não encontrado nas primeiras {pages} páginas",
        "{}: index not found in the first {pages} pages",
        entry.path
    )))
}

/// Unpacks one index page: raw DEFLATE to 0x800 bytes, then XOR 0x55. Most
/// streams have no end marker, so the page ends when the output is full.
fn unpack_page(stream: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0; PAGE as usize];
    let mut state = DecompressorOxide::new();
    let flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    let (status, _, written) = decompress(&mut state, stream, &mut out, 0, flags);
    // A full page with input left reads as "cannot make progress": it is done.
    let broken = matches!(status, TINFLStatus::Failed | TINFLStatus::BadParam);
    if broken || written != out.len() {
        return None;
    }
    out.iter_mut().for_each(|byte| *byte ^= PAGE_XOR);
    Some(out)
}

enum Value {
    Folder(u32),
    File(File),
}

/// Reads the entry pages into paths.
fn list(pages: &[Vec<u8>]) -> Result<Vec<File>> {
    let mut folders: HashMap<u32, (u32, String)> = HashMap::new();
    let mut files: Vec<(u32, File)> = Vec::new();
    for (number, page) in pages.iter().enumerate() {
        if u16_le(page, 0) != 0 {
            continue; // a search page
        }
        let items = u16_le(page, 2) as usize;
        if !items.is_multiple_of(2) || 0x0C + items * 4 > page.len() {
            return Err(bad_index(format!("page {number}: {items} items")));
        }
        for i in 0..items / 2 {
            let at = page.len() - (i + 1) * 8;
            let field = |n: usize| u16_le(page, at + n * 2) as usize;
            let (key, value) = (
                page.get(field(0)..field(0) + field(1)),
                page.get(field(2)..field(2) + field(3)),
            );
            let (Some(key), Some(value)) = (key, value) else {
                return Err(bad_index(format!(
                    "page {number}, entry {i}: outside the page"
                )));
            };
            if key.len() < 5 || value.is_empty() {
                return Err(bad_index(format!("page {number}, entry {i}: short")));
            }
            let parent = u32::from_be_bytes(key[..4].try_into().unwrap());
            let name = String::from_utf8_lossy(&key[4..]).into_owned();
            if name.is_empty() || name.contains('/') || name == ".." {
                return Err(bad_index(format!("page {number}: name {name:?}")));
            }
            match parse_value(value, name.clone()) {
                Some(Value::Folder(id)) => {
                    if folders.insert(id, (parent, name)).is_some() {
                        return Err(bad_index(format!("folder {id} twice")));
                    }
                }
                Some(Value::File(file)) => files.push((parent, file)),
                None => {
                    return Err(bad_index(format!(
                        "page {number}, entry {name:?}: value of kind {} and {} bytes",
                        value[0],
                        value.len()
                    )));
                }
            }
        }
    }
    let mut paths: HashMap<u32, String> = HashMap::new();
    let mut out = Vec::with_capacity(files.len());
    for (parent, mut file) in files {
        let folder = folder_path(parent, &folders, &mut paths)?;
        file.path = if folder.is_empty() {
            file.path
        } else {
            format!("{folder}/{}", file.path)
        };
        out.push(file);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn parse_value(value: &[u8], name: String) -> Option<Value> {
    let word = |n: usize| value.get(1 + n * 4..5 + n * 4).map(|w| u32_le(w, 0));
    match value[0] {
        0 => Some(Value::Folder(word(0)?)),
        1 => Some(Value::File(File {
            path: name,
            page: word(0)?,
            time: word(1)?,
            stored: word(2)?,
            size: word(2)?,
            packed: false,
        })),
        2 => Some(Value::File(File {
            path: name,
            page: word(0)?,
            time: word(1)?,
            stored: word(2)?,
            size: word(3).filter(|&size| size as u64 <= MAX_FILE)?,
            packed: true,
        })),
        _ => None,
    }
}

/// The folder's path from the root (the root itself is empty).
fn folder_path(
    id: u32,
    folders: &HashMap<u32, (u32, String)>,
    paths: &mut HashMap<u32, String>,
) -> Result<String> {
    let mut chain = Vec::new();
    let mut at = id;
    while at != ROOT && !paths.contains_key(&at) {
        let (parent, name) = folders
            .get(&at)
            .ok_or_else(|| bad_index(format!("unknown folder {at}")))?;
        if chain.len() > folders.len() {
            return Err(bad_index(format!("folder {id} is its own parent")));
        }
        chain.push((at, name.as_str()));
        at = *parent;
    }
    let mut path = if at == ROOT {
        String::new()
    } else {
        paths[&at].clone()
    };
    for (folder, name) in chain.into_iter().rev() {
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(name);
        paths.insert(folder, path.clone());
    }
    Ok(path)
}

fn bad_index(detail: String) -> crate::Error {
    invalid(crate::tr!(
        "índice do GT4.VOL inválido: {detail}",
        "invalid GT4.VOL index: {detail}"
    ))
}

fn bad_file(file: &File, detail: &str) -> crate::Error {
    invalid(crate::tr!(
        "{}: arquivo do GT4.VOL inválido: {detail}",
        "{}: invalid GT4.VOL file: {detail}",
        file.path
    ))
}

fn u16_le(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}

fn u32_le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}
