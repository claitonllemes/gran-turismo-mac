// transfer-check: host-to-local uploads (gs::write_image through feed_pixels, #104, #325) write the same GS memory as one gs::write_pixel per pixel, for every format, with
// random buffers, widths, offsets and rectangles, and with the data split into pieces at arbitrary points (a transfer continues across calls).
// (The 24-bit formats are packed three bytes a pixel in a transfer and are not covered.)
// Usage: transfer-check [rounds]    Exit 0 when every round matched.

#include "gs/gs.hpp"
#include "gs/gs_state.hpp"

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
    std::mt19937 rng(12345);
    auto rnd = [&](std::uint32_t n) { return static_cast<std::uint32_t>(rng() % n); };
    int bad = 0;
    for (int round = 0; round < rounds; ++round) {
        const std::uint32_t psm = psms[round % (sizeof psms / sizeof *psms)];
        const std::uint32_t bp = rnd(0x3000), bw = 1 + rnd(16), sax = rnd(300), say = rnd(200), rrw = 1 + rnd(150), rrh = 1 + rnd(90);
        const std::uint32_t bpp = psm == PSMT4 || psm == PSMT4HL || psm == PSMT4HH                       ? 4
                                  : psm == PSMT8 || psm == PSMT8H                                        ? 8
                                  : psm == PSMCT16 || psm == PSMCT16S || psm == PSMZ16 || psm == PSMZ16S ? 16
                                                                                                         : 32;
        const std::uint64_t pixels = static_cast<std::uint64_t>(rrw) * rrh;
        std::vector<std::uint8_t> data((pixels * bpp / 8 + 15) / 16 * 16 + 16);
        for (auto &b : data) b = static_cast<std::uint8_t>(rng());
        std::vector<std::uint8_t> base(kMemorySize);
        for (auto &b : base) b = static_cast<std::uint8_t>(rng());

        // Reference: one write_pixel per pixel, in the transfer's order.
        std::memcpy(memory(), base.data(), kMemorySize);
        for (std::uint64_t i = 0; i < pixels; ++i) {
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
        const std::uint64_t qwords = (pixels * bpp + 127) / 128;
        std::uint64_t done = 0;
        while (done < qwords) {
            const std::uint64_t piece = std::min<std::uint64_t>(1 + rnd(40), qwords - done);
            write_image(data.data() + done * 16, static_cast<std::uint32_t>(piece));
            done += piece;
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
