// vertex-check: whole ST / RGBAQ / XYZF2 loops of a triangle strip decoded at once (strip_loop.hpp, #360) against the same loops written one register at a time (write_packed).
//
//   vertex-check [cases]        default 200000 random cases; exit 1 at the first difference
//
// Each case is a random strip (NLOOP 1-70, no-kick bits from never to always, all bits of every quadword random, NaN among the floats) on a random state with 0-2 vertices queued. It
// is run three ways: write_packed; strip_loop with the triangles recorded; and gif::render with the packet cut at random quadwords, so loops split across packets are covered, and
// with a PRIM in the tag in half of the cases. Compared: the registers and the queue at every triangle and at the end, and the number of triangles. The scissor is one pixel.

#include "gs/gif.hpp"
#include "gs/gs.hpp"
#include "gs/strip_loop.hpp"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <random>
#include <vector>

using namespace ps2;

namespace {

struct Seen {
    std::uint64_t rgbaq, st, uv;
    std::uint32_t q;
    gs::Vertex v[3];
};

std::uint32_t bits(float f) {
    std::uint32_t b;
    std::memcpy(&b, &f, 4);
    return b;
}

bool same(const gs::Vertex &a, const gs::Vertex &b) {
    return a.x == b.x && a.y == b.y && a.z == b.z && a.r == b.r && a.g == b.g && a.b == b.b && a.a == b.a && bits(a.q) == bits(b.q) && bits(a.s) == bits(b.s) &&
           bits(a.t) == bits(b.t) && a.u == b.u && a.v == b.v && a.f == b.f;
}

bool same(const Seen &a, const Seen &b) {
    return a.rgbaq == b.rgbaq && a.st == b.st && a.uv == b.uv && a.q == b.q && same(a.v[0], b.v[0]) && same(a.v[1], b.v[1]) && same(a.v[2], b.v[2]);
}

Seen seen(const gs::State &s) { return {s.rgbaq, s.st, s.uv, bits(s.q), {s.queue[0], s.queue[1], s.queue[2]}}; }

bool same(const gs::State &a, const gs::State &b) { return same(seen(a), seen(b)) && a.count == b.count && a.prim == b.prim && a.fog == b.fog; }

}

int main(int argc, char **argv) {
    const long cases = argc > 1 ? std::atol(argv[1]) : 200000;
    gs::init();
    std::mt19937_64 rng(360);
    std::uint64_t triangles = 0, vertices = 0;
    std::vector<Reg128> packet;
    std::vector<Seen> want, got;
    for (long n = 0; n < cases; ++n) {
        const std::uint32_t loops = rng() % 4 ? 1 + rng() % 8 : 1 + rng() % 70, no_kick = rng() % 5;
        const bool pre = rng() & 1u;
        packet.assign(1 + loops * 3, Reg128{});
        packet[0].d[0] = loops | 0x8000u | (static_cast<std::uint64_t>(pre) << 46) | (4ull << 47) | (3ull << 60);
        packet[0].d[1] = 0x412u | (rng() << 12);
        for (std::uint32_t i = 0; i < loops; ++i) {
            for (int r = 0; r < 3; ++r) packet[1 + i * 3 + r].d[0] = rng(), packet[1 + i * 3 + r].d[1] = rng();
            if (rng() % 16 == 0) packet[1 + i * 3].w[2] = 0x7FC00001u;
            std::uint64_t &xyzf = packet[3 + i * 3].d[1];
            xyzf = (xyzf & ~(1ull << 47)) | (static_cast<std::uint64_t>(rng() % 4 < no_kick) << 47);
        }
        const auto *bytes = reinterpret_cast<const std::uint8_t *>(packet.data());

        gs::State start{};
        start.prim = 4 | (rng() & 0x7F8u);
        start.uv = rng(), start.st = rng(), start.rgbaq = rng(), start.fog = rng();
        for (gs::Vertex &v : start.queue)
            v = {
                static_cast<std::uint32_t>(rng() & 0xFFFFu), static_cast<std::uint32_t>(rng() & 0xFFFFu), static_cast<std::uint32_t>(rng()), 1, 2, 3, 4, 1.0f, 2.0f, 3.0f, 5, 6, 7};
        start.count = static_cast<int>(rng() % 3);
        start.q = 1.0f;  // as the tag leaves it

        // One register write at a time. A triangle leaves its last vertex in slot 2, so its queue is slots 0 and 1 from before the write and slot 2 from after it.
        want.clear(), got.clear();
        gs::g_state = start;
        for (std::uint32_t i = 0; i < loops * 3; ++i) {
            const gs::State before = gs::g_state;
            const std::uint64_t drawn = gs::primitives_drawn();
            gs::write_packed(0x412u >> (i % 3 * 4) & 0xFu, packet[1 + i]);
            if (gs::primitives_drawn() == drawn) continue;
            Seen t = seen(gs::g_state);
            t.v[0] = before.queue[0], t.v[1] = before.queue[1];
            want.push_back(t);
        }
        const gs::State end = gs::g_state;

        gs::State s = start;
        std::uint32_t kicks = 0;
        for (std::uint32_t i = 0; i < loops; ++i) kicks += !((packet[3 + i * 3].d[1] >> 47) & 1u);
        const std::uint32_t counted = gs::strip_loop(s, bytes + 16, loops, [&] {
            got.push_back(seen(s));
            if (s.count != 3) std::printf("case %ld: a triangle with %d vertices queued\n", n, s.count), std::exit(1);
        });
        bool ok = same(s, end) && got.size() == want.size() && counted == kicks;
        for (std::size_t i = 0; ok && i < want.size(); ++i) ok = same(want[i], got[i]);
        if (!ok) {
            std::printf("case %ld: strip_loop differs (%u loops, %d queued, %zu triangles, %zu wanted)\n", n, loops, start.count, got.size(), want.size());
            return 1;
        }

        // The whole packet, cut where it falls; a PRIM in the tag empties the queue first.
        gs::State ref = start;
        if (pre) ref.prim = 4, ref.count = 0;
        gs::g_state = ref;
        std::uint64_t drawn = gs::primitives_drawn();
        for (std::uint32_t i = 0; i < loops * 3; ++i) gs::write_packed(0x412u >> (i % 3 * 4) & 0xFu, packet[1 + i]);
        const gs::State whole = gs::g_state;
        const std::uint64_t wanted = gs::primitives_drawn() - drawn;
        gs::g_state = start;
        drawn = gs::primitives_drawn();
        const std::uint32_t total = 1 + loops * 3;
        for (std::uint32_t i = 0; i < total;) {
            const std::uint32_t take = rng() % 3 ? total - i : 1 + static_cast<std::uint32_t>(rng() % (total - i));
            gif::render(1, bytes + i * 16, take);
            i += take;
        }
        if (!same(gs::g_state, whole) || gs::primitives_drawn() - drawn != wanted || gif::busy(1)) {
            std::printf("case %ld: gif::render differs (%u loops, %d queued, PRIM in the tag %d)\n", n, loops, start.count, pre);
            return 1;
        }
        triangles += want.size(), vertices += loops;
    }
    std::printf("vertex-check: %ld cases, %llu vertices, %llu triangles: no difference\n", cases, static_cast<unsigned long long>(vertices),
                static_cast<unsigned long long>(triangles));
    return 0;
}
