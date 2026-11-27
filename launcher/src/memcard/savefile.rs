//! Saves exported by PS2 save tools, read into [`SaveDir`]s (#179): EMS/uLaunchELF
//! (`.psu`), Action Replay MAX (`.max`), CodeBreaker (`.cbs`), SharkPort and X-Port
//! (`.sps`, `.xps`), and a whole PCSX2 card (`.ps2`), whose save directories are
//! taken as they are. The layouts follow Ross Ridge's mymc (public domain).

use std::io::Read;
use std::path::Path;

use prep::i18n::t;
use prep::tr;

use super::write::now;
use super::{CARD_BYTES, DATA, DIRECTORY, EXISTS, FILE, MAGIC, SaveDir, SaveFile, lzari};

/// The extensions the file dialog offers.
pub const EXTENSIONS: [&str; 6] = ["psu", "max", "cbs", "xps", "sps", "ps2"];

const MAX_MAGIC: &[u8] = b"Ps2PowerSave";
const SPS_MAGIC: &[u8] = b"\x0d\0\0\0SharkPortSave";
const CBS_MAGIC: &[u8] = b"CFU\0";
/// Modes mymc gives where the format keeps none: `rwx`, 0x400 and "exists".
const DIR_MODE: u16 = 0x8427;
const FILE_MODE: u16 = 0x8417;

pub fn read(path: &Path) -> Result<Vec<SaveDir>, String> {
    let data = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    parse(&data)
}

/// Recognises the format by its contents; `.psu` has no magic, so it comes last.
pub fn parse(data: &[u8]) -> Result<Vec<SaveDir>, String> {
    let saves = if data.starts_with(MAX_MAGIC) {
        vec![max(data)?]
    } else if data.starts_with(SPS_MAGIC) {
        vec![sharkport(data)?]
    } else if data.starts_with(CBS_MAGIC) {
        vec![codebreaker(data)?]
    } else if data.starts_with(MAGIC) || data.len() == CARD_BYTES {
        super::saves_in(data)?
    } else if looks_like_psu(data) {
        vec![psu(data)?]
    } else {
        return Err(t(
            "formato não reconhecido: o launcher lê .psu, .max, .cbs, .xps, .sps e cards .ps2 do PCSX2",
            "unknown format: the launcher reads .psu, .max, .cbs, .xps, .sps and PCSX2 .ps2 cards",
        )
        .into());
    };
    Ok(saves)
}

/// Keeps the directories of the installed disc, `B?SCUS-97328…`: the game reads
/// no other, so another region's or game's save is refused here with its name.
pub fn for_installed_game(saves: Vec<SaveDir>) -> Result<Vec<SaveDir>, String> {
    let serial = prep::disc::SERIAL;
    let (ours, others): (Vec<_>, Vec<_>) = saves.into_iter().partition(|save| {
        save.name
            .get(2..)
            .is_some_and(|rest| rest.starts_with(serial))
    });
    if !ours.is_empty() {
        return Ok(ours);
    }
    if others.is_empty() {
        return Err(t(
            "o arquivo não tem nenhum save",
            "the file has no save in it",
        )
        .into());
    }
    let names = others
        .iter()
        .map(|s| s.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(tr!(
        "{names} não é save do Gran Turismo 4 americano ({serial}), o único que o jogo instalado lê. Saves europeus e japoneses não servem.",
        "{names} is not a save of the US Gran Turismo 4 ({serial}), the only one the installed game reads. European and Japanese saves do not work."
    ))
}

fn truncated() -> String {
    t(
        "o arquivo de save está truncado",
        "the save file is truncated",
    )
    .into()
}

/// A cursor over the file that reports a truncated file instead of panicking.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(truncated)?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn date(&mut self) -> Result<[u8; 8], String> {
        Ok(self.take(8)?.try_into().unwrap())
    }
}

fn zero_terminated(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// A date the tool left empty becomes now, as mymc does.
fn date_or_now(date: [u8; 8]) -> [u8; 8] {
    if date[4] == 0 || date[5] == 0 {
        now()
    } else {
        date
    }
}

fn is_dir(mode: u16) -> bool {
    mode & (DIRECTORY | FILE | EXISTS) == DIRECTORY | EXISTS
}

fn is_file(mode: u16) -> bool {
    mode & (DIRECTORY | FILE | EXISTS) == FILE | EXISTS
}

fn subdirectory() -> String {
    t(
        "o save tem uma subpasta, e saves de PS2 não têm",
        "the save has a subdirectory, which PS2 saves do not have",
    )
    .into()
}

/// A raw directory entry: mode, length, created, modified, name.
fn dirent(bytes: &[u8]) -> (u16, u32, [u8; 8], [u8; 8], String) {
    (
        u16::from_le_bytes([bytes[0], bytes[1]]),
        u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
        bytes[0x08..0x10].try_into().unwrap(),
        bytes[0x18..0x20].try_into().unwrap(),
        zero_terminated(&bytes[0x40..0x60]),
    )
}

fn looks_like_psu(data: &[u8]) -> bool {
    data.len() >= 3 * DATA && (0..3).all(|i| is_dir(dirent(&data[i * DATA..]).0))
}

/// EMS: the card's own directory entries, each file's data padded to 1 KiB.
fn psu(data: &[u8]) -> Result<SaveDir, String> {
    let mut b = Bytes::new(data);
    let (mode, length, created, modified, name) = dirent(b.take(DATA)?);
    let dot = dirent(b.take(DATA)?).0;
    let dotdot = dirent(b.take(DATA)?).0;
    if !is_dir(mode) || !is_dir(dot) || !is_dir(dotdot) || length < 2 {
        return Err(t("não é um save .psu", "not a .psu save").into());
    }
    let mut files = Vec::new();
    for _ in 2..length {
        let (mode, length, created, modified, name) = dirent(b.take(DATA)?);
        if !is_file(mode) {
            return Err(subdirectory());
        }
        let length = length as usize;
        files.push(SaveFile {
            name,
            mode,
            created,
            modified,
            data: b.take(length)?.to_vec(),
        });
        // The last file's padding is sometimes left out.
        let pad = length.next_multiple_of(1024) - length;
        b.at = (b.at + pad).min(data.len());
    }
    Ok(SaveDir {
        name,
        mode,
        created,
        modified,
        files,
    })
}

/// Action Replay MAX: a header with the directory's name, then LZARI-compressed
/// files, each a length and a 32-byte name, aligned to 8 bytes past 16.
fn max(data: &[u8]) -> Result<SaveDir, String> {
    let mut b = Bytes::new(data);
    b.take(12)?; // magic
    b.u32()?; // CRC
    let name = zero_terminated(b.take(32)?);
    b.take(32)?; // icon.sys title
    let packed_len = b.u32()? as usize;
    let count = b.u32()?;
    let length = b.u32()? as usize;
    // Some tools put the uncompressed size where the compressed one goes.
    let packed = if packed_len == length {
        &data[b.at..]
    } else {
        b.take(packed_len.checked_sub(4).ok_or_else(truncated)?)?
    };
    if length > 64 << 20 {
        return Err(truncated());
    }
    let raw = lzari::decode(packed, length);
    let date = now();
    let mut r = Bytes::new(&raw);
    let mut files = Vec::new();
    for _ in 0..count {
        let size = r.u32()? as usize;
        let name = zero_terminated(r.take(32)?);
        files.push(SaveFile {
            name,
            mode: FILE_MODE,
            created: date,
            modified: date,
            data: r.take(size)?.to_vec(),
        });
        r.at = (r.at + 8).next_multiple_of(16) - 8;
    }
    Ok(SaveDir {
        name,
        mode: DIR_MODE,
        created: date,
        modified: date,
        files,
    })
}

/// CodeBreaker: a header, then the files RC4-encrypted (with a fixed state) and
/// zlib-compressed, each behind a 64-byte header.
fn codebreaker(data: &[u8]) -> Result<SaveDir, String> {
    let mut b = Bytes::new(data);
    b.take(4)?; // magic
    b.u32()?;
    let header_len = b.u32()? as usize;
    if header_len < 92 + 32 {
        return Err(t("não é um save .cbs", "not a .cbs save").into());
    }
    let unpacked_len = b.u32()? as usize;
    b.u32()?; // file length, either the whole file's or the body's
    let name = zero_terminated(b.take(32)?);
    let created = date_or_now(b.date()?);
    let modified = date_or_now(b.date()?);
    b.take(8)?;
    let mode = b.u32()? as u16;
    let mode = if is_dir(mode | EXISTS) {
        mode
    } else {
        DIR_MODE
    };
    b.at = header_len;
    let mut body = b.take(data.len().saturating_sub(header_len))?.to_vec();
    rc4(&mut body);
    if unpacked_len > 64 << 20 {
        return Err(truncated());
    }
    let mut raw = Vec::with_capacity(unpacked_len);
    flate2::read::ZlibDecoder::new(&body[..])
        .take(unpacked_len as u64)
        .read_to_end(&mut raw)
        .map_err(|error| {
            tr!(
                "o .cbs não descomprime: {error}",
                "the .cbs does not decompress: {error}"
            )
        })?;
    let mut r = Bytes::new(&raw);
    let mut files = Vec::new();
    while r.at < raw.len() {
        let created = date_or_now(r.date()?);
        let modified = date_or_now(r.date()?);
        let size = r.u32()? as usize;
        let mode = r.u16()?;
        r.take(10)?;
        let name = zero_terminated(r.take(32)?);
        if !is_file(mode) {
            return Err(subdirectory());
        }
        files.push(SaveFile {
            name,
            mode,
            created,
            modified,
            data: r.take(size)?.to_vec(),
        });
    }
    Ok(SaveDir {
        name,
        mode,
        created,
        modified,
        files,
    })
}

/// SharkPort and X-Port: three length-prefixed strings, then 98-byte entry
/// headers with byte-swapped modes, each file's data after its header.
fn sharkport(data: &[u8]) -> Result<SaveDir, String> {
    let mut b = Bytes::new(data);
    b.take(SPS_MAGIC.len())?;
    b.u32()?; // save type
    for _ in 0..3 {
        // directory name, date, comment
        let len = b.u32()? as usize;
        b.take(len)?;
    }
    b.u32()?; // body length
    // name, length (bytes, or entries for the directory), mode, created, modified
    type Entry = (String, u32, u16, [u8; 8], [u8; 8]);
    let entry = |b: &mut Bytes| -> Result<Entry, String> {
        let header_len = b.u16()? as usize;
        if header_len < 98 {
            return Err(truncated());
        }
        let name = zero_terminated(b.take(64)?);
        let length = b.u32()?;
        b.take(8)?;
        let mode = b.u16()?.swap_bytes();
        b.take(2)?;
        let created = b.date()?;
        let modified = b.date()?;
        b.take(header_len - 98)?;
        Ok((name, length, mode, created, modified))
    };
    let (name, count, mode, created, modified) = entry(&mut b)?;
    if !is_dir(mode) || count < 2 {
        return Err(t("não é um save .sps/.xps", "not a .sps/.xps save").into());
    }
    let mut files = Vec::new();
    for _ in 2..count {
        let (name, length, mode, created, modified) = entry(&mut b)?;
        if !is_file(mode) {
            return Err(subdirectory());
        }
        files.push(SaveFile {
            name,
            mode,
            created,
            modified,
            data: b.take(length as usize)?.to_vec(),
        });
    }
    Ok(SaveDir {
        name,
        mode,
        created,
        modified,
        files,
    })
}

/// RC4 started from CodeBreaker's fixed state instead of a key schedule.
fn rc4(data: &mut [u8]) {
    let mut s = CBS_STATE;
    let (mut i, mut j) = (0u8, 0u8);
    for byte in data {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[i as usize]);
        s.swap(i as usize, j as usize);
        *byte ^= s[s[i as usize].wrapping_add(s[j as usize]) as usize];
    }
}

const CBS_STATE: [u8; 256] = [
    0x5f, 0x1f, 0x85, 0x6f, 0x31, 0xaa, 0x3b, 0x18, 0x21, 0xb9, 0xce, 0x1c, 0x07, 0x4c, 0x9c, 0xb4,
    0x81, 0xb8, 0xef, 0x98, 0x59, 0xae, 0xf9, 0x26, 0xe3, 0x80, 0xa3, 0x29, 0x2d, 0x73, 0x51, 0x62,
    0x7c, 0x64, 0x46, 0xf4, 0x34, 0x1a, 0xf6, 0xe1, 0xba, 0x3a, 0x0d, 0x82, 0x79, 0x0a, 0x5c, 0x16,
    0x71, 0x49, 0x8e, 0xac, 0x8c, 0x9f, 0x35, 0x19, 0x45, 0x94, 0x3f, 0x56, 0x0c, 0x91, 0x00, 0x0b,
    0xd7, 0xb0, 0xdd, 0x39, 0x66, 0xa1, 0x76, 0x52, 0x13, 0x57, 0xf3, 0xbb, 0x4e, 0xe5, 0xdc, 0xf0,
    0x65, 0x84, 0xb2, 0xd6, 0xdf, 0x15, 0x3c, 0x63, 0x1d, 0x89, 0x14, 0xbd, 0xd2, 0x36, 0xfe, 0xb1,
    0xca, 0x8b, 0xa4, 0xc6, 0x9e, 0x67, 0x47, 0x37, 0x42, 0x6d, 0x6a, 0x03, 0x92, 0x70, 0x05, 0x7d,
    0x96, 0x2f, 0x40, 0x90, 0xc4, 0xf1, 0x3e, 0x3d, 0x01, 0xf7, 0x68, 0x1e, 0xc3, 0xfc, 0x72, 0xb5,
    0x54, 0xcf, 0xe7, 0x41, 0xe4, 0x4d, 0x83, 0x55, 0x12, 0x22, 0x09, 0x78, 0xfa, 0xde, 0xa7, 0x06,
    0x08, 0x23, 0xbf, 0x0f, 0xcc, 0xc1, 0x97, 0x61, 0xc5, 0x4a, 0xe6, 0xa0, 0x11, 0xc2, 0xea, 0x74,
    0x02, 0x87, 0xd5, 0xd1, 0x9d, 0xb7, 0x7e, 0x38, 0x60, 0x53, 0x95, 0x8d, 0x25, 0x77, 0x10, 0x5e,
    0x9b, 0x7f, 0xd8, 0x6e, 0xda, 0xa2, 0x2e, 0x20, 0x4f, 0xcd, 0x8f, 0xcb, 0xbe, 0x5a, 0xe0, 0xed,
    0x2c, 0x9a, 0xd4, 0xe2, 0xaf, 0xd0, 0xa9, 0xe8, 0xad, 0x7a, 0xbc, 0xa8, 0xf2, 0xee, 0xeb, 0xf5,
    0xa6, 0x99, 0x28, 0x24, 0x6c, 0x2b, 0x75, 0x5d, 0xf8, 0xd3, 0x86, 0x17, 0xfb, 0xc0, 0x7b, 0xb3,
    0x58, 0xdb, 0xc7, 0x4b, 0xff, 0x04, 0x50, 0xe9, 0x88, 0x69, 0xc9, 0x2a, 0xab, 0xfd, 0x5b, 0x1b,
    0x8a, 0xd9, 0xec, 0x27, 0x44, 0x0e, 0x33, 0xc8, 0x6b, 0x93, 0x32, 0x48, 0xb6, 0x30, 0x43, 0xa5,
];

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const DATE: [u8; 8] = [0, 30, 15, 21, 3, 11, 0xEA, 0x07];

    fn gt4() -> SaveDir {
        let file = |name: &str, size: usize| SaveFile {
            name: name.into(),
            mode: 0x8497,
            created: DATE,
            modified: DATE,
            data: (0..size).map(|i| (i * 13 % 256) as u8).collect(),
        };
        SaveDir {
            name: "BASCUS-97328GAMEDATA".into(),
            mode: DIR_MODE,
            created: DATE,
            modified: DATE,
            files: vec![
                file("garage", 3000),
                file("icon.sys", 964),
                file("empty", 0),
            ],
        }
    }

    fn raw_entry(mode: u16, length: u32, name: &str) -> Vec<u8> {
        let mut e = vec![0u8; DATA];
        e[0..2].copy_from_slice(&mode.to_le_bytes());
        e[4..8].copy_from_slice(&length.to_le_bytes());
        e[0x08..0x10].copy_from_slice(&DATE);
        e[0x18..0x20].copy_from_slice(&DATE);
        e[0x40..0x40 + name.len()].copy_from_slice(name.as_bytes());
        e
    }

    #[test]
    fn reads_psu() {
        let save = gt4();
        let mut data = raw_entry(DIR_MODE, 5, &save.name);
        data.extend(raw_entry(DIR_MODE, 0, "."));
        data.extend(raw_entry(DIR_MODE, 0, ".."));
        for (i, file) in save.files.iter().enumerate() {
            data.extend(raw_entry(file.mode, file.data.len() as u32, &file.name));
            data.extend(&file.data);
            // The last file without its padding, as some tools write it.
            if i + 1 < save.files.len() {
                data.resize(
                    data.len() + file.data.len().next_multiple_of(1024) - file.data.len(),
                    0,
                );
            }
        }
        assert_eq!(parse(&data).unwrap(), vec![save]);
    }

    #[test]
    fn reads_sharkport() {
        let save = gt4();
        let header = |name: &str, length: u32, mode: u16| {
            let mut h = vec![0u8; 98];
            h[0..2].copy_from_slice(&98u16.to_le_bytes());
            h[2..2 + name.len()].copy_from_slice(name.as_bytes());
            h[66..70].copy_from_slice(&length.to_le_bytes());
            h[78..80].copy_from_slice(&mode.swap_bytes().to_le_bytes());
            h[82..90].copy_from_slice(&DATE);
            h[90..98].copy_from_slice(&DATE);
            h
        };
        let mut data = SPS_MAGIC.to_vec();
        data.extend(2u32.to_le_bytes());
        for s in [save.name.as_str(), "2026-11-03", "GT4"] {
            data.extend((s.len() as u32).to_le_bytes());
            data.extend(s.as_bytes());
        }
        data.extend(0u32.to_le_bytes());
        data.extend(header(&save.name, 5, DIR_MODE));
        for file in &save.files {
            data.extend(header(&file.name, file.data.len() as u32, file.mode));
            data.extend(&file.data);
        }
        data.extend([0; 4]); // checksum
        assert_eq!(parse(&data).unwrap(), vec![save]);
    }

    #[test]
    fn reads_codebreaker() {
        let save = gt4();
        let mut raw = Vec::new();
        for file in &save.files {
            raw.extend(DATE);
            raw.extend(DATE);
            raw.extend((file.data.len() as u32).to_le_bytes());
            raw.extend(file.mode.to_le_bytes());
            raw.extend([0; 10]);
            let mut name = [0u8; 32];
            name[..file.name.len()].copy_from_slice(file.name.as_bytes());
            raw.extend(name);
            raw.extend(&file.data);
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&raw).unwrap();
        let mut body = z.finish().unwrap();
        rc4(&mut body);
        let header_len = 92 + 32;
        let mut data = CBS_MAGIC.to_vec();
        data.extend(0x1F00u32.to_le_bytes());
        data.extend((header_len as u32).to_le_bytes());
        data.extend((raw.len() as u32).to_le_bytes());
        data.extend(((header_len + body.len()) as u32).to_le_bytes());
        let mut name = [0u8; 32];
        name[..save.name.len()].copy_from_slice(save.name.as_bytes());
        data.extend(name);
        data.extend(DATE);
        data.extend(DATE);
        data.extend([0; 8]);
        data.extend(u32::from(DIR_MODE).to_le_bytes());
        data.resize(header_len, 0);
        data.extend(body);
        assert_eq!(parse(&data).unwrap(), vec![save]);
    }

    #[test]
    fn reads_max() {
        let save = gt4();
        let mut raw = Vec::new();
        for file in &save.files {
            raw.extend((file.data.len() as u32).to_le_bytes());
            let mut name = [0u8; 32];
            name[..file.name.len()].copy_from_slice(file.name.as_bytes());
            raw.extend(name);
            raw.extend(&file.data);
            raw.resize((raw.len() + 8).next_multiple_of(16) - 8, 0);
        }
        let packed = lzari::encode_literals(&raw);
        let mut data = MAX_MAGIC.to_vec();
        data.extend(0u32.to_le_bytes());
        let mut name = [0u8; 32];
        name[..save.name.len()].copy_from_slice(save.name.as_bytes());
        data.extend(name);
        data.extend([0u8; 32]);
        data.extend((packed.len() as u32 + 4).to_le_bytes());
        data.extend((save.files.len() as u32).to_le_bytes());
        data.extend((raw.len() as u32).to_le_bytes());
        data.extend(&packed);
        let read = parse(&data).unwrap().remove(0);
        // MAX keeps neither modes nor dates: the files get mymc's mode and now.
        assert_eq!(read.name, save.name);
        assert_eq!(read.files.len(), 3);
        for (got, want) in read.files.iter().zip(&save.files) {
            assert_eq!(
                (&got.name, &got.data, got.mode),
                (&want.name, &want.data, FILE_MODE)
            );
        }
    }

    #[test]
    fn keeps_only_the_installed_game() {
        // Other tests switch the language: check only what does not depend on it.
        let mut other = gt4();
        other.name = "BESCES-51719GAMEDATA".into();
        assert_eq!(
            for_installed_game(vec![other.clone(), gt4()]).unwrap(),
            vec![gt4()]
        );
        assert!(
            for_installed_game(vec![other])
                .unwrap_err()
                .contains("BESCES-51719GAMEDATA")
        );
        assert!(for_installed_game(Vec::new()).is_err());
        assert!(parse(b"not a save").unwrap_err().contains(".psu"));
    }
}
