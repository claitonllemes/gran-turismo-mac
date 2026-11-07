#pragma once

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
    PageSet without(const PageSet &o) const { PageSet r = *this; return r.remove(o); }
    PageSet operator&(const PageSet &o) const { PageSet r = *this; return r &= o; }
    bool operator==(const PageSet &) const = default;
    template <typename F> void each(F f) const {
        for (std::uint32_t i = 0; i < kPages / 64; ++i)
            for (std::uint64_t v = w[i]; v; v &= v - 1) f(i * 64 + static_cast<std::uint32_t>(std::countr_zero(v)));
    }
};

// The size of a page in pixels for a pixel format (the H formats live in 32-bit pages), as read_pixel uses it.
inline void page_dims(std::uint32_t psm, std::uint32_t &pw, std::uint32_t &ph) {
    switch (psm) {
    case PSMCT16: case PSMCT16S: case PSMZ16: case PSMZ16S: pw = 64, ph = 64; break;
    case PSMT8: pw = 128, ph = 64; break;
    case PSMT4: pw = 128, ph = 128; break;
    default: pw = 64, ph = 32; break;
    }
}

inline std::uint32_t per_row(std::uint32_t bw, std::uint32_t pw) { return std::max<std::uint32_t>(1, bw * 64 / pw); }

// Calls f(logical page, first physical page) for every logical page the pixel rectangle [x0, x1] x [y0, y1] (inclusive, x1 and y1 below 4096) touches.
template <typename F> void each_logical(std::uint32_t psm, std::uint32_t bw, std::uint32_t bp, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1, F f) {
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

// The pages of a transfer's rectangle: w x h pixels from (x, y), each coordinate wrapping at 2048 as the GS's transfer does.
inline PageSet transfer_pages(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t w, std::uint32_t h) {
    PageSet s;
    if (!w || !h) return s;
    w = std::min<std::uint32_t>(w, 2048), h = std::min<std::uint32_t>(h, 2048);
    const std::uint32_t xs[2][2] = {{x, std::min<std::uint32_t>(x + w, 2048) - 1}, {0, x + w > 2048 ? x + w - 2048 - 1 : 0}};
    const std::uint32_t ys[2][2] = {{y, std::min<std::uint32_t>(y + h, 2048) - 1}, {0, y + h > 2048 ? y + h - 2048 - 1 : 0}};
    for (int i = 0; i < (x + w > 2048 ? 2 : 1); ++i)
        for (int j = 0; j < (y + h > 2048 ? 2 : 1); ++j) s |= pages_of(psm, bp, bw, xs[i][0], ys[j][0], xs[i][1], ys[j][1]);
    return s;
}

}
