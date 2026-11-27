//! Haruhiko Okumura's LZARI (1989): LZSS with a 4 KiB window whose literals,
//! match lengths and positions go through an adaptive arithmetic coder. Action
//! Replay MAX saves (`.max`) are compressed with it. Only the decoder is needed.

const N: usize = 4096;
const F: usize = 60;
const THRESHOLD: usize = 2;
const N_CHAR: usize = 256 - THRESHOLD + F;
const M: u32 = 15;
const Q1: i64 = 1 << M;
const Q2: i64 = 2 * Q1;
const Q3: i64 = 3 * Q1;
const Q4: i64 = 4 * Q1;
const MAX_CUM: u32 = (1 << M) - 1;

/// The adaptive model, as in LZARI.C: symbols ordered by frequency, cumulative
/// frequencies falling from `sym_cum[0]`, and a fixed position distribution.
struct Model {
    sym_to_char: Vec<usize>,
    #[cfg(test)]
    char_to_sym: Vec<usize>,
    sym_freq: Vec<u32>,
    sym_cum: Vec<u32>,
    position_cum: Vec<u32>,
}

impl Model {
    fn new() -> Self {
        let mut model = Self {
            sym_to_char: vec![0; N_CHAR + 1],
            #[cfg(test)]
            char_to_sym: vec![0; N_CHAR],
            sym_freq: vec![0; N_CHAR + 1],
            sym_cum: vec![0; N_CHAR + 1],
            position_cum: vec![0; N + 1],
        };
        for sym in (1..=N_CHAR).rev() {
            let ch = sym - 1;
            model.sym_to_char[sym] = ch;
            #[cfg(test)]
            {
                model.char_to_sym[ch] = sym;
            }
            model.sym_freq[sym] = 1;
            model.sym_cum[sym - 1] = model.sym_cum[sym] + 1;
        }
        // sym_freq[0] stays 0: the sentinel that stops the search in `update`.
        for i in (1..=N).rev() {
            model.position_cum[i - 1] = model.position_cum[i] + 10_000 / (i as u32 + 200);
        }
        model
    }

    fn update(&mut self, sym: usize) {
        if self.sym_cum[0] >= MAX_CUM {
            let mut c = 0;
            for i in (1..=N_CHAR).rev() {
                self.sym_cum[i] = c;
                self.sym_freq[i] = self.sym_freq[i].div_ceil(2);
                c += self.sym_freq[i];
            }
            self.sym_cum[0] = c;
        }
        let mut i = sym;
        while self.sym_freq[i] == self.sym_freq[i - 1] {
            i -= 1;
        }
        if i < sym {
            self.sym_to_char.swap(i, sym);
            #[cfg(test)]
            {
                self.char_to_sym[self.sym_to_char[i]] = i;
                self.char_to_sym[self.sym_to_char[sym]] = sym;
            }
        }
        self.sym_freq[i] += 1;
        for cum in &mut self.sym_cum[..i] {
            *cum += 1;
        }
    }

    /// The symbol `s` with `sym_cum[s - 1] > x >= sym_cum[s]`.
    fn find_sym(&self, x: u32) -> usize {
        let (mut i, mut j) = (1, N_CHAR);
        while i < j {
            let k = (i + j) / 2;
            if self.sym_cum[k] > x {
                i = k + 1;
            } else {
                j = k;
            }
        }
        i
    }

    /// The position `p` with `position_cum[p] > x >= position_cum[p + 1]`.
    fn find_position(&self, x: u32) -> usize {
        let (mut i, mut j) = (1, N);
        while i < j {
            let k = (i + j) / 2;
            if self.position_cum[k] > x {
                i = k + 1;
            } else {
                j = k;
            }
        }
        i - 1
    }
}

struct Decoder<'a> {
    src: &'a [u8],
    bit: usize,
    low: i64,
    high: i64,
    value: i64,
}

impl Decoder<'_> {
    /// Bits from the most significant; zeros after the end.
    fn bit(&mut self) -> i64 {
        let byte = self.src.get(self.bit / 8).copied().unwrap_or(0);
        let bit = (byte >> (7 - self.bit % 8)) & 1;
        self.bit += 1;
        i64::from(bit)
    }

    /// Narrows `[low, high)` to `[cum_low, cum_high)` of `total`, then shifts out
    /// the bits already decided.
    fn narrow(&mut self, cum_high: u32, cum_low: u32, total: u32) {
        let range = self.high - self.low;
        self.high = self.low + range * i64::from(cum_high) / i64::from(total);
        self.low += range * i64::from(cum_low) / i64::from(total);
        loop {
            if self.low >= Q2 {
                self.value -= Q2;
                self.low -= Q2;
                self.high -= Q2;
            } else if self.low >= Q1 && self.high <= Q3 {
                self.value -= Q1;
                self.low -= Q1;
                self.high -= Q1;
            } else if self.high > Q2 {
                break;
            }
            self.low += self.low;
            self.high += self.high;
            self.value = 2 * self.value + self.bit();
        }
    }

    /// Where `value` falls in `total`, scaled the way the encoder scaled it.
    fn target(&self, total: u32) -> u32 {
        let range = self.high - self.low;
        (((self.value - self.low + 1) * i64::from(total) - 1) / range) as u32
    }
}

/// Decompresses `src` into `out_len` bytes. Corrupt input gives garbage, not a
/// panic; the caller checks the result's structure.
pub fn decode(src: &[u8], out_len: usize) -> Vec<u8> {
    let mut model = Model::new();
    let mut d = Decoder {
        src,
        bit: 0,
        low: 0,
        high: Q4,
        value: 0,
    };
    for _ in 0..M + 2 {
        d.value = 2 * d.value + d.bit();
    }
    let mut text = [0u8; N];
    text[..N - F].fill(b' ');
    let mut r = N - F;
    let mut out = Vec::with_capacity(out_len);
    while out.len() < out_len {
        let total = model.sym_cum[0];
        let sym = model.find_sym(d.target(total));
        d.narrow(model.sym_cum[sym - 1], model.sym_cum[sym], total);
        let c = model.sym_to_char[sym];
        model.update(sym);
        if c < 256 {
            out.push(c as u8);
            text[r] = c as u8;
            r = (r + 1) & (N - 1);
        } else {
            let total = model.position_cum[0];
            let position = model.find_position(d.target(total));
            d.narrow(
                model.position_cum[position],
                model.position_cum[position + 1],
                total,
            );
            let start = (r + N - position - 1) & (N - 1);
            for k in 0..c - 255 + THRESHOLD {
                if out.len() == out_len {
                    break;
                }
                let byte = text[(start + k) & (N - 1)];
                out.push(byte);
                text[r] = byte;
                r = (r + 1) & (N - 1);
            }
        }
    }
    out
}

/// LZARI.C's encoder, with literals only (no matches): enough to check the
/// arithmetic coder and the model against the decoder, and to make `.max` files
/// for tests.
#[cfg(test)]
pub fn encode_literals(src: &[u8]) -> Vec<u8> {
    let mut model = Model::new();
    let (mut low, mut high, mut shifts) = (0i64, Q4, 0u32);
    let mut bits: Vec<bool> = Vec::new();
    let mut output = |bits: &mut Vec<bool>, bit: bool, shifts: &mut u32| {
        bits.push(bit);
        while *shifts > 0 {
            bits.push(!bit);
            *shifts -= 1;
        }
    };
    for &ch in src {
        let sym = model.char_to_sym[ch as usize];
        let range = high - low;
        let total = i64::from(model.sym_cum[0]);
        high = low + range * i64::from(model.sym_cum[sym - 1]) / total;
        low += range * i64::from(model.sym_cum[sym]) / total;
        loop {
            if high <= Q2 {
                output(&mut bits, false, &mut shifts);
            } else if low >= Q2 {
                output(&mut bits, true, &mut shifts);
                low -= Q2;
                high -= Q2;
            } else if low >= Q1 && high <= Q3 {
                shifts += 1;
                low -= Q1;
                high -= Q1;
            } else {
                break;
            }
            low += low;
            high += high;
        }
        model.update(sym);
    }
    shifts += 1;
    output(&mut bits, low >= Q1, &mut shifts);
    bits.chunks(8)
        .map(|byte| {
            byte.iter()
                .enumerate()
                .fold(0u8, |acc, (i, &b)| acc | (u8::from(b) << (7 - i)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_literals() {
        // Long enough for the model to rescale (sym_cum[0] reaches MAX_CUM).
        let text: Vec<u8> = (0..60_000u32)
            .map(|i| (i * i % 251) as u8 ^ (i >> 9) as u8)
            .collect();
        assert_eq!(decode(&encode_literals(&text), text.len()), text);
        assert_eq!(decode(&[], 0), b"");
    }

    /// `LZARI_RAW=<raw> LZARI_PACKED=<compressed> cargo test -- --ignored`: a
    /// pair made by another LZARI encoder, with matches.
    #[test]
    #[ignore]
    fn decodes_a_pair() {
        let raw = std::fs::read(std::env::var("LZARI_RAW").unwrap()).unwrap();
        let packed = std::fs::read(std::env::var("LZARI_PACKED").unwrap()).unwrap();
        assert_eq!(decode(&packed, raw.len()), raw);
    }
}
