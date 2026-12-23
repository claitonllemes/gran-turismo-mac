// kick-check: an XGKICK posts its whole packet as one message to the render thread, also when the packet wraps the end of VU memory (#368).
//
//   kick-check [cases]        default 20000 random cases; exit 1 at the first difference
//
// Each case fills VU1 memory with random quadwords, writes a chain of random GIF tags from a random address (the last with EOP, or none, so that the packet stops after 1024
// quadwords), and kicks it. The message is compared with the packet copied one quadword at a time. The queue is small, so its own wrap is covered too.

#include "gs/queue.hpp"
#include "hw.hpp"

#include "ps2/vu_ops.hpp"

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <random>
#include <vector>

using namespace ps2;

int main(int argc, char **argv) {
    constexpr std::uint32_t kQwords = 1024;
    const int cases = argc > 1 ? std::atoi(argv[1]) : 20000;
    std::mt19937_64 rng(368);
    const auto rnd = [&](std::uint32_t n) { return static_cast<std::uint32_t>(rng() % n); };
    gs::queue::Ring &ring = gs::queue::render();
    ring.start(40000);
    gs::queue::role() = gs::queue::Role::Vu;
    int wrapped = 0, unended = 0;
    for (int c = 0; c < cases; ++c) {
        for (std::uint32_t i = 0; i < sizeof g_vu1_mem; i += 8) {
            const std::uint64_t v = rng();
            std::memcpy(g_vu1_mem + i, &v, 8);
        }
        const std::uint32_t start = rnd(kQwords), tags = 1 + rnd(6), size = rnd(8) ? 40 : 700;
        const bool ends = rnd(16) != 0;
        std::uint32_t count = 0;
        for (std::uint32_t t = 0; count < kQwords && (t < tags || !ends); ++t) {
            const std::uint64_t flg = rnd(4), nreg = rnd(16), regs = nreg ? nreg : 16, eop = ends && t + 1 == tags;
            const std::uint64_t nloop = rnd(static_cast<std::uint32_t>(flg < 2 ? size / regs + 2 : size));
            const std::uint64_t tag = nloop | eop << 15 | flg << 58 | nreg << 60;
            std::memcpy(g_vu1_mem + (start + count) % kQwords * 16, &tag, 8);
            count += 1 + static_cast<std::uint32_t>(flg == 0 ? nloop * regs : flg == 1 ? (nloop * regs + 1) / 2 : nloop);
        }
        if (count > kQwords) count = kQwords;
        std::vector<std::uint8_t> want(static_cast<std::size_t>(count) * 16);
        for (std::uint32_t i = 0; i < count; ++i) std::memcpy(want.data() + static_cast<std::size_t>(i) * 16, g_vu1_mem + (start + i) % kQwords * 16, 16);
        wrapped += start + count > kQwords;
        unended += !ends;

        vu::kick(1, start + (rnd(2) ? kQwords : 0));  // the address wraps too

        gs::queue::Header h;
        const std::uint8_t *payload = nullptr;
        const bool one =
            ring.peek(h, payload) && h.type == gs::queue::kGif && h.arg0 == 1 && h.arg1 == count && h.bytes == want.size() && !std::memcmp(payload, want.data(), want.size());
        if (one) ring.pop(h);
        if (!one || ring.peek(h, payload)) {
            std::printf("case %d: start %u, %u quadwords: %s\n", c, start, count, one ? "more than one message" : "the message differs");
            return 1;
        }
    }
    std::printf("kick-check: %d cases, 0 differ (%d packets wrapped, %d without EOP)\n", cases, wrapped, unended);
    return 0;
}
