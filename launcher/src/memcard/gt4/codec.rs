//! How GT4 scrambles its saved game's files (#227): the game data file (an 8-byte head, a body
//! enciphered with a Mersenne Twister and a small generator, two 4-byte swaps), the garage file's
//! 64-byte header (byte masks and a bit shuffle). The swap places and the shuffle's draws are
//! single-precision products made on the EE's multiplier, so [`ee_mul`] is its bit-exact model
//! (the same as `runtime/include/ps2/fpu.hpp`'s `ee_mul`, #226).
//!
//! Adapted from GT4 Revisited's `src/gt4r/save/codec.cpp` and `docs/formats/save.md`
//! (<https://github.com/matt-pulsipher/GT4-revisited>, commit d7622a7), and the multiplier from
//! GT3 Revisited's `engine/gt3r/src/base/ee_float.cpp`:
//!
//!   MIT License
//!
//!   Copyright (c) 2026 Matthew Pulsipher and the GT4 Revisited contributors
//!   Copyright (c) 2026 Matthew Pulsipher and the GT3 Revisited contributors
//!
//!   Permission is hereby granted, free of charge, to any person obtaining a copy of this software
//!   and associated documentation files (the "Software"), to deal in the Software without
//!   restriction, including without limitation the rights to use, copy, modify, merge, publish,
//!   distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
//!   Software is furnished to do so, subject to the following conditions:
//!
//!   The above copyright notice and this permission notice shall be included in all copies or
//!   substantial portions of the Software.
//!
//!   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
//!   BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
//!   NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
//!   DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//!   OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

/// The standard reflected CRC-32 (0xEDB88320, start and end inverted).
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, entry) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *entry = c;
        }
        t
    });
    !data.iter().fold(!0u32, |c, &b| {
        table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8)
    })
}

/// How a product of the program's floats is made: on the EE's multiplier (what the game writes),
/// or the exact product chopped (what an emulator without the EE's multiplier writes; tried when
/// reading after the console's way fails a check).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Product {
    Console,
    Exact,
}

/// MT19937, 32 bit, seeded as the standard `init_genrand`.
pub struct Mt {
    state: Box<[u32; 624]>,
    at: usize,
}

impl Mt {
    pub fn new(seed: u32) -> Self {
        let mut state = Box::new([0u32; 624]);
        state[0] = seed;
        for i in 1..624 {
            state[i] = 1_812_433_253u32
                .wrapping_mul(state[i - 1] ^ (state[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        Self { state, at: 624 }
    }

    pub fn next(&mut self) -> u32 {
        if self.at >= 624 {
            for k in 0..624 {
                let y = (self.state[k] & 0x8000_0000) | (self.state[(k + 1) % 624] & 0x7FFF_FFFF);
                self.state[k] = self.state[(k + 397) % 624]
                    ^ (y >> 1)
                    ^ if y & 1 != 0 { 0x9908_B0DF } else { 0 };
            }
            self.at = 0;
        }
        let mut y = self.state[self.at];
        self.at += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9D2C_5680;
        y ^= (y << 15) & 0xEFC6_0000;
        y ^ (y >> 18)
    }

    /// The draw as the program's float in [0, 1) (0x579548: the word as a float times 2^-32)
    /// times `n`, whole.
    fn below(&mut self, n: u32, how: Product) -> u32 {
        let u = ee_mul(word_to_float(self.next()), 0x2F80_0000);
        times(n, u, how)
    }
}

/// The program's small generator (0x579330): s = s * 17 + 17; it gives s XOR s rotated by 16.
pub struct Lcg(u32);

impl Lcg {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(17).wrapping_add(17);
        self.0 ^ self.0.rotate_left(16)
    }
}

// ---- The EE's floats -------------------------------------------------------------------------

fn pack(sign: u32, e: i32, m: u32) -> u32 {
    if e > 255 {
        sign | 0x7FFF_FFFF
    } else if e <= 0 {
        sign
    } else {
        sign | (e as u32) << 23 | (m & 0x7F_FFFF)
    }
}

/// CVT.S.W of a non-negative word: chopped to 24 bits.
fn from_int(v: u32) -> u32 {
    if v == 0 {
        return 0;
    }
    let top = 31 - v.leading_zeros() as i32;
    let m = if top > 23 {
        v >> (top - 23)
    } else {
        v << (23 - top)
    };
    pack(0, top + 127, m)
}

/// An unsigned word as the program makes it a float: CVT.S.W, a word with its top bit set halved
/// first (its low bit kept) and doubled after (an exact ADD.S of the half to itself).
fn word_to_float(v: u32) -> u32 {
    if v < 0x8000_0000 {
        return from_int(v);
    }
    let half = from_int(v >> 1 | (v & 1));
    half + (1 << 23)
}

/// CVT.W.S of a non-negative float: toward zero.
fn to_int(x: u32) -> u32 {
    let e = ((x >> 23) & 0xFF) as i32;
    if e < 127 {
        return 0;
    }
    if e >= 158 {
        return 0x7FFF_FFFF;
    }
    let m = (x & 0x7F_FFFF) | 0x80_0000;
    let shift = e - 150;
    if shift >= 0 { m << shift } else { m >> -shift }
}

fn full_add(a: u64, b: u64, c: u64) -> (u64, u64) {
    (a ^ b ^ c, ((a & b) | (a & c) | (b & c)) << 1)
}

fn compress42(a: u64, b: u64, c: u64, d: u64) -> (u64, u64) {
    let (s1, c1) = full_add(b, c, d);
    full_add(s1, a, c1)
}

/// The multiplier: radix-4 Booth rows of x by y, a tree of 4:2 compressors, then a carry-propagate
/// add above column 16 only. The carry out of the low 16 columns is lost, so a product is now and
/// then one below the chopped one.
fn booth_tree_product(x: u64, y: u64) -> u64 {
    let mut r = [0u64; 13];
    let mut plus_one = 0u64;
    for (i, row) in r.iter_mut().enumerate() {
        let lo = if i > 0 {
            ((y >> (2 * i - 1)) & 1) as i64
        } else {
            0
        };
        let d = -2 * ((y >> (2 * i + 1)) & 1) as i64 + ((y >> (2 * i)) & 1) as i64 + lo;
        let m = x.wrapping_mul(d.unsigned_abs());
        *row = (if d < 0 { !m } else { m }) << (2 * i);
        if d < 0 {
            plus_one |= 1 << (2 * i);
        }
    }
    for i in 0..12 {
        r[i + 1] |= plus_one & (1 << (2 * i));
    }
    let (s0, c0) = compress42(r[0], r[1], r[2], r[3]);
    let (s1, c1) = compress42(r[4], r[5], r[6], r[7]);
    let (s2, c2) = compress42(r[8], r[9], r[10], r[11]);
    let (s3, c3) = compress42(s0, c0, s1, c1);
    let (s4, c4) = full_add(s2, c2, r[12]);
    let (s, c) = compress42(s3, c3, s4, c4);
    const MASK: u64 = (1 << 48) - 1;
    ((((s & MASK) >> 16) + ((c & MASK) >> 16)) << 16) & MASK
}

/// MUL.S: the chopped product, now and then one below it.
pub fn ee_mul(a: u32, b: u32) -> u32 {
    let sign = (a ^ b) & 0x8000_0000;
    let (ea, eb) = (((a >> 23) & 0xFF) as i32, ((b >> 23) & 0xFF) as i32);
    if ea == 0 || eb == 0 {
        return sign;
    }
    let x = ((a & 0x7F_FFFF) | 0x80_0000) as u64;
    let y = ((b & 0x7F_FFFF) | 0x80_0000) as u64;
    let mut p = x * y;
    let hi = (p >> 47) as u32;
    // The lost carry moves the result only when the bits below its last place are under 2^16;
    // a multiplier whose low 16 bits are zero puts nothing in those columns.
    if y & 0xFFFF != 0 && p & ((1u64 << (23 + hi)) - 1) < (1 << 16) {
        p = booth_tree_product(x, y);
    }
    let top = ((p >> 47) & 1) as i32;
    pack(sign, ea + eb - 127 + top, (p >> (23 + top)) as u32)
}

/// trunc(f x float(n)): MUL.S with `f` first, then CVT.W.S; or the exact product chopped.
fn times(n: u32, f: u32, how: Product) -> u32 {
    match how {
        Product::Console => to_int(ee_mul(f, word_to_float(n))),
        Product::Exact => {
            let mantissa = ((f & 0x7F_FFFF) | 0x80_0000) as u64;
            let exponent = ((f >> 23) & 0xFF) as i32 - 150;
            let p = to_int(word_to_float(n)) as u64 * mantissa;
            (if exponent >= 0 {
                p << exponent
            } else {
                p >> -exponent
            }) as u32
        }
    }
}

// ---- The game data file ----------------------------------------------------------------------

/// The fractions of the body's length the head's two words are swapped to (0x1CDAC8).
const SWAP_HEAD: u32 = 0x3E0B_0C88;
const SWAP_RANDOM: u32 = 0x3F27_A4E7;

fn get32(p: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(p[at..at + 4].try_into().unwrap())
}

fn put32(p: &mut [u8], at: usize, v: u32) {
    p[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn swap4(buf: &mut [u8], a: usize, b: usize) {
    if a == b {
        return;
    }
    let (lo, hi) = (a.min(b), a.max(b));
    let (left, right) = buf.split_at_mut(hi);
    left[lo..lo + 4].swap_with_slice(&mut right[..4]);
}

/// Each 32-bit word: w' = (w ^ mt) - lcg; back: w = (w' + lcg) ^ mt (the twister drawn first).
fn cipher(p: &mut [u8], mut mt: Mt, mut lcg: Lcg, encipher: bool) {
    for at in (0..p.len() / 4 * 4).step_by(4) {
        let (a, b, w) = (mt.next(), lcg.next(), get32(p, at));
        put32(
            p,
            at,
            if encipher {
                (w ^ a).wrapping_sub(b)
            } else {
                w.wrapping_add(b) ^ a
            },
        );
    }
}

/// A data file's size for a payload of `n` bytes: 8 bytes of head, rounded up to 64.
pub const fn scrambled_size(n: usize) -> usize {
    (n + 0x47) & !0x3F
}

/// The file of a payload (the game data: key 0); `random` is the head's first word. The game
/// makes the swaps' products on the EE (`Product::Console`); a file read the other way is written
/// back that way, so whatever wrote it reads it.
pub fn scramble(payload: &[u8], key: u32, random: u32, how: Product) -> Vec<u8> {
    let size = scrambled_size(payload.len());
    let mut buf = vec![0u8; size];
    buf[8..8 + payload.len()].copy_from_slice(payload);
    let check = crc32(&buf[8..]) ^ key;
    put32(&mut buf, 0, random);
    put32(&mut buf, 4, check);
    cipher(
        &mut buf[8..],
        Mt::new(check.wrapping_add(random)),
        Lcg::new(check ^ random),
        true,
    );
    let head = 4 + times((size - 8) as u32, SWAP_HEAD, how) as usize;
    swap4(&mut buf, 4, head);
    let tail = times((size - 4) as u32, SWAP_RANDOM, how) as usize;
    swap4(&mut buf, 0, tail);
    buf
}

/// The payload back (with its zero padding up to the file's end), how its products were made, and
/// the head's first word; `None` when the CRC fails.
pub fn unscramble(file: &[u8], key: u32) -> Option<(Vec<u8>, Product, u32)> {
    let size = file.len();
    if size < 0x40 || !size.is_multiple_of(0x40) {
        return None;
    }
    for how in [Product::Console, Product::Exact] {
        let mut buf = file.to_vec();
        swap4(
            &mut buf,
            0,
            times((size - 4) as u32, SWAP_RANDOM, how) as usize,
        );
        swap4(
            &mut buf,
            4,
            4 + times((size - 8) as u32, SWAP_HEAD, how) as usize,
        );
        let (random, check) = (get32(&buf, 0), get32(&buf, 4));
        cipher(
            &mut buf[8..],
            Mt::new(check.wrapping_add(random)),
            Lcg::new(check ^ random),
            false,
        );
        if crc32(&buf[8..]) ^ key == check {
            return Some((buf[8..].to_vec(), how, random));
        }
    }
    None
}

// ---- The garage file's header ----------------------------------------------------------------

fn swaps(n: u32, seed: u32, how: Product) -> Vec<(u32, u32)> {
    let mut mt = Mt::new(seed);
    (1..n).rev().map(|i| (i, mt.below(i + 1, how))).collect()
}

fn swap_bits(d: &mut [u8], i: u32, j: u32) {
    let (i, j) = (i as usize, j as usize);
    let bi = (d[i >> 3] >> (i & 7)) & 1;
    let bj = (d[j >> 3] >> (j & 7)) & 1;
    if i != j && bi != bj {
        d[i >> 3] ^= 1 << (i & 7);
        d[j >> 3] ^= 1 << (j & 7);
    }
}

fn shuffle_bits(data: &mut [u8], seed: u32, how: Product) {
    for (i, j) in swaps(data.len() as u32 * 8, seed, how) {
        swap_bits(data, i, j);
    }
}

fn unshuffle_bits(data: &mut [u8], seed: u32, how: Product) {
    for (i, j) in swaps(data.len() as u32 * 8, seed, how).into_iter().rev() {
        swap_bits(data, i, j);
    }
}

/// Codes the garage file's 64-byte header in place (0x1CB900): bytes 0..0x3C XOR MT draws seeded
/// `key + stamp`, the stamp XOR the generator's first draw, then the 512 bits shuffled by MT
/// seeded with its second draw.
pub fn encode_header(h: &mut [u8; 0x40], key: u32, how: Product) {
    let stamp = get32(h, 0x3C);
    let mut mt = Mt::new(key.wrapping_add(stamp));
    for byte in &mut h[..0x3C] {
        *byte ^= mt.next() as u8;
    }
    let mut lcg = Lcg::new(key);
    put32(h, 0x3C, stamp ^ lcg.next());
    shuffle_bits(h, lcg.next(), how);
}

/// The header back (0x1CB9B8), with how its shuffle's products were made; `None` when the header
/// does not hold `key` at +0x38 (another game's garage).
pub fn decode_header(coded: &[u8; 0x40], key: u32) -> Option<([u8; 0x40], Product)> {
    for how in [Product::Console, Product::Exact] {
        let mut h = *coded;
        let mut lcg = Lcg::new(key);
        let (a, b) = (lcg.next(), lcg.next());
        unshuffle_bits(&mut h, b, how);
        let stamp = get32(&h, 0x3C) ^ a;
        put32(&mut h, 0x3C, stamp);
        let mut mt = Mt::new(key.wrapping_add(stamp));
        for byte in &mut h[..0x3C] {
            *byte ^= mt.next() as u8;
        }
        if get32(&h, 0x38) == key {
            return Some((h, how));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_the_standard_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn mt_is_the_reference_generator() {
        // init_genrand(5489): the reference's first outputs.
        let mut mt = Mt::new(5489);
        assert_eq!(mt.next(), 3_499_211_612);
        assert_eq!(mt.next(), 581_869_302);
    }

    #[test]
    fn ee_mul_is_chopped_or_one_below() {
        // Exact products stay exact; an inexact one is the chopped product or one below it.
        assert_eq!(ee_mul(0x4000_0000, 0x4040_0000), 0x40C0_0000); // 2 x 3
        let mut seed = 1u32;
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a = 0x3F80_0000 | (seed >> 9);
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let b = 0x3F80_0000 | (seed >> 9);
            let exact = f32::from_bits(a) as f64 * f32::from_bits(b) as f64;
            let chopped = {
                let bits = (exact as f32).to_bits();
                if (f32::from_bits(bits) as f64) > exact {
                    bits - 1
                } else {
                    bits
                }
            };
            let got = ee_mul(a, b);
            assert!(got == chopped || got == chopped - 1, "{a:08x} x {b:08x}");
        }
    }

    #[test]
    fn game_data_scrambles_and_back() {
        let payload: Vec<u8> = (0..0x3A080u32).map(|i| (i * 7 + i / 300) as u8).collect();
        let file = scramble(&payload, 0, 0x1234_5678, Product::Console);
        assert_eq!(file.len(), 0x3A0C0);
        let (back, how, random) = unscramble(&file, 0).unwrap();
        assert_eq!(&back[..payload.len()], &payload[..]);
        assert_eq!((how, random), (Product::Console, 0x1234_5678));
        let mut broken = file.clone();
        broken[0x1000] ^= 1;
        assert!(unscramble(&broken, 0).is_none());
    }

    #[test]
    fn garage_header_codes_and_back() {
        let mut h = [0u8; 0x40];
        h[..8].copy_from_slice(&[0, 0, 0, 0, 0x40, 0x42, 0x0F, 0]);
        put32(&mut h, 0x38, 0xDEAD_BEEF);
        put32(&mut h, 0x3C, 0x0102_0304);
        let plain = h;
        encode_header(&mut h, 0xDEAD_BEEF, Product::Console);
        assert_ne!(h, plain);
        assert_eq!(
            decode_header(&h, 0xDEAD_BEEF),
            Some((plain, Product::Console))
        );
        assert_eq!(decode_header(&h, 0xDEAD_BEEE), None);
    }
}
