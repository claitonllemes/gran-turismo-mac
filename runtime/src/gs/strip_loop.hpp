#pragma once

// A run of whole ST / RGBAQ / XYZF2 loops of a PACKED tag drawing a triangle strip, decoded without the register writes (#360): 77-81 % of a race's vertices, 29-34 loops a tag.
// Each loop makes its vertex from its own 48 bytes (RGBAQ takes the Q its ST latched), so a loop whose no-kick bit is set is decoded only when a later triangle or the end of the
// run needs it. The state is what write_packed leaves, at every drawing kick and at the end; vertex-check compares the two.

#include "gs.hpp"

#include <cstring>

namespace ps2::gs {

inline constexpr std::size_t kStripLoopBytes = 48;
inline constexpr std::uint32_t kStripLoopRegs = 0x412;  // ST, RGBAQ, XYZF2

inline bool strip_loop_draws(const std::uint8_t *loop) { return !(loop[45] & 0x80u); }  // XYZF2's bit 111 (ADC)

// The vertex of the loop, with the UV it leaves alone.
inline void strip_loop_vertex(const std::uint8_t *loop, std::uint32_t uv_u, std::uint32_t uv_v, Vertex &v) {
    std::uint32_t w[12];
    std::memcpy(w, loop, sizeof w);
    v.x = w[8] & 0xFFFFu;
    v.y = w[9] & 0xFFFFu;
    v.z = (w[10] >> 4) & 0xFFFFFFu;
    v.r = static_cast<std::uint8_t>(w[4]);
    v.g = static_cast<std::uint8_t>(w[5]);
    v.b = static_cast<std::uint8_t>(w[6]);
    v.a = static_cast<std::uint8_t>(w[7]);
    std::memcpy(&v.q, &w[2], 4);
    std::memcpy(&v.s, &w[0], 4);
    std::memcpy(&v.t, &w[1], 4);
    v.u = uv_u;
    v.v = uv_v;
    v.f = static_cast<std::uint8_t>(w[11] >> 4);
}

// ST, RGBAQ and the latched Q as the loop leaves them.
inline void strip_loop_registers(const std::uint8_t *loop, State &s) {
    std::uint32_t w[8];
    std::memcpy(w, loop, sizeof w);
    std::memcpy(&s.st, loop, 8);
    std::memcpy(&s.q, &w[2], 4);
    s.rgbaq = (w[4] & 0xFFu) | ((w[5] & 0xFFu) << 8) | ((w[6] & 0xFFu) << 16) | ((w[7] & 0xFFu) << 24) | (static_cast<std::uint64_t>(w[2]) << 32);
}

// Runs `loops` loops on `s`, whose PRIM is a triangle strip with at most two vertices queued. `draw` is called with the triangle in s.queue, before the queue moves on. Returns how
// many loops had the no-kick bit clear, the ones that only fill the queue included.
template <typename Draw>
std::uint32_t strip_loop(State &s, const std::uint8_t *data, std::uint32_t loops, Draw &&draw) {
    if (!loops) return 0;
    const std::uint32_t u = static_cast<std::uint32_t>(s.uv) & 0x3FFFu, v = static_cast<std::uint32_t>(s.uv >> 16) & 0x3FFFu;
    const auto at = [&](std::uint32_t i) { return data + i * kStripLoopBytes; };
    std::uint32_t i = 0, kicks = 0;
    for (; i < loops && s.count < 2; ++i) {
        strip_loop_vertex(at(i), u, v, s.queue[s.count++]);
        kicks += strip_loop_draws(at(i));
    }
    if (i < loops) {
        std::uint32_t next = i;  // the first loop not in the queue, whose slots 0 and 1 hold the two vertices before it
        // Brings slots 0 and 1 to the two vertices before loop `end`.
        const auto fill = [&](std::uint32_t end) {
            if (next == end) return;
            if (end - next == 1) s.queue[0] = s.queue[1];
            else strip_loop_vertex(at(end - 2), u, v, s.queue[0]);
            strip_loop_vertex(at(end - 1), u, v, s.queue[1]);
        };
        for (; i < loops; ++i) {
            if (!strip_loop_draws(at(i))) continue;
            ++kicks;
            fill(i);
            strip_loop_vertex(at(i), u, v, s.queue[2]);
            strip_loop_registers(at(i), s);
            s.count = 3;
            draw();
            s.queue[0] = s.queue[1];
            s.queue[1] = s.queue[2];
            s.count = 2;
            next = i + 1;
        }
        fill(loops);
        s.queue[2] = s.queue[1];
    }
    strip_loop_registers(at(loops - 1), s);
    return kicks;
}

}
