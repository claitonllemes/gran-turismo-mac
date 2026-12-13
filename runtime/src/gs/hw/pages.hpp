#pragma once

// Header-only GS page geometry for the hardware renderer (hwpages): PageSet (a 512-bit page mask), page and block dimensions per format,
// and the functions that turn a buffer or a transfer rectangle into the set of pages it covers.

#include "../gs.hpp"

#include <algorithm>
#include <bit>
#include <cstdint>

// GS memory as pages for the hardware renderer's target table (#80, epic #63): 4 MiB is 512 pages of 8 KiB, and a set of
// pages is a 512-bit mask. The page geometry is read_pixel's (gs.cpp page_address): a buffer at block `bp` with width
// `bw` (64-pixel units) puts logical page L = x / pw + (y / ph) * per_row at byte bp * 256 + L * 8192, so a base that is
// not a whole page spreads every logical page over two physical ones. Addresses wrap at the end of memory.
namespace ps2::gs::hwpages {

inline constexpr std::uint32_t kPages = kMemorySize / 8192;

struct PageSet {
    std::uint64_t w[kPages / 64] = {};

    void set(std::uint32_t p) { w[(p % kPages) >> 6] |= 1ull << (p & 63); }
    void reset(std::uint32_t p) { w[(p % kPages) >> 6] &= ~(1ull << (p & 63)); }
    bool test(std::uint32_t p) const { return (w[(p % kPages) >> 6] >> (p & 63)) & 1u; }
    bool any() const {
        for (std::uint64_t v : w)
            if (v) return true;
        return false;
    }
    std::uint32_t count() const {
        std::uint32_t n = 0;
        for (std::uint64_t v : w) n += static_cast<std::uint32_t>(std::popcount(v));
        return n;
    }
    bool intersects(const PageSet &o) const {
        for (std::uint32_t i = 0; i < kPages / 64; ++i)
            if (w[i] & o.w[i]) return true;
        return false;
    }
    PageSet &operator|=(const PageSet &o) {
        for (std::uint32_t i = 0; i < kPages / 64; ++i) w[i] |= o.w[i];
        return *this;
    }
    PageSet &operator&=(const PageSet &o) {
        for (std::uint32_t i = 0; i < kPages / 64; ++i) w[i] &= o.w[i];
        return *this;
    }
    // This set without the pages of `o`.
    PageSet &remove(const PageSet &o) {
        for (std::uint32_t i = 0; i < kPages / 64; ++i) w[i] &= ~o.w[i];
        return *this;
    }
    PageSet without(const PageSet &o) const {
        PageSet r = *this;
        return r.remove(o);
    }
    PageSet operator&(const PageSet &o) const {
        PageSet r = *this;
        return r &= o;
    }
    bool operator==(const PageSet &) const = default;
    template <typename F>
    void each(F f) const {
        for (std::uint32_t i = 0; i < kPages / 64; ++i)
            for (std::uint64_t v = w[i]; v; v &= v - 1) f(i * 64 + static_cast<std::uint32_t>(std::countr_zero(v)));
    }
};

// The size of a page in pixels for a pixel format (the H formats live in 32-bit pages), as read_pixel uses it.
inline void page_dims(std::uint32_t psm, std::uint32_t &pw, std::uint32_t &ph) {
    switch (psm) {
    case PSMCT16:
    case PSMCT16S:
    case PSMZ16:
    case PSMZ16S: pw = 64, ph = 64; break;
    case PSMT8: pw = 128, ph = 64; break;
    case PSMT4: pw = 128, ph = 128; break;
    default: pw = 64, ph = 32; break;
    }
}

inline std::uint32_t per_row(std::uint32_t bw, std::uint32_t pw) { return std::max<std::uint32_t>(1, bw * 64 / pw); }

// Calls f(logical page, first physical page) for every logical page the pixel rectangle [x0, x1] x [y0, y1] (inclusive, x1 and y1 below 4096) touches.
template <typename F>
void each_logical(std::uint32_t psm, std::uint32_t bw, std::uint32_t bp, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1, F f) {
    std::uint32_t pw, ph;
    page_dims(psm, pw, ph);
    const std::uint32_t pr = per_row(bw, pw);
    for (std::uint32_t r = y0 / ph; r <= y1 / ph; ++r)
        for (std::uint32_t col = x0 / pw; col <= x1 / pw; ++col) {
            const std::uint32_t logical = col + r * pr;
            f(logical, static_cast<std::uint32_t>((static_cast<std::uint64_t>(bp) * 256 + static_cast<std::uint64_t>(logical) * 8192) / 8192 % kPages));
        }
}

// The physical pages the pixel rectangle [x0, x1] x [y0, y1] (inclusive) of a buffer touches. Empty when x1 < x0 or y1 < y0.
inline PageSet pages_of(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    PageSet s;
    if (x1 < x0 || y1 < y0) return s;
    const bool split = bp % 32 != 0;
    each_logical(psm, bw, bp, x0, y0, x1, y1, [&](std::uint32_t, std::uint32_t p) {
        s.set(p);
        if (split) s.set(p + 1);
    });
    return s;
}

// The size of a block (256 bytes, 32 to a page) in pixels for a pixel format, as read_pixel's tables lay them out.
inline void block_dims(std::uint32_t psm, std::uint32_t &bw_px, std::uint32_t &bh_px) {
    switch (psm) {
    case PSMCT16:
    case PSMCT16S:
    case PSMZ16:
    case PSMZ16S: bw_px = 16, bh_px = 8; break;
    case PSMT8: bw_px = 16, bh_px = 16; break;
    case PSMT4: bw_px = 32, bh_px = 16; break;
    default: bw_px = 8, bh_px = 8; break;
    }
}

// pages_of to the block (#121): with a base that is not a whole page, a logical page the rectangle covers only in part may sit in one physical page alone, as the
// Tsukuba race's mipmapped PSMT4 32x32 texture at block 0x3F58 (blocks 24 and 25 of page 0x1FA) does; pages_of also gives the next page, which a small target owned, and
// the draws went to the CPU renderer. A logical page the rectangle covers whole still spans both. Each partly covered block is asked of read_pixel's addressing.
inline PageSet pages_exact(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    if (bp % 32 == 0 || x1 < x0 || y1 < y0) return pages_of(psm, bp, bw, x0, y0, x1, y1);
    PageSet s;
    std::uint32_t pw, ph, bkw, bkh;
    page_dims(psm, pw, ph);
    block_dims(psm, bkw, bkh);
    const std::uint32_t pr = per_row(bw, pw);
    for (std::uint32_t r = y0 / ph; r <= y1 / ph; ++r)
        for (std::uint32_t col = x0 / pw; col <= x1 / pw; ++col) {
            const std::uint32_t px0 = std::max(x0, col * pw), px1 = std::min(x1, col * pw + pw - 1), py0 = std::max(y0, r * ph), py1 = std::min(y1, r * ph + ph - 1);
            const std::uint32_t first = static_cast<std::uint32_t>((static_cast<std::uint64_t>(bp) * 256 + static_cast<std::uint64_t>(col + r * pr) * 8192) / 8192 % kPages);
            if (px0 == col * pw && px1 == col * pw + pw - 1 && py0 == r * ph && py1 == r * ph + ph - 1) {
                s.set(first), s.set(first + 1);
                continue;
            }
            bool lo = false, hi = false;
            for (std::uint32_t by = py0 / bkh; by <= py1 / bkh && !(lo && hi); ++by)
                for (std::uint32_t bx = px0 / bkw; bx <= px1 / bkw && !(lo && hi); ++bx) {
                    std::uint32_t a, bytes, bits;
                    pixel_bits(psm, bp, bw, bx * bkw, by * bkh, a, bytes, bits);
                    ((((a & (kMemorySize - 1)) >> 13) == first) ? lo : hi) = true;
                }
            if (lo) s.set(first);
            if (hi) s.set(first + 1);
        }
    return s;
}

// The pages of a transfer's rectangle: w x h pixels from (x, y), each coordinate wrapping at 2048 as the GS's transfer does. To the block (pages_exact, #314): GT4's
// 16x16 CT32 upload at block 0x3E68 writes page 0x1F3 only; pages_of's next page, which its 640x2048 view at 0x3E80 draws every frame, was written back for it (a wait
// for the GPU) one frame in three on the Times Square straight.
inline PageSet transfer_pages(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t w, std::uint32_t h) {
    PageSet s;
    if (!w || !h) return s;
    w = std::min<std::uint32_t>(w, 2048), h = std::min<std::uint32_t>(h, 2048);
    const std::uint32_t xs[2][2] = {{x, std::min<std::uint32_t>(x + w, 2048) - 1}, {0, x + w > 2048 ? x + w - 2048 - 1 : 0}};
    const std::uint32_t ys[2][2] = {{y, std::min<std::uint32_t>(y + h, 2048) - 1}, {0, y + h > 2048 ? y + h - 2048 - 1 : 0}};
    for (int i = 0; i < (x + w > 2048 ? 2 : 1); ++i)
        for (int j = 0; j < (y + h > 2048 ? 2 : 1); ++j) s |= pages_exact(psm, bp, bw, xs[i][0], ys[j][0], xs[i][1], ys[j][1]);
    return s;
}

}
