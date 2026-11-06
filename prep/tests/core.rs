use prep::Error;
use prep::core_gt4::{Core, R5900_FLAGS, Segment};

/// Builds a CORE.GT4 with the given sections, in the same format as on the disc.
fn core_file(entry: u32, sections: &[(u32, &[u8])]) -> Vec<u8> {
    let mut image = Vec::new();
    for text in [&b"gt4"[..], b"build"] {
        image.extend_from_slice(&(text.len() as u16).to_le_bytes());
        image.extend_from_slice(text);
    }
    image.extend_from_slice(&(sections.len() as i32).to_le_bytes());
    image.extend_from_slice(&entry.to_le_bytes());
    for (address, data) in sections {
        image.extend_from_slice(&address.to_le_bytes());
        image.extend_from_slice(&(data.len() as u32).to_le_bytes());
        image.extend_from_slice(data);
    }
    pack(&image)
}

fn pack(image: &[u8]) -> Vec<u8> {
    let mut file = 0x1234u16.to_le_bytes().to_vec();
    file.extend_from_slice(&(image.len() as u32).to_le_bytes());
    file.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(image, 6));
    file
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}

#[test]
fn sections_are_sorted_and_merged() {
    let code: Vec<u8> = (0..64).collect();
    let file = core_file(
        0x0010_0008,
        &[
            (0x0020_0000, b"data"),
            (0x0010_0020, &code[0x20..0x30]), // dentro da primeira, bytes iguais
            (0x0010_0000, &code[..0x30]),
            (0x0010_0028, &[&code[0x28..0x30], &[0xaa; 8][..]].concat()), // estende a primeira
            (0x0020_0004, b"next"), // touching, not overlapping: stays separate
        ],
    );
    let core = Core::parse(&file).unwrap();
    assert_eq!(core.entry, 0x0010_0008);
    assert_eq!(
        core.segments,
        [
            Segment {
                address: 0x0010_0000,
                data: [&code[..0x30], &[0xaa; 8][..]].concat()
            },
            Segment {
                address: 0x0020_0000,
                data: b"data".to_vec()
            },
            Segment {
                address: 0x0020_0004,
                data: b"next".to_vec()
            },
        ]
    );
}

#[test]
fn elf_layout() {
    let core = Core {
        entry: 0x0010_0008,
        segments: vec![
            Segment {
                address: 0x0010_0000,
                data: vec![1; 0x101],
            },
            Segment {
                address: 0x0040_0000,
                data: vec![2; 3],
            },
        ],
    };
    let elf = core.elf();
    assert_eq!(&elf[..7], b"\x7fELF\x01\x01\x01");
    assert_eq!(u16_at(&elf, 16), 2); // ET_EXEC
    assert_eq!(u16_at(&elf, 18), 8); // EM_MIPS
    assert_eq!(u32_at(&elf, 24), 0x0010_0008);
    assert_eq!(u32_at(&elf, 28), 52);
    assert_eq!(u32_at(&elf, 36), R5900_FLAGS);
    assert_eq!(u16_at(&elf, 44), 2);

    let first = 52;
    let second = 52 + 32;
    assert_eq!(u32_at(&elf, first + 4), 0x1000);
    assert_eq!(u32_at(&elf, first + 8), 0x0010_0000);
    assert_eq!(u32_at(&elf, first + 16), 0x101);
    assert_eq!(u32_at(&elf, second + 4), 0x1180); // alinhado a 0x80
    assert_eq!(u32_at(&elf, second + 8), 0x0040_0000);
    assert_eq!(u32_at(&elf, second + 24), 7);
    assert_eq!(u32_at(&elf, second + 28), 0x80);
    assert_eq!(elf.len(), 0x1183);
    assert_eq!(&elf[0x1000..0x1101], &[1; 0x101][..]);
    assert!(elf[0x1101..0x1180].iter().all(|&b| b == 0));
    assert_eq!(&elf[0x1180..], &[2, 2, 2]);
}

#[test]
fn overlap_with_different_bytes() {
    let file = core_file(0, &[(0x1000, b"abcd"), (0x1002, b"XY")]);
    assert!(matches!(Core::parse(&file), Err(Error::Invalid(_))));
}

#[test]
fn size_in_header_must_match() {
    let mut file = core_file(0, &[(0x1000, b"abcd")]);
    let size = u32_at(&file, 2);
    file[2..6].copy_from_slice(&(size + 1).to_le_bytes());
    assert!(matches!(Core::parse(&file), Err(Error::Invalid(_))));
    file[2..6].copy_from_slice(&(size - 1).to_le_bytes());
    assert!(matches!(Core::parse(&file), Err(Error::Invalid(_))));
}

#[test]
fn not_deflate() {
    let mut file = vec![0, 0, 16, 0, 0, 0];
    file.extend_from_slice(&[0xff; 32]);
    assert!(matches!(Core::parse(&file), Err(Error::Invalid(_))));
    assert!(matches!(Core::parse(b"abc"), Err(Error::Invalid(_))));
}

#[test]
fn section_table_must_end_exactly() {
    // Built by hand: a section that claims more bytes than it has.
    let mut raw = vec![0, 0, 0, 0];
    raw.extend_from_slice(&1i32.to_le_bytes());
    raw.extend_from_slice(&0u32.to_le_bytes());
    raw.extend_from_slice(&0x1000u32.to_le_bytes());
    raw.extend_from_slice(&8u32.to_le_bytes());
    raw.extend_from_slice(b"abcd");
    assert!(matches!(Core::parse(&pack(&raw)), Err(Error::Invalid(_))));

    raw.extend_from_slice(b"efghXX"); // agora sobra coisa depois da tabela
    assert!(matches!(Core::parse(&pack(&raw)), Err(Error::Invalid(_))));

    let mut negative = vec![0, 0, 0, 0];
    negative.extend_from_slice(&(-1i32).to_le_bytes());
    negative.extend_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        Core::parse(&pack(&negative)),
        Err(Error::Invalid(_))
    ));
}
