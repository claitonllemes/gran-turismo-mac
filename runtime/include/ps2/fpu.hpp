#pragma once

// Header-only PS2 float arithmetic on raw float bits in namespace ps2::fp: add, sub, mul, div, sqrt and rsqrt with the PS2's
// flush-to-zero and clamping rules (what VU0 / VU1 use), the bit-exact EE FPU versions ee_mul, ee_div, ee_sqrt and ee_rsqrt built
// on a Booth multiplier tree and SRT division and root (#226), and the Result type that carries the invalid and divide-by-zero flags.

#include <bit>
#include <cmath>
#include <cstdint>
#include <utility>

namespace ps2::fp {

inline constexpr std::uint32_t kSign = 0x80000000u;
inline constexpr std::uint32_t kAbs = 0x7FFFFFFFu;
inline constexpr std::uint32_t kOne = 0x3F800000u;

inline std::uint32_t exponent(std::uint32_t x) { return (x >> 23) & 0xFFu; }
inline std::uint32_t flush(std::uint32_t x) { return exponent(x) ? x : (x & kSign); }
inline std::uint32_t mantissa(std::uint32_t x) { return (x & 0x7FFFFFu) | 0x800000u; }

inline std::uint32_t pack(std::uint32_t sign, int e, std::uint32_t m) {
    if (e > 255) return sign | kAbs;
    if (e <= 0) return sign;
    return sign | (static_cast<std::uint32_t>(e) << 23) | (m & 0x7FFFFFu);
}

inline std::uint32_t add(std::uint32_t a, std::uint32_t b) {
    a = flush(a);
    b = flush(b);
    std::uint32_t aa = a & kAbs, ba = b & kAbs;
    if (!ba) return aa ? a : (a & b);
    if (!aa) return b;
    if (ba > aa) {
        std::swap(a, b);
        std::swap(aa, ba);
    }
    int e = static_cast<int>(aa >> 23);
    const int diff = e - static_cast<int>(ba >> 23);
    std::uint32_t ma = mantissa(aa) << 1;
    const std::uint32_t mb = diff > 25 ? 0u : (mantissa(ba) << 1) >> diff;
    if ((a ^ b) & kSign) {
        ma -= mb;
        if (!ma) return 0;
        const int shift = std::countl_zero(ma) - 7;
        ma <<= shift;
        e -= shift;
    } else {
        ma += mb;
        if (ma & 0x2000000u) {
            ma >>= 1;
            ++e;
        }
    }
    return pack(a & kSign, e, ma >> 1);
}

inline std::uint32_t sub(std::uint32_t a, std::uint32_t b) { return add(a, b ^ kSign); }

inline std::uint32_t mul(std::uint32_t a, std::uint32_t b) {
    const std::uint32_t sign = (a ^ b) & kSign;
    const int ea = static_cast<int>(exponent(a)), eb = static_cast<int>(exponent(b));
    if (!ea || !eb) return sign;
    std::uint64_t m = static_cast<std::uint64_t>(mantissa(a)) * mantissa(b);
    int e = ea + eb - 127;
    if (m >> 47) {
        m >>= 24;
        ++e;
    } else {
        m >>= 23;
    }
    return pack(sign, e, static_cast<std::uint32_t>(m));
}

inline double to_double(std::uint32_t x) {
    if (!exponent(x)) return (x & kSign) ? -0.0 : 0.0;
    const std::uint64_t bits =
        (static_cast<std::uint64_t>(x & kSign) << 32) | (static_cast<std::uint64_t>(exponent(x) + 1023 - 127) << 52) | (static_cast<std::uint64_t>(x & 0x7FFFFFu) << 29);
    return std::bit_cast<double>(bits);
}

inline std::uint32_t from_double(double d) {
    const std::uint64_t bits = std::bit_cast<std::uint64_t>(d);
    const std::uint32_t sign = static_cast<std::uint32_t>(bits >> 32) & kSign;
    const int e = static_cast<int>((bits >> 52) & 0x7FFu);
    if (!e) return sign;
    return pack(sign, e - 1023 + 127, static_cast<std::uint32_t>(bits >> 29));
}

struct Result {
    std::uint32_t value;
    bool invalid;
};

inline Result div(std::uint32_t a, std::uint32_t b) {
    a = flush(a);
    b = flush(b);
    const std::uint32_t sign = (a ^ b) & kSign;
    if (!(b & kAbs)) return {sign | kAbs, true};
    if (!(a & kAbs)) return {sign, false};
    return {from_double(to_double(a) / to_double(b)), false};
}

inline std::uint32_t sqrt(std::uint32_t a) {
    a = flush(a) & kAbs;
    if (!a) return 0;
    return from_double(std::sqrt(to_double(a)));
}

inline Result rsqrt(std::uint32_t a, std::uint32_t b) {
    a = flush(a);
    b = flush(b) & kAbs;
    if (!b) return {(a & kSign) | kAbs, true};
    if (!(a & kAbs)) return {a & kSign, false};
    return {from_double(to_double(a) / std::sqrt(to_double(b))), false};
}

// The EE FPU's multiplier, divider and square root, bit for bit. MUL.S, DIV.S, SQRT.S and RSQRT.S (and the products
// inside MULA.S, MADD.S, MSUB.S, MADDA.S, MSUBA.S) use these; VU0 and VU1 keep `mul`, `div`, `sqrt` and `rsqrt` above.
// ADD.S and SUB.S need nothing new: `add` already is the same adder (one guard bit, no sticky bit, chopped), identical to
// GT3 Revisited's on 20 million random pairs.
//
// Adapted from GT3 Revisited's engine/gt3r/src/base/ee_float.{h,cpp} (https://github.com/matt-pulsipher/GT3-revisited,
// commit baa6c6c), which worked the units out from their results alone:
//
//   MIT License
//
//   Copyright (c) 2026 Matthew Pulsipher and the GT3 Revisited contributors
//
//   Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//   documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
//   rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
//   persons to whom the Software is furnished to do so, subject to the following conditions:
//
//   The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
//   Software.
//
//   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
//   WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
//   COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//   OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//
// GT4 depends on them: its replays, ghosts and license demos are encrypted by a float recurrence (0x579E00, a MUL.S and
// a DIV.S per byte) and checked by CRC, so one wrong last bit loses the file (#68, #78, #226).
namespace ee_detail {

inline void full_add(std::uint64_t a, std::uint64_t b, std::uint64_t c, std::uint64_t &s, std::uint64_t &k) {
    s = a ^ b ^ c;
    k = ((a & b) | (a & c) | (b & c)) << 1;
}

inline void compress42(std::uint64_t a, std::uint64_t b, std::uint64_t c, std::uint64_t d, std::uint64_t &s, std::uint64_t &k) {
    std::uint64_t s1, c1;
    full_add(b, c, d, s1, c1);
    full_add(s1, a, c1, s, k);
}

// The multiplier: radix-4 Booth rows of x by y (a negative row is the one's complement, its +1 placed in the next row at
// the row's own column), four 4:2 compressors and a 3:2 in three levels, then a carry-propagate add of the two vectors
// above column 16 only. The carry out of the low 16 columns is lost, so a product is now and then one below the chopped one.
inline std::uint64_t booth_tree_product(std::uint64_t x, std::uint64_t y) {
    std::uint64_t r[13];
    std::uint64_t plus_one = 0;
    for (int i = 0; i < 13; ++i) {
        const int lo = i ? static_cast<int>((y >> (2 * i - 1)) & 1) : 0;
        const int d = -2 * static_cast<int>((y >> (2 * i + 1)) & 1) + static_cast<int>((y >> (2 * i)) & 1) + lo;
        const std::uint64_t m = x * static_cast<std::uint64_t>(d < 0 ? -d : d);
        r[i] = (d < 0 ? ~m : m) << (2 * i);
        if (d < 0) plus_one |= std::uint64_t{1} << (2 * i);
    }
    for (int i = 0; i < 12; ++i) r[i + 1] |= plus_one & (std::uint64_t{1} << (2 * i));
    std::uint64_t s0, c0, s1, c1, s2, c2, s3, c3, s4, c4, s, c;
    compress42(r[0], r[1], r[2], r[3], s0, c0);
    compress42(r[4], r[5], r[6], r[7], s1, c1);
    compress42(r[8], r[9], r[10], r[11], s2, c2);
    compress42(s0, c0, s1, c1, s3, c3);
    full_add(s2, c2, r[12], s4, c4);
    compress42(s3, c3, s4, c4, s, c);
    constexpr std::uint64_t kMask = (std::uint64_t{1} << 48) - 1;
    return ((((s & kMask) >> 16) + ((c & kMask) >> 16)) << 16) & kMask;
}

// The divider: radix-2 SRT on a carry-save remainder of 25 fraction bits (divisor mantissa in [1/2, 1), dividend / 2 to
// start). A digit comes from the top three bits of the sum and carry vectors added in a 3-bit adder, D, and the OR of their
// fourth bits: 0 when D = -1/2, or D = 0 and the OR is 0, else 1 with D's sign. After a 0 digit the selection sees the
// remainder only shifted. 25 digits, never corrected: the quotient is the chopped one or one above it.
inline std::uint32_t srt_quotient(std::uint32_t x, std::uint32_t y) {
    const std::uint64_t d = std::uint64_t{y} << 1, nd = ~d;
    std::uint64_t s = x, c = 0, vs = s, vc = 0;
    std::int64_t q = 0;
    for (int j = 0; j < 25; ++j) {
        const std::uint64_t s2 = s << 1, c2 = c << 1, x2 = s2 ^ c2, a2 = s2 & c2;
        const std::uint32_t top = static_cast<std::uint32_t>((vs >> 23) + (vc >> 23)) & 7;
        const std::uint32_t low = static_cast<std::uint32_t>((vs | vc) >> 22) & 1;
        const std::uint64_t zero = 0 - static_cast<std::uint64_t>((0xC001u >> (top * 2 + low)) & 1);
        const std::uint64_t neg = 0 - static_cast<std::uint64_t>(top >> 2);
        const std::uint64_t plus = ~zero & ~neg, minus = ~zero & neg;
        s = (x2 & zero) | ((x2 ^ nd) & plus) | ((x2 ^ d) & minus);
        c = ((a2 << 1) & zero) | ((((a2 | (x2 & nd)) << 1) | 1) & plus) | (((a2 | (x2 & d)) << 1) & minus);
        vs = (s2 & zero) | (s & ~zero);
        vc = (c2 & zero) | (c & ~zero);
        q = q * 2 + static_cast<std::int64_t>(plus & 1) - static_cast<std::int64_t>(minus & 1);
    }
    return static_cast<std::uint32_t>(static_cast<std::uint64_t>(q) >> ((q >> 24) ? 1 : 0)) & 0xFFFFFFu;
}

// The same unit's square root: 25 digits of the same selection build the root from 0, the remainder held in 26 fraction
// bits, the root multiple entering the adder at 25. Uncorrected: the chopped root or one above it.
inline std::uint32_t srt_root(std::uint32_t x, bool odd) {
    constexpr std::uint64_t kAdder = ~std::uint64_t{1};
    std::uint64_t s = std::uint64_t{x} << static_cast<int>(odd), c = 0, vs = s, vc = 0, root = 0;
    for (int j = 0; j < 25; ++j) {
        const std::uint64_t s2 = s << 1, c2 = c << 1, x2 = s2 ^ c2, a2 = s2 & c2;
        const std::uint64_t step = std::uint64_t{1} << (24 - j);
        const std::uint64_t mp = ~(root + step) & kAdder, mn = (root - step) & kAdder;
        const std::uint32_t top = static_cast<std::uint32_t>((vs >> 24) + (vc >> 24)) & 7;
        const std::uint32_t low = static_cast<std::uint32_t>((vs | vc) >> 23) & 1;
        const std::uint64_t zero = 0 - static_cast<std::uint64_t>((0xC001u >> (top * 2 + low)) & 1);
        const std::uint64_t neg = 0 - static_cast<std::uint64_t>(top >> 2);
        const std::uint64_t plus = ~zero & ~neg, minus = ~zero & neg;
        s = (x2 & zero) | ((x2 ^ mp) & plus) | ((x2 ^ mn) & minus);
        c = ((a2 << 1) & zero) | ((((a2 | (x2 & mp)) << 1) | 2) & plus) | (((a2 | (x2 & mn)) << 1) & minus);
        vs = (s2 & zero) | (s & ~zero);
        vc = (c2 & zero) | (c & ~zero);
        root += (2 * step) & plus;
        root -= (2 * step) & minus;
    }
    return static_cast<std::uint32_t>(root >> 2) & 0xFFFFFFu;
}

// 24-bit mantissas. The recurrence gives the chopped quotient wherever it cannot end above it (an exact quotient, or
// x >= y with the dropped guard digit under 1/2), so only the rest runs it.
inline std::uint32_t quotient(std::uint32_t x, std::uint32_t y) {
    const bool big = x >= y;
    const std::uint64_t n = std::uint64_t{x} << (big ? 23 : 24), chop = n / y, rem = n - chop * y;
    return rem == 0 || (big && 2 * rem < y) ? static_cast<std::uint32_t>(chop) : srt_quotient(x, y);
}

// Likewise the chopped root wherever the exact root's guard bit is 0.
inline std::uint32_t root(std::uint32_t x, bool odd) {
    const std::uint64_t n = std::uint64_t{x} << (27 + static_cast<int>(odd));
    auto g = static_cast<std::uint64_t>(std::sqrt(static_cast<double>(n)));
    while (g * g > n) --g;
    while ((g + 1) * (g + 1) <= n) ++g;
    return (g & 2) == 0 ? static_cast<std::uint32_t>(g >> 2) : srt_root(x, odd);
}

}

// MUL.S: the chopped product, now and then one below it.
inline std::uint32_t ee_mul(std::uint32_t a, std::uint32_t b) {
    const std::uint32_t sign = (a ^ b) & kSign;
    const int ea = static_cast<int>(exponent(a)), eb = static_cast<int>(exponent(b));
    if (!ea || !eb) return sign;
    const std::uint64_t x = mantissa(a), y = mantissa(b);
    std::uint64_t p = x * y;
    const int hi = static_cast<int>(p >> 47);
    // The lost carry is one unit of column 16: it moves the result only when the bits below its last place are under 2^16.
    // A multiplier (b, the Booth-recoded operand) whose low 16 bits are zero puts nothing in those columns, so its product
    // is exact: that covers the round constants (0.5, 2, 10, ...) that make most of the low remainders (all 256 x 2^23
    // such pairs checked against the tree). The same does not hold for a round multiplicand.
    if ((y & 0xFFFFu) && (p & ((std::uint64_t{1} << (23 + hi)) - 1)) < (std::uint64_t{1} << 16)) p = ee_detail::booth_tree_product(x, y);
    const int top = static_cast<int>(p >> 47) & 1;
    return pack(sign, ea + eb - 127 + top, static_cast<std::uint32_t>(p >> (23 + top)));
}

// DIV.S: the chopped quotient or one above it, never above an exact one. Division by zero gives +-max and sets `invalid`.
inline Result ee_div(std::uint32_t a, std::uint32_t b) {
    const std::uint32_t sign = (a ^ b) & kSign;
    const int ea = static_cast<int>(exponent(a)), eb = static_cast<int>(exponent(b));
    if (!eb) return {sign | kAbs, true};
    if (!ea) return {sign, false};
    const std::uint32_t x = mantissa(a), y = mantissa(b);
    return {pack(sign, ea - eb + 126 + static_cast<int>(x >= y), ee_detail::quotient(x, y)), false};
}

// SQRT.S of |a|: the chopped root or one above it.
inline std::uint32_t ee_sqrt(std::uint32_t a) {
    const std::uint32_t e = exponent(a);
    if (!e) return 0;
    return ((e + 127) >> 1) << 23 | (ee_detail::root(mantissa(a), !(e & 1)) & 0x7FFFFFu);
}

// RSQRT.S: the square root of |b|, then the division (the same unit twice).
inline Result ee_rsqrt(std::uint32_t a, std::uint32_t b) { return ee_div(a, ee_sqrt(b)); }

inline std::int32_t key(std::uint32_t x) {
    x = flush(x);
    const auto magnitude = static_cast<std::int32_t>(x & kAbs);
    return (x & kSign) ? -magnitude : magnitude;
}

inline std::uint32_t max(std::uint32_t a, std::uint32_t b) { return key(a) >= key(b) ? a : b; }
inline std::uint32_t min(std::uint32_t a, std::uint32_t b) { return key(a) <= key(b) ? a : b; }

inline std::uint32_t to_fixed(std::uint32_t x, int fraction) {
    const int e = static_cast<int>(exponent(x)) + fraction;
    if (e <= 126 || !exponent(x)) return 0;
    const bool negative = x & kSign;
    if (e >= 158) return negative ? 0x80000000u : 0x7FFFFFFFu;
    const int shift = e - 150;
    const std::uint32_t m = mantissa(x);
    const std::uint32_t v = shift >= 0 ? m << shift : m >> -shift;
    return negative ? 0u - v : v;
}

inline std::uint32_t from_fixed(std::int32_t v, int fraction) { return from_double(static_cast<double>(v) / static_cast<double>(1u << fraction)); }

inline std::uint32_t cvt_w_s(std::uint32_t x) { return to_fixed(x, 0); }
inline std::uint32_t cvt_s_w(std::uint32_t v) { return from_fixed(static_cast<std::int32_t>(v), 0); }

}
