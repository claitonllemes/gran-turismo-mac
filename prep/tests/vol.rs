mod common;

use common::{Dir, layer, write};
use prep::iso::Image;
use prep::vol::{PAGE, Volume};

const MAGIC: u32 = 0xACB9_90AD;

/// One index entry: parent folder, name and value.
struct Item {
    parent: u32,
    name: &'static str,
    value: Vec<u8>,
}

fn folder(parent: u32, name: &'static str, id: u32) -> Item {
    let mut value = vec![0];
    value.extend(id.to_le_bytes());
    Item {
        parent,
        name,
        value,
    }
}

fn file(parent: u32, name: &'static str, page: u32, stored: u32, size: Option<u32>) -> Item {
    let mut value = vec![if size.is_some() { 2 } else { 1 }];
    for word in [page, 1_100_000_000, stored].into_iter().chain(size) {
        value.extend(word.to_le_bytes());
    }
    Item {
        parent,
        name,
        value,
    }
}

/// An entry page (kind 0) before the XOR and the packing.
fn entry_page(items: &[Item]) -> Vec<u8> {
    let mut page = vec![0u8; PAGE as usize];
    page[2..4].copy_from_slice(&((items.len() * 2) as u16).to_le_bytes());
    let mut at = 0x0C;
    for (i, item) in items.iter().enumerate() {
        let mut key = item.parent.to_be_bytes().to_vec();
        key.extend(item.name.as_bytes());
        let key_at = at;
        page[at..at + key.len()].copy_from_slice(&key);
        at += key.len();
        let value_at = at;
        page[at..at + item.value.len()].copy_from_slice(&item.value);
        at += item.value.len();
        let fields = [key_at, key.len(), value_at, item.value.len()];
        let end = page.len() - (i + 1) * 8;
        for (n, field) in fields.into_iter().enumerate() {
            page[end + n * 2..end + n * 2 + 2].copy_from_slice(&(field as u16).to_le_bytes());
        }
    }
    page
}

/// A volume: a leftover table of contents, one empty page, the index on page 2 and the data.
fn volume(pages: &[Vec<u8>], data: &[u8]) -> Vec<u8> {
    let mut packed: Vec<Vec<u8>> = pages
        .iter()
        .map(|page| {
            let xored: Vec<u8> = page.iter().map(|b| b ^ 0x55).collect();
            miniz_oxide::deflate::compress_to_vec(&xored, 6)
        })
        .collect();
    let table = 0x40 + (pages.len() + 1) * 4;
    let mut index = vec![0u8; table];
    index[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    index[4..8].copy_from_slice(&[1, 0, 3, 0]);
    index[0x10..0x12].copy_from_slice(&(PAGE as u16).to_le_bytes());
    index[0x12..0x14].copy_from_slice(&(pages.len() as u16).to_le_bytes());
    let mut end = table;
    for i in 0..=pages.len() {
        let key = 0x14AC_327Au32.wrapping_mul(i as u32 + 1);
        index[0x40 + i * 4..0x44 + i * 4].copy_from_slice(&(end as u32 ^ key).to_le_bytes());
        if i < pages.len() {
            end += packed[i].len();
        }
    }
    for page in packed.iter_mut() {
        index.append(page);
    }
    let size = index.len() as u32;
    let index_pages = (index.len() as u64).div_ceil(PAGE) as u32;
    index[8..12].copy_from_slice(&size.to_le_bytes());
    index[12..16].copy_from_slice(&index_pages.to_le_bytes());
    index.resize(index_pages as usize * PAGE as usize, 0);

    let mut out = vec![0u8; 2 * PAGE as usize];
    out[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    out[4..8].copy_from_slice(&[2, 0, 2, 0]);
    out.extend(index);
    out.extend(data);
    out
}

#[test]
fn lists_and_reads_files_in_folders() {
    let plain = b"FT01 plain font".to_vec();
    let text: Vec<u8> = (0..5000u32).flat_map(|i| (i % 7).to_le_bytes()).collect();
    let mut packed = vec![0xC5, 0xEE, 0xF7, 0xFF];
    packed.extend((-(text.len() as i32)).to_le_bytes());
    packed.extend(miniz_oxide::deflate::compress_to_vec(&text, 6));

    let mut data = plain.clone();
    data.resize(PAGE as usize, 0);
    data.extend(&packed);
    let pages = [
        entry_page(&[
            folder(1, "font", 2),
            folder(2, "sub", 3),
            file(2, "menu.fnt", 0, plain.len() as u32, None),
        ]),
        entry_page(&[
            file(
                3,
                "Packed.bin",
                1,
                packed.len() as u32,
                Some(text.len() as u32),
            ),
            file(1, "top.dat", 0, 4, None),
        ]),
    ];
    let iso = layer(
        "TEST",
        &Dir::default()
            .dir("IRX", Dir::default().file("A.IRX", "irx"))
            .file("GT4.VOL", volume(&pages, &data)),
    );
    let image = Image::open(write("volume.iso", &iso)).unwrap();
    let volume = Volume::open(&image).unwrap();

    let paths: Vec<&str> = volume.files().iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["font/menu.fnt", "font/sub/Packed.bin", "top.dat"]);

    let menu = volume.find("FONT/MENU.FNT").unwrap();
    assert!(!menu.packed);
    assert_eq!(volume.read(menu).unwrap(), plain);

    let packed_file = volume.find("font/sub/packed.bin").unwrap();
    assert!(packed_file.packed);
    assert_eq!(packed_file.size as usize, text.len());
    assert_eq!(volume.read(packed_file).unwrap(), text);

    assert_eq!(
        volume.read(volume.find("top.dat").unwrap()).unwrap(),
        b"FT01"
    );
    assert!(volume.find("font").is_none());
}

#[test]
fn search_pages_are_skipped() {
    let mut search = vec![0u8; PAGE as usize];
    search[0] = 1;
    search[2] = 0xFF; // nonsense the reader must not parse
    let pages = [search, entry_page(&[file(1, "a.bin", 0, 3, None)])];
    let iso = layer(
        "TEST",
        &Dir::default().file("GT4.VOL", volume(&pages, b"abc")),
    );
    let image = Image::open(write("volume-search.iso", &iso)).unwrap();
    let volume = Volume::open(&image).unwrap();
    assert_eq!(volume.files().len(), 1);
    assert_eq!(volume.read(&volume.files()[0]).unwrap(), b"abc");
}

#[test]
fn a_volume_without_index_is_an_error() {
    let mut data = vec![0u8; 4 * PAGE as usize];
    data[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    let iso = layer("TEST", &Dir::default().file("GT4.VOL", data));
    let image = Image::open(write("volume-empty.iso", &iso)).unwrap();
    assert!(Volume::open(&image).is_err());
}

/// Reads the player's disc (GT4 US, SCUS-97328) when `GT4_ISO` names it
/// (`cargo test -- --ignored`).
#[test]
#[ignore]
fn players_disc() {
    let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
    let image = Image::open(iso).unwrap();
    let volume = Volume::open(&image).unwrap();
    assert_eq!(volume.files().len(), 18_352);
    for name in ["menu", "race", "system"] {
        let font = volume.find(&format!("font/{name}.fnt")).unwrap();
        let data = volume.read(font).unwrap();
        assert_eq!(&data[..4], b"FT01", "{name}");
        assert_eq!(data.len(), font.size as usize);
    }
}
