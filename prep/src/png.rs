//! A minimal PNG writer for 8-bit RGBA and grey pictures (generated fonts and
//! the side-by-side sheets that check them).

pub fn rgba(width: usize, height: usize, pixels: &[u8]) -> Vec<u8> {
    encode(width, height, 6, 4, pixels)
}

pub fn grey(width: usize, height: usize, pixels: &[u8]) -> Vec<u8> {
    encode(width, height, 0, 1, pixels)
}

fn encode(width: usize, height: usize, colour: u8, channels: usize, pixels: &[u8]) -> Vec<u8> {
    assert_eq!(pixels.len(), width * height * channels);
    let row = width * channels;
    let mut raw = Vec::with_capacity((row + 1) * height);
    for line in pixels.chunks_exact(row.max(1)).take(height) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend((width as u32).to_be_bytes());
    header.extend((height as u32).to_be_bytes());
    header.extend([8, colour, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(
        &mut out,
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6),
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(kind);
    out.extend(data);
    let crc = crc32(&out[start..]);
    out.extend(crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_of_iend() {
        // Every PNG ends with this chunk and CRC.
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn grey_round_trip_through_inflate() {
        let pixels: Vec<u8> = (0..12).collect();
        let png = grey(4, 3, &pixels);
        assert!(png.starts_with(b"\x89PNG"));
        assert!(png.ends_with(&[0xAE, 0x42, 0x60, 0x82]));
        let (width, back) = crate::texdump::grey_png(&png).unwrap();
        assert_eq!((width, back), (4, pixels));
    }
}
