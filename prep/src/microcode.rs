//! GT4's VU1 microcode, read from `core.elf` (#147).
//!
//! The game keeps all of its VU1 microcode in the ELF as one XOR-encrypted blob and uploads it whole to the VU1's
//! 16 KB of micro memory, so every program it ever runs is in that image. `vurecomp --image` compiles them all,
//! instead of only the programs an exploration run happened to record. The keystream is a published fact of the
//! GT4 research community: state 0x32277070, per byte state = 0x5D588B65 * state + 1, byte ^= state & 0xFF.
//!
//! The blob's place is fixed for the one disc the pipeline accepts (`disc`); its decrypted bytes are checked against
//! a hash, so a different ELF gives no image and the build falls back to the recorded programs.

/// Bytes of VU1 micro memory: the image `vurecomp --image` reads.
pub const IMAGE_BYTES: usize = 16384;
/// Where the blob starts in `core.elf` and how long it is; the last 16 bytes of micro memory stay zero.
const OFFSET: usize = 0x52_5DD0;
const BYTES: usize = 0x3FF0;
/// FNV-1a 64 of the decrypted blob.
const HASH: u64 = 0xF9C3_D496_2D0A_5AB5;

/// The VU1 micro memory image the game uploads, or `None` when `elf` is not the tested disc's `CORE.GT4`.
pub fn image(elf: &[u8]) -> Option<Vec<u8>> {
    let mut image = elf.get(OFFSET..OFFSET + BYTES)?.to_vec();
    decrypt(&mut image);
    if fnv1a(&image) != HASH {
        return None;
    }
    image.resize(IMAGE_BYTES, 0);
    Some(image)
}

fn decrypt(bytes: &mut [u8]) {
    let mut state: u32 = 0x3227_7070;
    for byte in bytes {
        state = state.wrapping_mul(0x5D58_8B65).wrapping_add(1);
        *byte ^= state as u8;
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystream_starts_like_the_published_one() {
        let mut bytes = [0u8; 8];
        decrypt(&mut bytes);
        assert_eq!(bytes, [0x31, 0x56, 0xEF, 0x4C, 0xFD, 0xD2, 0xDB, 0x68]);
    }

    #[test]
    fn decrypt_is_its_own_inverse() {
        let plain: Vec<u8> = (0..=255).collect();
        let mut bytes = plain.clone();
        decrypt(&mut bytes);
        assert_ne!(bytes, plain);
        decrypt(&mut bytes);
        assert_eq!(bytes, plain);
    }

    #[test]
    fn another_elf_has_no_image() {
        assert!(image(&[]).is_none());
        assert!(image(&vec![0u8; OFFSET + BYTES]).is_none());
    }
}
