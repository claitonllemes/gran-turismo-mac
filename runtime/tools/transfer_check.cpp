// transfer-check: host-to-local uploads (gs::write_image through feed_pixels, #104, #325) write the same GS memory as one gs::write_pixel per pixel, for every format, with
// random buffers, widths, offsets and rectangles, and with the data split into pieces at arbitrary points (a transfer continues across calls). Half of the rounds start on a
// block, most of them with pieces that hold whole block rows, which CT32 and 4-bit write a block at a time (#364). Buffers may run past the end of GS memory and rectangles past
// pixel 2047, some transfers stop half way, some get more data than they need, and the transfer's own position is compared after every piece.
// (The 24-bit formats are packed three bytes a pixel in a transfer and are not covered.)
// Usage: transfer-check [rounds] [seed]    Exit 0 when every round matched. Runs with different seeds may go side by side.

#include "gs/gs.hpp"
#include "gs/gs_state.hpp"

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <random>
#include <vector>

using namespace ps2::gs;

int main(int argc, char **argv) {
    unsetenv("PS2_GS_RENDERER");  // no Metal backend: only GS memory is compared
    init();
    const int rounds = argc > 1 ? std::atoi(argv[1]) : 300;
    const std::uint32_t psms[] = {PSMCT32, PSMZ32, PSMCT16, PSMCT16S, PSMZ16, PSMZ16S, PSMT8, PSMT4, PSMT8H, PSMT4HL, PSMT4HH};
    std::mt19937 rng(argc > 2 ? static_cast<std::uint32_t>(std::atoi(argv[2])) : 12345u);
    auto rnd = [&](std::uint32_t n) { return static_cast<std::uint32_t>(rng() % n); };
    int bad = 0;
    for (int round = 0; round < rounds; ++round) {
        const std::uint32_t psm = psms[round % (sizeof psms / sizeof *psms)];
        const bool aligned = rnd(2), big = rnd(4) != 0;
        const std::uint32_t bp = rnd(0x4000), bw = rnd(17);
        std::uint32_t sax = rnd(8) ? rnd(300) : 1900 + rnd(148), say = rnd(8) ? rnd(200) : 1980 + rnd(68);
        std::uint32_t rrw = rnd(16) ? 1 + rnd(300) : 1900 + rnd(500), rrh = 1 + rnd(90);
        if (aligned) sax &= ~31u, say &= ~15u;
        if (aligned && rnd(2)) rrw = (rrw + 31) & ~31u;
        const std::uint32_t bpp = psm == PSMT4 || psm == PSMT4HL || psm == PSMT4HH                       ? 4
                                  : psm == PSMT8 || psm == PSMT8H                                        ? 8
                                  : psm == PSMCT16 || psm == PSMCT16S || psm == PSMZ16 || psm == PSMZ16S ? 16
                                                                                                         : 32;
        const std::uint64_t pixels = static_cast<std::uint64_t>(rrw) * rrh;
        std::vector<std::uint8_t> data((pixels * bpp / 8 + 15) / 16 * 16 + 32);
        for (auto &b : data) b = static_cast<std::uint8_t>(rng());
        std::vector<std::uint8_t> base(kMemorySize);
        for (std::size_t i = 0; i < base.size(); i += 4) {
            const std::uint32_t v = static_cast<std::uint32_t>(rng());
            std::memcpy(base.data() + i, &v, 4);
        }

        const std::uint64_t qwords = (pixels * bpp + 127) / 128 + rnd(2), sent = rnd(4) ? qwords : 1 + rnd(static_cast<std::uint32_t>(qwords));

        // Reference: one write_pixel per pixel, in the transfer's order.
        std::memcpy(memory(), base.data(), kMemorySize);
        for (std::uint64_t i = 0; i < std::min(pixels, sent * 128 / bpp); ++i) {
            std::uint32_t v;
            if (bpp == 32) std::memcpy(&v, data.data() + i * 4, 4);
            else if (bpp == 16) v = data[i * 2] | (data[i * 2 + 1] << 8);
            else if (bpp == 8) v = data[i];
            else v = (data[i / 2] >> ((i & 1u) * 4)) & 15u;
            write_pixel(psm, bp, bw, (sax + i % rrw) & 0x7FFu, (say + i / rrw) & 0x7FFu, v);
        }
        std::vector<std::uint8_t> want(memory(), memory() + kMemorySize);

        // The transfer, in pieces of whole quadwords.
        std::memcpy(memory(), base.data(), kMemorySize);
        write(0x50, static_cast<std::uint64_t>(bp) << 32 | static_cast<std::uint64_t>(bw) << 48 | static_cast<std::uint64_t>(psm) << 56);
        write(0x51, static_cast<std::uint64_t>(sax) << 32 | static_cast<std::uint64_t>(say) << 48);
        write(0x52, static_cast<std::uint64_t>(rrw) | static_cast<std::uint64_t>(rrh) << 32);
        write(0x53, 0);
        std::uint64_t done = 0;
        bool position = true;
        while (done < sent) {
            const std::uint64_t piece = std::min<std::uint64_t>(1 + rnd(big ? 6000 : 40), sent - done);
            write_image(data.data() + done * 16, static_cast<std::uint32_t>(piece));
            done += piece;
            const std::uint64_t at = std::min(pixels, done * 128 / bpp);
            const detail::Transfer &t = detail::g_transfer;
            position &= t.active == (at < pixels) && t.x == at % rrw && t.y == at / rrw;
        }
        if (!position) {
            std::printf("round %d psm 0x%02X bp %u bw %u at (%u,%u) %ux%u: the transfer's position differs\n", round, psm, bp, bw, sax, say, rrw, rrh);
            ++bad;
        }
        if (std::memcmp(memory(), want.data(), kMemorySize)) {
            std::size_t at = 0;
            while (memory()[at] == want[at]) ++at;
            std::printf("round %d psm 0x%02X bp %u bw %u at (%u,%u) %ux%u: first difference at byte 0x%zX\n", round, psm, bp, bw, sax, say, rrw, rrh, at);
            ++bad;
        }
    }
    std::printf("transfer-check: %d rounds, %d differ\n", rounds, bad);
    return bad ? 1 : 0;
}
