// License demo guard (#141). The license tests load a demo of the test (the recorded inputs of the example run) from
// `replay/license/*`, encrypted with a float cipher whose key stream is a chain of `mul.s` / `div.s` results
// (0x00579E00, #68). Before the EE FPU was bit-exact (#226), about half of the demos decrypted in the wrong key-stream
// phase: the record count at body + 0x1AA4 read 0x7F7F7F7F and `AutomobileControlRecord::Manager::load` copied 64 KiB
// slots across all of RAM, which crashed the game (#68). With the exact FPU all 592 US demos pass the game's CRC, so the
// guard only stands between a damaged file (a replay on a bad memory card) and that crash.
//
// Both loaders (0x001100D0 and 0x00110230) decrypt the file in place and then call the demo-input virtual with the body
// (a1 = s0 = buffer + header offset); neither checks the cipher's CRC. The hook runs right before that call: when the
// body fails the game's own CRC and is not the single-recorder layout of a sane decrypt, it sets the record count to
// 0xFFFFFFFF. Manager::load then takes its own `n < 0` path and copies nothing: the test plays without its demo
// instead of crashing. Bodies that pass either check are left alone.
//
// Rule, offsets and the CRC formula adapted from GT4Recomp (https://github.com/moesuito/gt4-staticrecomp,
// `native/license_guard.*`, TASK-017), under its MIT license:
//
//   Copyright (c) 2026 João Alano and GT4Recomp contributors
//
//   Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//   documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//   the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to
//   permit persons to whom the Software is furnished to do so, subject to the following conditions:
//
//   The above copyright notice and this permission notice shall be included in all copies or substantial portions of
//   the Software.
//
//   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
//   WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS
//   OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//   OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"

#include <array>
#include <cstdio>

namespace gt4 {

namespace {

constexpr std::uint32_t kBodyOffset = 0x40u;     // header: u32 body offset, u32 body size, u32 unused, u32 key
constexpr std::uint32_t kMaxBodySize = 1u << 20; // license demos are 8-36 KiB
constexpr std::uint32_t kManager = 0x1AA4u;      // record count n of the Manager stream, then one recorder
constexpr std::uint32_t kSkip = 0xFFFFFFFFu;     // n < 0: Manager::load copies no records

constexpr std::array<std::uint32_t, 256> crc_table() {
    std::array<std::uint32_t, 256> t{};
    for (std::uint32_t i = 0; i < 256; ++i) {
        std::uint32_t v = i;
        for (int b = 0; b < 8; ++b) v = (v & 1u) ? (v >> 1) ^ 0xEDB88320u : v >> 1;
        t[i] = v;
    }
    return t;
}
constexpr auto kCrc = crc_table(); // the same reflected CRC-32 as the game's table at 0x00655358

// The game's check: (crc32(body) & 0xFFFFFF) | body[0] << 24 must equal the header key.
bool crc_ok(std::uint32_t body, std::uint32_t size, std::uint32_t key) {
    std::uint32_t v = 0xFFFFFFFFu;
    for (std::uint32_t i = 0; i < size; ++i) v = kCrc[(v ^ ps2::ld8(body + i)) & 0xFFu] ^ (v >> 8);
    v ^= 0xFFFFFFFFu;
    return ((v & 0x00FFFFFFu) | (std::uint32_t{ps2::ld8(body)} << 24)) == key;
}

// A sane decrypt: no records in the Manager stream, then one recorder with frames whose size ends at the body's end.
bool layout_ok(std::uint32_t body, std::uint32_t size) {
    if (size < kManager + 12u) return false;
    const std::uint32_t count = ps2::ld32(body + kManager);
    const std::uint32_t frames = ps2::ld32(body + kManager + 4u);
    const std::uint64_t recorder = ps2::ld32(body + kManager + 8u);
    return count == 0 && frames > 0 && kManager + 4u + ((recorder + 3u) & ~std::uint64_t{3}) == size;
}

} // namespace

bool license_demo(ps2::Cpu &c) {
    const std::uint32_t buffer = c.r[17].w[0]; // s1: the demo file, decrypted in place
    const std::uint32_t body = c.r[16].w[0];   // s0: buffer + header offset, the pointer the virtual receives
    if (buffer >= ps2::kRamSize - 16u) return false;
    const std::uint32_t offset = ps2::ld32(buffer), size = ps2::ld32(buffer + 4u), key = ps2::ld32(buffer + 12u);
    if (offset != kBodyOffset || body != buffer + offset || size > kMaxBodySize || body + size > ps2::kRamSize) {
        std::fprintf(stderr, "[license] demo at 0x%08X: unexpected header (offset 0x%X, size 0x%X), left alone\n", buffer,
                     offset, size);
        return false;
    }
    if (crc_ok(body, size, key) || layout_ok(body, size)) return false;
    std::fprintf(stderr, "[license] demo at 0x%08X did not decrypt (record count 0x%08X): played without its inputs\n",
                 buffer, ps2::ld32(body + kManager));
    ps2::st32(body + kManager, kSkip);
    return false;
}

} // namespace gt4
