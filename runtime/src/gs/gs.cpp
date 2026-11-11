#include "gs.hpp"

#include "census.hpp"
#include "hw/draw.hpp"
#include "hw/metal.hpp"
#include "hw/proto.hpp"
#include "gif.hpp"
#include "queue.hpp"
#include "raster.hpp"
#include "record.hpp"
#include "../hw.hpp"
#include "gpu/gpu.hpp"

#include "ps2/state.hpp"
#include "ps2/video.hpp"
#include "ps2/system.hpp"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <stdexcept>
#include <string>
#include <functional>
#include <mutex>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

namespace ps2::gs {

State g_state;
std::uint32_t g_setup_generation = 0;

void serve_state(const void *payload);

namespace {

alignas(64) std::uint8_t g_memory[kMemorySize];

std::uint64_t g_pmode, g_smode1, g_smode2, g_srfsh, g_synch1, g_synch2, g_syncv;
std::uint64_t g_dispfb[2], g_display[2], g_extbuf, g_extdata, g_extwrite, g_bgcolor;
std::uint64_t g_csr = 0x551B4000ull, g_imr = 0x7F00ull, g_busdir, g_siglblid;
std::uint32_t g_finish_pending = 0;
std::uint64_t g_primitives = 0;

bool gpu_on() { return gpu::mode() != gpu::Mode::off; }
bool cpu_raster() { return gpu::mode() != gpu::Mode::primary; }

bool trace_display() {
    static const bool enabled = std::getenv("PS2_TRACE_DISPLAY") != nullptr;
    return enabled;
}
std::uint64_t g_writes[128];
std::vector<std::uint32_t> g_gpu_frame;
bool g_odd_field = false;

struct Transfer {
    bool active = false;
    std::uint32_t x = 0, y = 0;
    std::uint32_t pending_bits = 0, pending = 0;
} g_transfer;

std::uint32_t g_off32[32][64], g_offz32[32][64];
std::uint32_t g_off16[64][64], g_off16s[64][64], g_offz16[64][64], g_offz16s[64][64];
std::uint32_t g_off8[64][128], g_off4[128][128];

const int kBlock32[4][8] = {{0, 1, 4, 5, 16, 17, 20, 21}, {2, 3, 6, 7, 18, 19, 22, 23}, {8, 9, 12, 13, 24, 25, 28, 29}, {10, 11, 14, 15, 26, 27, 30, 31}};
const int kBlockZ32[4][8] = {{24, 25, 28, 29, 8, 9, 12, 13}, {26, 27, 30, 31, 10, 11, 14, 15}, {16, 17, 20, 21, 0, 1, 4, 5}, {18, 19, 22, 23, 2, 3, 6, 7}};
const int kColumn32[2][8] = {{0, 1, 4, 5, 8, 9, 12, 13}, {2, 3, 6, 7, 10, 11, 14, 15}};
const int kBlock16[8][4] = {{0, 2, 8, 10}, {1, 3, 9, 11}, {4, 6, 12, 14}, {5, 7, 13, 15}, {16, 18, 24, 26}, {17, 19, 25, 27}, {20, 22, 28, 30}, {21, 23, 29, 31}};
const int kBlock16S[8][4] = {{0, 2, 16, 18}, {1, 3, 17, 19}, {8, 10, 24, 26}, {9, 11, 25, 27}, {4, 6, 20, 22}, {5, 7, 21, 23}, {12, 14, 28, 30}, {13, 15, 29, 31}};
const int kBlockZ16[8][4] = {{24, 26, 16, 18}, {25, 27, 17, 19}, {28, 30, 20, 22}, {29, 31, 21, 23}, {8, 10, 0, 2}, {9, 11, 1, 3}, {12, 14, 4, 6}, {13, 15, 5, 7}};
const int kBlockZ16S[8][4] = {{24, 26, 8, 10}, {25, 27, 9, 11}, {16, 18, 0, 2}, {17, 19, 1, 3}, {28, 30, 12, 14}, {29, 31, 13, 15}, {20, 22, 4, 6}, {21, 23, 5, 7}};
const int kColumn16[2][16] = {{0, 2, 8, 10, 16, 18, 24, 26, 1, 3, 9, 11, 17, 19, 25, 27}, {4, 6, 12, 14, 20, 22, 28, 30, 5, 7, 13, 15, 21, 23, 29, 31}};
const int kColumnWord[2][2][8] = {{{0, 1, 4, 5, 8, 9, 12, 13}, {2, 3, 6, 7, 10, 11, 14, 15}}, {{8, 9, 12, 13, 0, 1, 4, 5}, {10, 11, 14, 15, 2, 3, 6, 7}}};

void build_tables() {
    for (int y = 0; y < 32; ++y)
        for (int x = 0; x < 64; ++x) {
            const int column = (y & 7) / 2, cy = y & 1, cx = x & 7;
            g_off32[y][x] = static_cast<std::uint32_t>(kBlock32[y / 8][x / 8] * 256 + column * 64 + kColumn32[cy][cx] * 4);
            g_offz32[y][x] = static_cast<std::uint32_t>(kBlockZ32[y / 8][x / 8] * 256 + column * 64 + kColumn32[cy][cx] * 4);
        }
    for (int y = 0; y < 64; ++y)
        for (int x = 0; x < 64; ++x) {
            const int column = (y & 7) / 2, cy = y & 1, cx = x & 15;
            const int inner = column * 64 + kColumn16[cy][cx] * 2;
            g_off16[y][x] = static_cast<std::uint32_t>(kBlock16[y / 8][x / 16] * 256 + inner);
            g_off16s[y][x] = static_cast<std::uint32_t>(kBlock16S[y / 8][x / 16] * 256 + inner);
            g_offz16[y][x] = static_cast<std::uint32_t>(kBlockZ16[y / 8][x / 16] * 256 + inner);
            g_offz16s[y][x] = static_cast<std::uint32_t>(kBlockZ16S[y / 8][x / 16] * 256 + inner);
        }
    for (int y = 0; y < 64; ++y)
        for (int x = 0; x < 128; ++x) {
            const int block = kBlock32[(y / 16) & 3][(x / 16) & 7];
            int wx = x % 16, wy = y % 16;
            const int column = wy / 4;
            wy %= 4;
            std::uint32_t table = static_cast<std::uint32_t>((wy & 2) >> 1);
            const std::uint32_t byte = static_cast<std::uint32_t>(((wx & 8) >> 2) + ((wy & 2) >> 1));
            table ^= static_cast<std::uint32_t>((y / 4) & 1);
            g_off8[y][x] = static_cast<std::uint32_t>(block * 256 + column * 64 + kColumnWord[table][wy & 1][wx & 7] * 4) + byte;
        }
    for (int y = 0; y < 128; ++y)
        for (int x = 0; x < 128; ++x) {
            const int block = kBlock16[(y / 16) & 7][(x / 32) & 3];
            int wx = x % 32, wy = y % 16;
            const int column = wy / 4;
            wy %= 4;
            const std::uint32_t shift = static_cast<std::uint32_t>((wx & 0x18) + ((wy & 2) << 1));
            const std::uint32_t nibble = shift / 4;
            std::uint32_t table = static_cast<std::uint32_t>((wy & 2) >> 1);
            table ^= static_cast<std::uint32_t>(column & 1);
            g_off4[y][x] = static_cast<std::uint32_t>((column * 64 + block * 256 + kColumnWord[table][wy & 1][wx & 7] * 4) * 2) + nibble;
        }
}

std::uint32_t wrap(std::uint32_t a) { return a & (kMemorySize - 1); }

template <typename T>
T get(std::uint32_t a) {
    T v;
    std::memcpy(&v, g_memory + wrap(a), sizeof v);
    return v;
}

template <typename T>
void put(std::uint32_t a, T v) { std::memcpy(g_memory + wrap(a), &v, sizeof v); }

std::uint32_t page_address(std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t pw, std::uint32_t ph) {
    const std::uint32_t per_row = std::max<std::uint32_t>(1, bw * 64 / pw);
    return bp * 256 + ((x / pw) + (y / ph) * per_row) * 8192;
}

void raise(std::uint32_t bit) {
    g_csr |= bit;
    if (!(g_imr & (bit << 8))) hw::intc_raise(0);
}

std::uint32_t bits_per_pixel(std::uint32_t psm) {
    switch (psm) {
    case PSMCT24: case PSMZ24: return 24;
    case PSMCT16: case PSMCT16S: case PSMZ16: case PSMZ16S: return 16;
    case PSMT8: return 8;
    case PSMT4: return 4;
    case PSMT8H: return 8;
    case PSMT4HL: case PSMT4HH: return 4;
    default: return 32;
    }
}

struct DownloadKey {
    std::uint64_t buf, pos, reg;
    std::uint32_t offset, qwords;
    bool operator==(const DownloadKey &) const = default;
};

struct CachedDownload {
    DownloadKey key;
    std::vector<std::uint8_t> data;
    std::uint64_t used;
};

std::mutex g_cache_mutex;
std::vector<CachedDownload> g_download_cache;
std::uint64_t g_cache_clock = 0;
DownloadKey g_shadow{};

void remember(const DownloadKey &key, const std::uint8_t *data, std::size_t bytes) {
    std::lock_guard lock(g_cache_mutex);
    auto it = std::find_if(g_download_cache.begin(), g_download_cache.end(), [&](const CachedDownload &c) { return c.key == key; });
    if (it == g_download_cache.end()) {
        if (g_download_cache.size() >= 16)
            g_download_cache.erase(std::min_element(g_download_cache.begin(), g_download_cache.end(),
                                                    [](const CachedDownload &a, const CachedDownload &b) { return a.used < b.used; }));
        it = g_download_cache.insert(g_download_cache.end(), CachedDownload{key, {}, 0});
    }
    it->data.assign(data, data + bytes);
    it->used = ++g_cache_clock;
}

void forget(const DownloadKey &key) {
    std::lock_guard lock(g_cache_mutex);
    std::erase_if(g_download_cache, [&](const CachedDownload &c) { return c.key == key; });
}

std::vector<std::pair<std::uint32_t, std::uint32_t>> g_seen_ranges;
// Downloads the compute renderer read back from the GPU synchronously (the hardware renderer counts its own: hwdraw::readbacks).
std::atomic<std::uint64_t> g_gpu_readbacks{0};
std::uint32_t g_transfer_serial = 0, g_stale_first = 0, g_stale_bytes = 0;
bool g_transfer_stale = false;

void download_source(const State &s) {
    const std::uint32_t sbp = static_cast<std::uint32_t>(s.bitbltbuf) & 0x3FFFu, sbw = static_cast<std::uint32_t>(s.bitbltbuf >> 16) & 0x3Fu;
    const std::uint32_t spsm = static_cast<std::uint32_t>(s.bitbltbuf >> 24) & 0x3Fu;
    const std::uint32_t x = static_cast<std::uint32_t>(s.trxpos) & 0x7FFu, y = static_cast<std::uint32_t>(s.trxpos >> 16) & 0x7FFu;
    const std::uint32_t w = static_cast<std::uint32_t>(s.trxreg) & 0xFFFu, h = static_cast<std::uint32_t>(s.trxreg >> 32) & 0xFFFu;
    const bool half = bits_per_pixel(spsm) == 16;
    const std::uint32_t pw = spsm == PSMT8 || spsm == PSMT4 ? 128 : 64, ph = spsm == PSMT4 ? 128 : spsm == PSMT8 || half ? 64 : 32;
    const std::uint32_t first = page_address(sbp, sbw, x, y, pw, ph);
    const std::uint32_t end = page_address(sbp, sbw, x + w - 1, y + h - 1, pw, ph) + 8192;
    ++g_transfer_serial;
    g_transfer_stale = false;
    if (!w || !h || x + w > 2048 || y + h > 2048 || end > kMemorySize) {
        gpu::download(g_memory);
        g_gpu_readbacks.fetch_add(1, std::memory_order_relaxed);
        return;
    }
    const std::pair<std::uint32_t, std::uint32_t> range{first, end - first};
    if (queue::active() && std::find(g_seen_ranges.begin(), g_seen_ranges.end(), range) != g_seen_ranges.end()) {
        gpu::download_async(g_memory, first, end - first, g_transfer_serial);
        g_transfer_stale = true;
        g_stale_first = first;
        g_stale_bytes = end - first;
        return;
    }
    gpu::download(g_memory, first, end - first);
    g_gpu_readbacks.fetch_add(1, std::memory_order_relaxed);
    g_seen_ranges.push_back(range);
    if (g_seen_ranges.size() > 8) g_seen_ranges.erase(g_seen_ranges.begin());
}

void exact_download() {
    if (!g_transfer_stale) return;
    g_transfer_stale = false;
    if (!gpu::finish_download(g_transfer_serial)) {
        gpu::download(g_memory, g_stale_first, g_stale_bytes);
        g_gpu_readbacks.fetch_add(1, std::memory_order_relaxed);
    }
}

// write_pixel, inlined where the format is known per call (feed_image, #104).
[[gnu::always_inline]] inline void write_px(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t value) {
    switch (psm) {
    case PSMCT32: put<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63], value); break;
    case PSMZ32: put<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_offz32[y & 31][x & 63], value); break;
    case PSMCT24: {
        const std::uint32_t a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63];
        put<std::uint32_t>(a, (get<std::uint32_t>(a) & 0xFF000000u) | (value & 0xFFFFFFu));
        break;
    }
    case PSMZ24: {
        const std::uint32_t a = page_address(bp, bw, x, y, 64, 32) + g_offz32[y & 31][x & 63];
        put<std::uint32_t>(a, (get<std::uint32_t>(a) & 0xFF000000u) | (value & 0xFFFFFFu));
        break;
    }
    case PSMCT16: put<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_off16[y & 63][x & 63], static_cast<std::uint16_t>(value)); break;
    case PSMCT16S: put<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_off16s[y & 63][x & 63], static_cast<std::uint16_t>(value)); break;
    case PSMZ16: put<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_offz16[y & 63][x & 63], static_cast<std::uint16_t>(value)); break;
    case PSMZ16S: put<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_offz16s[y & 63][x & 63], static_cast<std::uint16_t>(value)); break;
    case PSMT8: put<std::uint8_t>(page_address(bp, bw, x, y, 128, 64) + g_off8[y & 63][x & 127], static_cast<std::uint8_t>(value)); break;
    case PSMT4: {
        const std::uint32_t n = g_off4[y & 127][x & 127];
        const std::uint32_t a = page_address(bp, bw, x, y, 128, 128) + n / 2;
        std::uint8_t b = get<std::uint8_t>(a);
        b = (n & 1u) ? static_cast<std::uint8_t>((b & 0x0Fu) | ((value & 15u) << 4)) : static_cast<std::uint8_t>((b & 0xF0u) | (value & 15u));
        put<std::uint8_t>(a, b);
        break;
    }
    case PSMT8H: {
        const std::uint32_t a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63];
        put<std::uint32_t>(a, (get<std::uint32_t>(a) & 0x00FFFFFFu) | (value << 24));
        break;
    }
    case PSMT4HL: {
        const std::uint32_t a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63];
        put<std::uint32_t>(a, (get<std::uint32_t>(a) & 0xF0FFFFFFu) | ((value & 15u) << 24));
        break;
    }
    case PSMT4HH: {
        const std::uint32_t a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63];
        put<std::uint32_t>(a, (get<std::uint32_t>(a) & 0x0FFFFFFFu) | ((value & 15u) << 28));
        break;
    }
    default: put<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63], value); break;
    }
}

// #114: the bits of GS memory a host upload writes, for hwdraw's merge of the upload into the target that owns a page. The same addresses as write_px, a mask instead of the value.
std::uint8_t *g_wmask = nullptr;
std::uint32_t g_wmask_lo = ~0u, g_wmask_hi = 0;

void mark_bits(std::uint32_t a, std::uint32_t bytes, std::uint32_t bits) {
    for (std::uint32_t i = 0; i < bytes; ++i) {
        const std::uint32_t at = wrap(a + i);
        g_wmask[at] |= static_cast<std::uint8_t>(bits >> (8 * i));
        g_wmask_lo = std::min(g_wmask_lo, at), g_wmask_hi = std::max(g_wmask_hi, at + 1);
    }
}

// The bytes and bits of GS memory that pixel (x, y) of a buffer in `psm` occupies: `bytes` bytes from `a` (not wrapped), `bits` the mask over them (byte i in bits 8i..8i+7).
void px_bits(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t &a, std::uint32_t &bytes, std::uint32_t &bits) {
    bytes = 4, bits = 0xFFFFFFFFu;
    switch (psm) {
    case PSMZ32: a = page_address(bp, bw, x, y, 64, 32) + g_offz32[y & 31][x & 63]; break;
    case PSMCT24: a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63], bits = 0x00FFFFFFu; break;
    case PSMZ24: a = page_address(bp, bw, x, y, 64, 32) + g_offz32[y & 31][x & 63], bits = 0x00FFFFFFu; break;
    case PSMCT16: a = page_address(bp, bw, x, y, 64, 64) + g_off16[y & 63][x & 63], bytes = 2, bits = 0xFFFFu; break;
    case PSMCT16S: a = page_address(bp, bw, x, y, 64, 64) + g_off16s[y & 63][x & 63], bytes = 2, bits = 0xFFFFu; break;
    case PSMZ16: a = page_address(bp, bw, x, y, 64, 64) + g_offz16[y & 63][x & 63], bytes = 2, bits = 0xFFFFu; break;
    case PSMZ16S: a = page_address(bp, bw, x, y, 64, 64) + g_offz16s[y & 63][x & 63], bytes = 2, bits = 0xFFFFu; break;
    case PSMT8: a = page_address(bp, bw, x, y, 128, 64) + g_off8[y & 63][x & 127], bytes = 1, bits = 0xFFu; break;
    case PSMT4: {
        const std::uint32_t n = g_off4[y & 127][x & 127];
        a = page_address(bp, bw, x, y, 128, 128) + n / 2, bytes = 1, bits = (n & 1u) ? 0xF0u : 0x0Fu;
        break;
    }
    case PSMT8H: a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63], bits = 0xFF000000u; break;
    case PSMT4HL: a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63], bits = 0x0F000000u; break;
    case PSMT4HH: a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63], bits = 0xF0000000u; break;
    default: a = page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]; break;  // CT32 and the rest, as write_pixel
    }
}

[[gnu::noinline]] void mask_px(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    std::uint32_t a, bytes, bits;
    px_bits(psm, bp, bw, x, y, a, bytes, bits);
    mark_bits(a, bytes, bits);
}

void transfer_pixel(std::uint32_t value) {
    const std::uint64_t buf = g_state.bitbltbuf, pos = g_state.trxpos, reg = g_state.trxreg;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu;
    const std::uint32_t dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu;
    const std::uint32_t dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
    const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu;
    const std::uint32_t dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
    const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu;
    const std::uint32_t rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
    if (!g_transfer.active || !rrw) return;
    write_pixel(dpsm, dbp, dbw, (dsax + g_transfer.x) & 0x7FFu, (dsay + g_transfer.y) & 0x7FFu, value);
    if (g_wmask) [[unlikely]] mask_px(dpsm, dbp, dbw, (dsax + g_transfer.x) & 0x7FFu, (dsay + g_transfer.y) & 0x7FFu);
    if (++g_transfer.x >= rrw) {
        g_transfer.x = 0;
        if (++g_transfer.y >= rrh) g_transfer.active = false;
    }
}

// Host-to-local pixels of 4, 8, 16 or 32 bits (#104): the same writes in the same order as transfer_pixel makes one by one, with the transfer registers decoded once per
// call, each value read at its fixed width (a memcpy of a variable size was a call to memmove per pixel) and the write inlined for the format.
template <std::uint32_t Psm, std::uint32_t Bits>
void feed_run(const std::uint8_t *data, std::size_t bytes) {
    const std::uint64_t buf = g_state.bitbltbuf, pos = g_state.trxpos, reg = g_state.trxreg;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu;
    const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu, dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
    const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
    if (!rrw) return;  // (transfer_pixel writes nothing then)
    std::uint32_t x = g_transfer.x, y = g_transfer.y;
    bool active = true;
    const std::size_t count = bytes * 8 / Bits;
    for (std::size_t i = 0; i < count && active; ++i) {
        std::uint32_t v;
        if constexpr (Bits == 32) std::memcpy(&v, data + i * 4, 4);
        else if constexpr (Bits == 16) {
            std::uint16_t h;
            std::memcpy(&h, data + i * 2, 2);
            v = h;
        } else if constexpr (Bits == 8) v = data[i];
        else v = (data[i / 2] >> ((i & 1u) * 4)) & 15u;
        write_px(Psm, dbp, dbw, (dsax + x) & 0x7FFu, (dsay + y) & 0x7FFu, v);
        if (g_wmask) [[unlikely]] mask_px(Psm, dbp, dbw, (dsax + x) & 0x7FFu, (dsay + y) & 0x7FFu);
        if (++x >= rrw) {
            x = 0;
            if (++y >= rrh) active = false;
        }
    }
    g_transfer.x = x, g_transfer.y = y, g_transfer.active = active;
}

void feed_pixels(const std::uint8_t *data, std::size_t bytes, std::uint32_t psm) {
    switch (psm) {
    case PSMCT32: return feed_run<PSMCT32, 32>(data, bytes);
    case PSMZ32: return feed_run<PSMZ32, 32>(data, bytes);
    case PSMCT16: return feed_run<PSMCT16, 16>(data, bytes);
    case PSMCT16S: return feed_run<PSMCT16S, 16>(data, bytes);
    case PSMZ16: return feed_run<PSMZ16, 16>(data, bytes);
    case PSMZ16S: return feed_run<PSMZ16S, 16>(data, bytes);
    case PSMT8: return feed_run<PSMT8, 8>(data, bytes);
    case PSMT8H: return feed_run<PSMT8H, 8>(data, bytes);
    case PSMT4: return feed_run<PSMT4, 4>(data, bytes);
    case PSMT4HL: return feed_run<PSMT4HL, 4>(data, bytes);
    case PSMT4HH: return feed_run<PSMT4HH, 4>(data, bytes);
    default: {
        // Formats write_pixel stores as 32 bits (bits_per_pixel says 32): the general write, as before.
        const std::uint64_t buf = g_state.bitbltbuf, pos = g_state.trxpos, reg = g_state.trxreg;
        const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu, dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
        const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu, dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
        const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
        if (!rrw) return;
        for (std::size_t i = 0; i < bytes / 4 && g_transfer.active; ++i) {
            std::uint32_t v;
            std::memcpy(&v, data + i * 4, 4);
            write_px(dpsm, dbp, dbw, (dsax + g_transfer.x) & 0x7FFu, (dsay + g_transfer.y) & 0x7FFu, v);
            if (g_wmask) [[unlikely]] mask_px(dpsm, dbp, dbw, (dsax + g_transfer.x) & 0x7FFu, (dsay + g_transfer.y) & 0x7FFu);
            if (++g_transfer.x >= rrw) {
                g_transfer.x = 0;
                if (++g_transfer.y >= rrh) g_transfer.active = false;
            }
        }
    }
    }
}

std::uint8_t g_carry[4];
std::size_t g_carried = 0;

void feed_image_now(const std::uint8_t *data, std::size_t bytes) {
    if (gpu_on() && (g_state.trxdir & 3u) == 0) gpu::image_data(data, bytes);
    if (!cpu_raster()) return;
    if (!g_transfer.active || (g_state.trxdir & 3u) != 0) return;
    const std::uint32_t psm = static_cast<std::uint32_t>(g_state.bitbltbuf >> 56) & 0x3Fu;
    const std::uint32_t bits = bits_per_pixel(psm);
    if (bits == 24) {
        for (std::size_t i = 0; i < bytes && g_transfer.active; ++i) {
            g_carry[g_carried++] = data[i];
            if (g_carried == 3) {
                transfer_pixel(g_carry[0] | (g_carry[1] << 8) | (g_carry[2] << 16));
                g_carried = 0;
            }
        }
        return;
    }
    feed_pixels(data, bytes, psm);
}

void feed_image(const std::uint8_t *data, std::size_t bytes) {
    feed_image_now(data, bytes);
    if ((g_state.trxdir & 3u) == 0) record::step(record::Step::image);
}

void local_copy() {
    const std::uint64_t buf = g_state.bitbltbuf, pos = g_state.trxpos, reg = g_state.trxreg;
    const std::uint32_t sbp = static_cast<std::uint32_t>(buf) & 0x3FFFu, sbw = static_cast<std::uint32_t>(buf >> 16) & 0x3Fu, spsm = static_cast<std::uint32_t>(buf >> 24) & 0x3Fu;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu, dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
    const std::uint32_t ssax = static_cast<std::uint32_t>(pos) & 0x7FFu, ssay = static_cast<std::uint32_t>(pos >> 16) & 0x7FFu;
    const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu, dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
    const std::uint32_t dir = static_cast<std::uint32_t>(pos >> 59) & 3u;
    const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
    std::vector<std::uint32_t> pixels(static_cast<std::size_t>(rrw) * rrh);
    for (std::uint32_t y = 0; y < rrh; ++y)
        for (std::uint32_t x = 0; x < rrw; ++x)
            pixels[y * rrw + x] = read_pixel(spsm, sbp, sbw, (ssax + x) & 0x7FFu, (ssay + y) & 0x7FFu);
    for (std::uint32_t y = 0; y < rrh; ++y) {
        const std::uint32_t sy = (dir & 2u) ? rrh - 1 - y : y;
        for (std::uint32_t x = 0; x < rrw; ++x) {
            const std::uint32_t sx = (dir & 1u) ? rrw - 1 - x : x;
            write_pixel(dpsm, dbp, dbw, (dsax + x) & 0x7FFu, (dsay + y) & 0x7FFu, pixels[sy * rrw + sx]);
        }
    }
}

// PS2_HW_WAITS=1: where the render thread's time goes by message type (#99).
struct MsgTime {
    std::atomic<std::uint64_t> n{0}, ns{0};  // atomic: the speed line reads them from another thread (render_profile)
};
MsgTime g_msg_time[32];
const bool g_trace_msgs = std::getenv("PS2_HW_WAITS") != nullptr;

void print_msg_times() {
    if (!g_trace_msgs) return;
    static const char *names[32] = {"wrap", "gif", "gifReset", "reset", "softReset", "vblank", "present", "download", "vif1", "vif1Write", "vuReset", "state", "vuFence", "downloadAsync", "path3Idle", "",
                                    "hw before", "raster", "hw after", "hw transfer", "hw clut", "hw vblank", "", "", "", "", "", "", "", "", "", ""};
    std::fprintf(stderr, "[waits] time in the draw path and message handlers (nested calls counted in both), over the frames since the start:");
    const double frames = std::max<double>(1.0, static_cast<double>(g_msg_time[21].n.load()));
    for (int i = 0; i < 32; ++i)
        if (g_msg_time[i].n) std::fprintf(stderr, "\n[waits]   %-14s %10llu calls  %8.0f ms  = %6.2f ms/frame (incl. waits)", names[i], static_cast<unsigned long long>(g_msg_time[i].n.load()), g_msg_time[i].ns.load() / 1e6, g_msg_time[i].ns.load() / 1e6 / frames);
    std::fprintf(stderr, "\n[waits] render thread idle %.0f ms\n", queue::waited_ms(queue::Role::Render));
}

struct MsgScope {
    int slot;
    std::chrono::steady_clock::time_point t0;
    explicit MsgScope(int s) : slot(s), t0(g_trace_msgs ? std::chrono::steady_clock::now() : std::chrono::steady_clock::time_point{}) {}
    ~MsgScope() {
        if (!g_trace_msgs) return;
        MsgTime &m = g_msg_time[slot];
        ++m.n;
        m.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - t0).count();
    }
};

// CBP0 and CBP1: the CLUT base pointers CLD 2 and 3 store, which CLD 4 and 5 compare with.
std::uint32_t cbp0 = ~0u, cbp1 = ~0u;

void load_clut(std::uint64_t tex0) {
    const std::uint32_t cld = static_cast<std::uint32_t>(tex0 >> 61) & 7u;
    const std::uint32_t cbp = static_cast<std::uint32_t>(tex0 >> 37) & 0x3FFFu;
    switch (cld) {
    case 0: return;
    case 1: break;
    case 2: cbp0 = cbp; break;
    case 3: cbp1 = cbp; break;
    case 4: if (cbp0 == cbp) return; cbp0 = cbp; break;
    case 5: if (cbp1 == cbp) return; cbp1 = cbp; break;
    default: return;
    }
    if (census::g_on) census::clut_load(tex0, g_state.texclut);
    if (hwproto::g_on) hwproto::clut_load(tex0, g_state.texclut);
    if (hwdraw::g_on) { MsgScope m(20); hwdraw::clut_load(tex0, g_state.texclut); }
    const std::uint32_t psm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu;
    const std::uint32_t csm = static_cast<std::uint32_t>(tex0 >> 55) & 1u;
    const std::uint32_t csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
    if (gpu_on()) gpu::load_clut(tex0, g_state.texclut);
    if (!cpu_raster()) return;
    const bool eight = psm == PSMT8 || psm == PSMT8H;
    const std::uint32_t entries = eight ? 256u : 16u;
    const std::uint32_t texclut = static_cast<std::uint32_t>(g_state.texclut);
    for (std::uint32_t i = 0; i < entries; ++i) {
        std::uint32_t x, y;
        if (csm) {
            const std::uint32_t cbw = texclut & 0x3Fu, cou = (texclut >> 6) & 0x3Fu, cov = (texclut >> 12) & 0x3FFu;
            x = cou * 16 + i;
            y = cov;
            const std::uint32_t c = read_pixel(cpsm == 0 ? PSMCT32 : cpsm, cbp, cbw, x, y);
            const std::uint32_t slot = (csa * 16 + i) & 511u;
            g_state.clut[slot] = c;
            continue;
        }
        if (eight) {
            const std::uint32_t j = (i & ~0x18u) | ((i & 0x08u) << 1) | ((i & 0x10u) >> 1);
            x = j & 15u;
            y = j >> 4;
        } else {
            x = i & 7u;
            y = i >> 3;
        }
        const std::uint32_t c = read_pixel(cpsm == 0 ? PSMCT32 : cpsm, cbp, 1, x, y);
        const std::uint32_t slot = eight ? i : ((csa & 15u) * 16u + i) & 255u;
        g_state.clut[slot] = c;
    }
}

}

std::uint8_t *memory() { return g_memory; }

void swizzle_tables(std::vector<std::uint32_t> &out) {
    out.clear();
    for (auto &row : g_off32) out.insert(out.end(), std::begin(row), std::end(row));
    for (auto &row : g_offz32) out.insert(out.end(), std::begin(row), std::end(row));
    for (auto &row : g_off16) out.insert(out.end(), std::begin(row), std::end(row));
    for (auto &row : g_off16s) out.insert(out.end(), std::begin(row), std::end(row));
    for (auto &row : g_offz16) out.insert(out.end(), std::begin(row), std::end(row));
    for (auto &row : g_offz16s) out.insert(out.end(), std::begin(row), std::end(row));
    for (auto &row : g_off8) out.insert(out.end(), std::begin(row), std::end(row));
    for (auto &row : g_off4) out.insert(out.end(), std::begin(row), std::end(row));
}

std::uint32_t address32(std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    return wrap(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]);
}

void set_write_mask(std::uint8_t *mask) {
    g_wmask = mask;
    if (mask) g_wmask_lo = ~0u, g_wmask_hi = 0;  // the range stays readable after the mask is taken away
}

void write_mask_range(std::uint32_t &lo, std::uint32_t &hi) { lo = g_wmask_lo, hi = g_wmask_hi; }

void pixel_bits(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t &a, std::uint32_t &bytes, std::uint32_t &bits) { px_bits(psm, bp, bw, x, y, a, bytes, bits); }

bool upload_active() { return g_transfer.active && (g_state.trxdir & 3u) == 0; }

std::uint32_t read_pixel(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    switch (psm) {
    case PSMCT32: return get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]);
    case PSMCT24: return get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]) & 0xFFFFFFu;
    case PSMZ32: return get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_offz32[y & 31][x & 63]);
    case PSMZ24: return get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_offz32[y & 31][x & 63]) & 0xFFFFFFu;
    case PSMCT16: return get<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_off16[y & 63][x & 63]);
    case PSMCT16S: return get<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_off16s[y & 63][x & 63]);
    case PSMZ16: return get<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_offz16[y & 63][x & 63]);
    case PSMZ16S: return get<std::uint16_t>(page_address(bp, bw, x, y, 64, 64) + g_offz16s[y & 63][x & 63]);
    case PSMT8: return get<std::uint8_t>(page_address(bp, bw, x, y, 128, 64) + g_off8[y & 63][x & 127]);
    case PSMT4: {
        const std::uint32_t n = g_off4[y & 127][x & 127];
        const std::uint8_t b = get<std::uint8_t>(page_address(bp, bw, x, y, 128, 128) + n / 2);
        return (n & 1u) ? b >> 4 : b & 15u;
    }
    case PSMT8H: return get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]) >> 24;
    case PSMT4HL: return (get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]) >> 24) & 15u;
    case PSMT4HH: return get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]) >> 28;
    default: return get<std::uint32_t>(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]);
    }
}

void write_pixel(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t value) { write_px(psm, bp, bw, x, y, value); }

void init() {
    static bool built = false;
    if (built) return;
    build_tables();
    built = true;
    // PS2_GS_RENDERER=hw: the Metal backend (#57) owns the window and presents from the hardware renderer's targets (#87). The draw path starts with
    // the first primitive (start_hw_draws); the CPU rasteriser still draws every primitive too, so GS memory stays current for what reads it (#59).
    if (hwmetal::init()) {
        std::fprintf(stderr, "[gs] hardware renderer: Metal draws and presents, the CPU rasteriser keeps GS memory current\n");
        return;
    }
    const char *backend = std::getenv("PS2_GS");
    const gpu::Mode wanted = !backend || std::strcmp(backend, "gpu") == 0 ? gpu::Mode::primary : std::strcmp(backend, "both") == 0 ? gpu::Mode::mirror : gpu::Mode::off;
    if (wanted != gpu::Mode::off && !gpu::init(wanted)) std::fprintf(stderr, "[gs] WebGPU unavailable, using the software renderer\n");
}

void render_reset() {
    record::message(record::kReset, 0);
    g_seen_ranges.clear();
    g_transfer_stale = false;
    init();
    std::memset(&g_state, 0, sizeof g_state);
    std::memset(g_memory, 0, sizeof g_memory);
    ++g_setup_generation;
    g_transfer = Transfer{};
    g_primitives = 0;
    raster::reset();
    if (census::g_on) census::reset();
    if (hwdraw::g_on) hwdraw::memory_loaded();
}

// A reset through CSR clears the drawing environment, not just the vertex queue,
// as PCSX2 does: Downhill Domination's movie player leaves SCANMSK set for it.
void soft_reset() {
    record::message(record::kSoftReset, 0);
    std::uint32_t clut[512];
    std::memcpy(clut, g_state.clut, sizeof clut);
    std::memset(&g_state, 0, sizeof g_state);
    std::memcpy(g_state.clut, clut, sizeof clut);
    ++g_setup_generation;
}

void reset() {
    g_shadow = DownloadKey{};
    {
        std::lock_guard lock(g_cache_mutex);
        g_download_cache.clear();
    }
    g_csr = 0x551B4000ull;
    g_imr = 0x7F00ull;
    g_finish_pending = 0;
    if (queue::active()) queue::post(queue::kReset, 0, 0, nullptr, 0);
    else render_reset();
}

namespace capture {

struct Batch {
    bool open = false;
    std::uint64_t prim = 0, frame = 0, zbuf = 0, tex0 = 0, tex1 = 0, clamp = 0, alpha = 0, test = 0;
    int ctx = 0;
    std::uint64_t first = 0, count = 0;
    float x0 = 0, y0 = 0, x1 = 0, y1 = 0, u0 = 0, v0 = 0, u1 = 0, v1 = 0;
};

std::FILE *g_log = nullptr;
std::string g_dir;
std::uint64_t g_from = 0, g_frames = 1, g_draws = 0, g_images = 0;
bool g_every = false, g_done = false;
Batch g_batch;
std::uint64_t g_target = ~0ull;
int g_target_rows = 0;

bool active() {
    static bool parsed = false;
    if (!parsed) {
        parsed = true;
        const char *spec = std::getenv("PS2_CAPTURE");
        if (!spec) {
            g_done = true;
            return false;
        }
        const std::string text = spec;
        const auto first = text.find(','), second = text.find(',', first + 1);
        if (first == std::string::npos) {
            g_done = true;
            return false;
        }
        g_from = std::strtoull(text.c_str(), nullptr, 10);
        g_dir = text.substr(first + 1, second == std::string::npos ? std::string::npos : second - first - 1);
        if (second != std::string::npos) g_frames = std::max<std::uint64_t>(1, std::strtoull(text.c_str() + second + 1, nullptr, 10));
        g_every = std::getenv("PS2_CAPTURE_EVERY") != nullptr;
    }
    if (g_done) return false;
    const std::uint64_t frame = frame_count();
    if (frame < g_from || frame >= g_from + g_frames) return false;
    if (!g_log) {
        g_log = std::fopen((g_dir + "/draws.tsv").c_str(), "w");
        if (!g_log) {
            g_done = true;
            return false;
        }
        std::fprintf(g_log, "draw\tprims\tfirst\tctx\tprim\tframe\tzbuf\ttex0\ttex1\tclamp\talpha\ttest\tbox\ttexels\n");
    }
    return true;
}

void dump_target(std::uint64_t frame, int rows, const char *why) {
    const std::uint32_t fbp = static_cast<std::uint32_t>(frame) & 0x1FFu, fbw = static_cast<std::uint32_t>(frame >> 16) & 0x3Fu, psm = static_cast<std::uint32_t>(frame >> 24) & 0x3Fu;
    if (!fbw || rows <= 0) return;
    if (gpu_on() && !cpu_raster()) gpu::download(g_memory);
    const std::uint32_t w = std::min<std::uint32_t>(fbw * 64u, 2048u), h = static_cast<std::uint32_t>(std::min(rows, 2048));
    char name[96];
    std::snprintf(name, sizeof name, "%06llu_fbp%03X_psm%02X.ppm", static_cast<unsigned long long>(g_images++), fbp, psm);
    if (std::FILE *f = std::fopen((g_dir + "/" + name).c_str(), "wb")) {
        std::fprintf(f, "P6\n%u %u\n255\n", w, h);
        std::vector<std::uint8_t> row(w * 3);
        for (std::uint32_t y = 0; y < h; ++y) {
            for (std::uint32_t x = 0; x < w; ++x) {
                const std::uint32_t c = read_pixel(psm, fbp * 32u, fbw, x, y);
                row[x * 3] = static_cast<std::uint8_t>(c);
                row[x * 3 + 1] = static_cast<std::uint8_t>(c >> 8);
                row[x * 3 + 2] = static_cast<std::uint8_t>(c >> 16);
            }
            std::fwrite(row.data(), 1, row.size(), f);
        }
        std::fclose(f);
    }
    std::fprintf(g_log, "image\t%s\t%s\n", name, why);
}

std::uint64_t target_of(std::uint64_t frame) { return frame & 0x3F3F01FFull; }

void flush() {
    Batch &b = g_batch;
    if (!b.open) return;
    b.open = false;
    std::fprintf(g_log, "%llu\t%llu\t%llu\t%d\t%03llX\t%016llX\t%016llX\t%016llX\t%016llX\t%016llX\t%016llX\t%016llX\t%.1f,%.1f-%.1f,%.1f\t%.1f,%.1f-%.1f,%.1f\n",
                 static_cast<unsigned long long>(g_draws++), static_cast<unsigned long long>(b.count), static_cast<unsigned long long>(b.first), b.ctx,
                 static_cast<unsigned long long>(b.prim & 0x7FFu), static_cast<unsigned long long>(b.frame), static_cast<unsigned long long>(b.zbuf),
                 static_cast<unsigned long long>(b.tex0), static_cast<unsigned long long>(b.tex1), static_cast<unsigned long long>(b.clamp),
                 static_cast<unsigned long long>(b.alpha), static_cast<unsigned long long>(b.test), b.x0, b.y0, b.x1, b.y1, b.u0, b.v0, b.u1, b.v1);
    if (g_every) dump_target(b.frame, g_target_rows, "after draw");
}

void switch_target(std::uint64_t frame) {
    if (target_of(frame) == g_target) return;
    flush();
    if (g_target != ~0ull) dump_target(g_target, g_target_rows, "before another target");
    g_target = target_of(frame);
    g_target_rows = 0;
}

void prim(const State &s, int needed) {
    if (!active()) return;
    const std::uint64_t prim = (s.prmodecont & 1u) ? s.prim : ((s.prim & 7u) | (s.prmode & ~7ull));
    const int c = static_cast<int>(prim >> 9) & 1;
    const Context &x = s.ctx[c];
    Batch &b = g_batch;
    switch_target(x.frame);
    if (!b.open || b.prim != (prim & 0x7FFu) || b.ctx != c || b.frame != x.frame || b.zbuf != x.zbuf || b.tex0 != x.tex0 || b.tex1 != x.tex1 ||
        b.clamp != x.clamp || b.alpha != x.alpha || b.test != x.test) {
        flush();
        b = Batch{};
        b.open = true;
        b.prim = prim & 0x7FFu;
        b.ctx = c;
        b.frame = x.frame;
        b.zbuf = x.zbuf;
        b.tex0 = x.tex0;
        b.tex1 = x.tex1;
        b.clamp = x.clamp;
        b.alpha = x.alpha;
        b.test = x.test;
        b.first = g_primitives;
        b.x0 = b.y0 = b.u0 = b.v0 = 1e30f;
        b.x1 = b.y1 = b.u1 = b.v1 = -1e30f;
    }
    ++b.count;
    const float ox = static_cast<float>(x.xyoffset & 0xFFFFu) / 16.0f, oy = static_cast<float>((x.xyoffset >> 32) & 0xFFFFu) / 16.0f;
    const float tw = static_cast<float>(1u << ((x.tex0 >> 26) & 15u)), th = static_cast<float>(1u << ((x.tex0 >> 30) & 15u));
    for (int i = 0; i < needed; ++i) {
        const Vertex &v = s.queue[i];
        const float px = static_cast<float>(v.x) / 16.0f - ox, py = static_cast<float>(v.y) / 16.0f - oy;
        b.x0 = std::min(b.x0, px);
        b.y0 = std::min(b.y0, py);
        b.x1 = std::max(b.x1, px);
        b.y1 = std::max(b.y1, py);
        float u = static_cast<float>(v.u) / 16.0f, w = static_cast<float>(v.v) / 16.0f;
        if (!(prim & 0x100u)) {
            const float q = v.q == 0.0f ? 1.0f : v.q;
            u = v.s / q * tw;
            w = v.t / q * th;
        }
        b.u0 = std::min(b.u0, u);
        b.v0 = std::min(b.v0, w);
        b.u1 = std::max(b.u1, u);
        b.v1 = std::max(b.v1, w);
        g_target_rows = std::max(g_target_rows, static_cast<int>(py) + 1);
    }
}

void transfer(const State &s, std::uint64_t dir) {
    if (!active()) return;
    flush();
    std::fprintf(g_log, "transfer\tdir %llu\tbitbltbuf %016llX\ttrxpos %016llX\ttrxreg %016llX\n", static_cast<unsigned long long>(dir & 3u),
                 static_cast<unsigned long long>(s.bitbltbuf), static_cast<unsigned long long>(s.trxpos), static_cast<unsigned long long>(s.trxreg));
    if ((dir & 3u) == 2u && g_target != ~0ull) {
        dump_target(g_target, g_target_rows, "before a local copy");
        g_target = ~0ull;
    }
}

void vblank() {
    if (g_done) return;
    const bool was = g_log != nullptr;
    if (active()) {
        flush();
        std::fprintf(g_log, "vblank\t%llu\n", static_cast<unsigned long long>(frame_count()));
    } else if (was) {
        flush();
        if (g_target != ~0ull) dump_target(g_target, g_target_rows, "end of capture");
        std::fclose(g_log);
        g_log = nullptr;
        g_done = true;
        std::fprintf(stderr, "[gs] captured %llu draws and %llu images in %s\n", static_cast<unsigned long long>(g_draws), static_cast<unsigned long long>(g_images), g_dir.c_str());
    }
}

}

// A game run with PS2_GS_RENDERER=hw (#87): the Metal draw path at the internal scale (PS2_SCALE, "2.5" or "6x5", 1 to 6 per axis), without the
// per-draw check gs-replay does. gs-replay starts its own before the first primitive, so this one is only the game's.
void start_hw_draws() {
    static bool tried = false;
    if (tried) return;
    tried = true;
    hwdraw::Options o;
    o.check = false;
    // PS2_HW_CPU=1 keeps the CPU rasteriser drawing every primitive too (GS memory then stays current, as in a replay): the reference for comparisons.
    o.cpu_off = std::getenv("PS2_HW_CPU") == nullptr;
    if (const char *scale = std::getenv("PS2_SCALE")) {
        char *end = nullptr;
        o.scale_x = o.scale_y = std::strtod(scale, &end);
        if (end && *end == 'x') o.scale_y = std::strtod(end + 1, nullptr);
        o.scale_x = std::clamp(o.scale_x, 1.0, 6.0), o.scale_y = std::clamp(o.scale_y, 1.0, 6.0);
    }
    if (!hwdraw::start(o)) std::fprintf(stderr, "[gs] the Metal draw path did not start: the window shows GS memory\n");
}

void kick(bool draw) {
    State &s = g_state;
    const std::uint32_t prim = static_cast<std::uint32_t>(s.prim) & 7u;
    const int needed = prim == 0 ? 1 : (prim == 1 || prim == 2 || prim == 6) ? 2 : prim == 7 ? 1 : 3;
    if (s.count < needed) return;
    if (draw) {
        if (hwproto::g_on) hwproto::draw(s, s.queue, needed);
        if (!hwdraw::g_on && hwmetal::active()) start_hw_draws();
        // gs-replay --renderer hw (#69): Metal draws the untextured primitive from the memory the CPU renderer is about to change.
        const bool hw_drawn = hwdraw::g_on && [&] { MsgScope m(16); return hwdraw::before(s, s.queue, needed); }();
        // A game run (#97): a primitive the Metal path drew is not drawn again by the CPU rasteriser (draws the Metal path declines still are).
        if (cpu_raster() && !(hw_drawn && hwdraw::cpu_left_out())) { MsgScope m(17); raster::draw(s, s.queue, needed); }
        if (hw_drawn) { MsgScope m(18); hwdraw::after(); }
        if (gpu_on()) gpu::draw(s, s.queue, needed);
        capture::prim(s, needed);
        if (census::g_on) census::draw(s, s.queue, needed);
        ++g_primitives;
        record::step(record::Step::primitive);
    }
    switch (prim) {
    case 2:
        s.queue[0] = s.queue[1];
        s.count = 1;
        break;
    case 4:
        s.queue[0] = s.queue[1];
        s.queue[1] = s.queue[2];
        s.count = 2;
        break;
    case 5:
        s.queue[1] = s.queue[2];
        s.count = 2;
        break;
    default:
        s.count = 0;
        break;
    }
}

void vertex(std::uint32_t x, std::uint32_t y, std::uint32_t z, std::uint8_t f, bool draw) {
    State &s = g_state;
    if (s.count >= 3) s.count = 2;
    Vertex &v = s.queue[s.count++];
    v.x = x;
    v.y = y;
    v.z = z;
    v.f = f;
    v.r = static_cast<std::uint8_t>(s.rgbaq);
    v.g = static_cast<std::uint8_t>(s.rgbaq >> 8);
    v.b = static_cast<std::uint8_t>(s.rgbaq >> 16);
    v.a = static_cast<std::uint8_t>(s.rgbaq >> 24);
    std::uint32_t qbits = static_cast<std::uint32_t>(s.rgbaq >> 32), sbits = static_cast<std::uint32_t>(s.st), tbits = static_cast<std::uint32_t>(s.st >> 32);
    std::memcpy(&v.q, &qbits, 4);
    std::memcpy(&v.s, &sbits, 4);
    std::memcpy(&v.t, &tbits, 4);
    v.u = static_cast<std::uint32_t>(s.uv) & 0x3FFFu;
    v.v = static_cast<std::uint32_t>(s.uv >> 16) & 0x3FFFu;
    kick(draw);
}

namespace {

// The state register that `reg` assigns, or null for a vertex register, an event (TRXDIR, HWREG, TEXFLUSH, the signals) or one with no state.
std::uint64_t *setup_reg(State &s, std::uint32_t reg) {
    switch (reg) {
    case 0x00: return &s.prim;
    case 0x06: case 0x07: return &s.ctx[reg - 6].tex0;
    case 0x08: case 0x09: return &s.ctx[reg - 8].clamp;
    case 0x14: case 0x15: return &s.ctx[reg - 0x14].tex1;
    case 0x18: case 0x19: return &s.ctx[reg - 0x18].xyoffset;
    case 0x1A: return &s.prmodecont;
    case 0x1B: return &s.prmode;
    case 0x1C: return &s.texclut;
    case 0x22: return &s.scanmsk;
    case 0x34: case 0x35: return &s.ctx[reg - 0x34].miptbp1;
    case 0x36: case 0x37: return &s.ctx[reg - 0x36].miptbp2;
    case 0x3B: return &s.texa;
    case 0x3D: return &s.fogcol;
    case 0x40: case 0x41: return &s.ctx[reg - 0x40].scissor;
    case 0x42: case 0x43: return &s.ctx[reg - 0x42].alpha;
    case 0x44: return &s.dimx;
    case 0x45: return &s.dthe;
    case 0x46: return &s.colclamp;
    case 0x47: case 0x48: return &s.ctx[reg - 0x47].test;
    case 0x49: return &s.pabe;
    case 0x4A: case 0x4B: return &s.ctx[reg - 0x4A].fba;
    case 0x4C: case 0x4D: return &s.ctx[reg - 0x4C].frame;
    case 0x4E: case 0x4F: return &s.ctx[reg - 0x4E].zbuf;
    case 0x50: return &s.bitbltbuf;
    case 0x51: return &s.trxpos;
    case 0x52: return &s.trxreg;
    default: return nullptr;
    }
}

}

void write(std::uint32_t reg, std::uint64_t value) {
    State &s = g_state;
    ++g_writes[reg & 127u];
    constexpr std::uint64_t kVertexRegs = (1ull << 0x01) | (1ull << 0x02) | (1ull << 0x03) | (1ull << 0x04) | (1ull << 0x05) | (1ull << 0x0A) | (1ull << 0x0C) | (1ull << 0x0D);
    if (reg >= 64 || !((kVertexRegs >> reg) & 1u)) {
        // A state register written with the value it holds leaves the setup as it was (#124): GT4 writes PRIM again, unchanged, at the start of most strips (~920 per frame in
        // Tsukuba's rolling start), and each one ended a run of the hardware path (#103). TEX2 changes part of TEX0, so it is compared on the TEX0 it makes. A CLUT load that a
        // TEX0 / TEX2 write starts is an event of its own (hwdraw::clut_load).
        const std::uint64_t *at = reg == 0x16 || reg == 0x17 ? &s.ctx[reg - 0x16].tex0 : setup_reg(s, reg);
        const std::uint64_t mask = 0xFFFFFFE0'03F00000ull;
        const std::uint64_t now = reg == 0x16 || reg == 0x17 ? (*at & ~mask) | (value & mask) : value;
        if (!at || *at != now) ++g_setup_generation;
    }
    static const char *seq = std::getenv("PS2_TRACE_GSSEQ");
    if (seq) {
        static std::uint64_t n = 0, start = std::strtoull(seq, nullptr, 10);
        if (++n >= start && n < start + 100000) std::fprintf(stderr, "[gs] w %02X %016llX\n", reg, static_cast<unsigned long long>(value));
    }
    switch (reg) {
    case 0x00:
        s.prim = value;
        s.count = 0;
        break;
    case 0x01: s.rgbaq = value; break;
    case 0x02: s.st = value; break;
    case 0x03: s.uv = value; break;
    case 0x04: vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu,
                      static_cast<std::uint32_t>(value >> 32) & 0xFFFFFFu, static_cast<std::uint8_t>(value >> 56), true); break;
    case 0x05: vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu,
                      static_cast<std::uint32_t>(value >> 32), static_cast<std::uint8_t>(s.fog >> 56), true); break;
    case 0x06: case 0x07:
        s.ctx[reg - 6].tex0 = value;
        load_clut(value);
        break;
    case 0x08: case 0x09: s.ctx[reg - 8].clamp = value; break;
    case 0x0A: s.fog = value; break;
    case 0x0C: vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu,
                      static_cast<std::uint32_t>(value >> 32) & 0xFFFFFFu, static_cast<std::uint8_t>(value >> 56), false); break;
    case 0x0D: vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu,
                      static_cast<std::uint32_t>(value >> 32), static_cast<std::uint8_t>(s.fog >> 56), false); break;
    case 0x14: case 0x15: s.ctx[reg - 0x14].tex1 = value; break;
    case 0x16: case 0x17: {
        Context &c = s.ctx[reg - 0x16];
        const std::uint64_t mask = 0xFFFFFFE0'03F00000ull;
        c.tex0 = (c.tex0 & ~mask) | (value & mask);
        load_clut(c.tex0);
        break;
    }
    case 0x18: case 0x19: s.ctx[reg - 0x18].xyoffset = value; break;
    case 0x1A: s.prmodecont = value; break;
    case 0x1B: s.prmode = value; break;
    case 0x1C: s.texclut = value; break;
    case 0x22: s.scanmsk = value; break;
    case 0x34: case 0x35: s.ctx[reg - 0x34].miptbp1 = value; break;
    case 0x36: case 0x37: s.ctx[reg - 0x36].miptbp2 = value; break;
    case 0x3B: s.texa = value; break;
    case 0x3D: s.fogcol = value; break;
    case 0x3F:
        if (gpu_on()) gpu::texflush();
        break;
    case 0x40: case 0x41: s.ctx[reg - 0x40].scissor = value; break;
    case 0x42: case 0x43: s.ctx[reg - 0x42].alpha = value; break;
    case 0x44: s.dimx = value; break;
    case 0x45: s.dthe = value; break;
    case 0x46: s.colclamp = value; break;
    case 0x47: case 0x48: s.ctx[reg - 0x47].test = value; break;
    case 0x49: s.pabe = value; break;
    case 0x4A: case 0x4B: s.ctx[reg - 0x4A].fba = value; break;
    case 0x4C: case 0x4D: s.ctx[reg - 0x4C].frame = value; break;
    case 0x4E: case 0x4F: s.ctx[reg - 0x4E].zbuf = value; break;
    case 0x50: s.bitbltbuf = value; break;
    case 0x51: s.trxpos = value; break;
    case 0x52: s.trxreg = value; break;
    case 0x53:
        if (trace_display()) {
            std::fprintf(stderr, "[gs] trx dir %llu buf 0x%016llX pos 0x%016llX reg 0x%016llX\n", static_cast<unsigned long long>(value & 3u),
                         static_cast<unsigned long long>(s.bitbltbuf), static_cast<unsigned long long>(s.trxpos), static_cast<unsigned long long>(s.trxreg));
        }
        capture::transfer(s, value);
        if (census::g_on) census::transfer(s, value);
        if (hwproto::g_on) hwproto::transfer(s, value);
        if (hwdraw::g_on) { MsgScope m(19); hwdraw::transfer(s, value); }
        s.trxdir = value;
        g_transfer = Transfer{};
        g_carried = 0;
        if (gpu_on()) {
            if ((value & 3u) == 0) gpu::image_begin(s);
            else if ((value & 3u) == 2) gpu::local_copy(s);
            else if ((value & 3u) == 1 && !cpu_raster()) download_source(s);
        }
        if ((value & 3u) == 0) g_transfer.active = true;
        else if ((value & 3u) == 2) {
            if (cpu_raster()) local_copy();
            record::step(record::Step::copy);
        } else if ((value & 3u) == 1) g_transfer.active = true;
        break;
    case 0x54:
        feed_image(reinterpret_cast<const std::uint8_t *>(&value), 8);
        break;
    case 0x60: case 0x61: case 0x62:
        if (!queue::active()) signal(reg, value);
        break;
    default:
        break;
    }
}

void signal(std::uint32_t reg, std::uint64_t value) {
    const std::uint32_t mask = static_cast<std::uint32_t>(value >> 32), id = static_cast<std::uint32_t>(value);
    switch (reg) {
    case 0x60:
        g_siglblid = (g_siglblid & ~static_cast<std::uint64_t>(mask)) | (id & mask);
        raise(1);
        break;
    case 0x61:
        // The GS here finishes a whole chain at once, where the real one
        // spaces its FINISH events out over the drawing. A game that counts
        // them would lose those landing before its handler cleared the last,
        // so they wait and are raised one by one as CSR.FINISH is cleared.
        if (g_csr & 2u) ++g_finish_pending;
        else raise(2);
        break;
    case 0x62: {
        const std::uint64_t label = (g_siglblid >> 32 & ~static_cast<std::uint64_t>(mask)) | (id & mask);
        g_siglblid = (g_siglblid & 0xFFFFFFFFull) | (label << 32);
        break;
    }
    default: break;
    }
}

void write_packed(std::uint32_t reg, const Reg128 &q) {
    State &s = g_state;
    static const char *const seq = std::getenv("PS2_TRACE_GSSEQ");
    if (seq) [[unlikely]] {
        static std::uint64_t n = 0, start = std::strtoull(seq, nullptr, 10);
        if (++n >= start && n < start + 100000) std::fprintf(stderr, "[gs] w %02X %016llX\n", reg, static_cast<unsigned long long>(q.d[0]));
    }
    switch (reg) {
    case 0x0: write(0x00, q.d[0] & 0x7FFu); break;
    case 0x1: {
        std::uint32_t qbits;
        std::memcpy(&qbits, &s.q, 4);
        s.rgbaq = (q.w[0] & 0xFFu) | ((q.w[1] & 0xFFu) << 8) | ((q.w[2] & 0xFFu) << 16) | ((q.w[3] & 0xFFu) << 24) |
                  (static_cast<std::uint64_t>(qbits) << 32);
        break;
    }
    case 0x2:
        s.st = q.d[0];
        std::memcpy(&s.q, &q.w[2], 4);
        break;
    case 0x3: s.uv = (q.w[0] & 0x3FFFu) | ((q.w[1] & 0x3FFFu) << 16); break;
    case 0x4: {
        const std::uint64_t v = (q.w[0] & 0xFFFFu) | (static_cast<std::uint64_t>(q.w[1] & 0xFFFFu) << 16) |
                                (static_cast<std::uint64_t>((q.w[2] >> 4) & 0xFFFFFFu) << 32) |
                                (static_cast<std::uint64_t>((q.w[3] >> 4) & 0xFFu) << 56);
        write(((q.d[1] >> 47) & 1u) ? 0x0C : 0x04, v);
        break;
    }
    case 0x5: {
        const std::uint64_t v = (q.w[0] & 0xFFFFu) | (static_cast<std::uint64_t>(q.w[1] & 0xFFFFu) << 16) | (static_cast<std::uint64_t>(q.w[2]) << 32);
        write(((q.d[1] >> 47) & 1u) ? 0x0D : 0x05, v);
        break;
    }
    case 0xA: s.fog = static_cast<std::uint64_t>((q.w[3] >> 4) & 0xFFu) << 56; break;
    case 0xC: write(0x0C, (q.w[0] & 0xFFFFu) | (static_cast<std::uint64_t>(q.w[1] & 0xFFFFu) << 16) |
                              (static_cast<std::uint64_t>((q.w[2] >> 4) & 0xFFFFFFu) << 32) |
                              (static_cast<std::uint64_t>((q.w[3] >> 4) & 0xFFu) << 56)); break;
    case 0xD: write(0x0D, (q.w[0] & 0xFFFFu) | (static_cast<std::uint64_t>(q.w[1] & 0xFFFFu) << 16) | (static_cast<std::uint64_t>(q.w[2]) << 32)); break;
    case 0xE: write(static_cast<std::uint32_t>(q.d[1] & 0xFFu), q.d[0]); break;
    case 0xF: break;
    default: write(reg, q.d[0]); break;
    }
}

void write_image(const std::uint8_t *data, std::uint32_t qwords) { feed_image(data, static_cast<std::size_t>(qwords) * 16); }

std::atomic<std::uint32_t> g_downloads{0};
std::atomic<std::uint64_t> g_download_misses{0}, g_download_hits{0};

void download_counts(std::uint64_t &misses, std::uint64_t &hits, std::uint64_t &readbacks) {
    misses = g_download_misses.load(std::memory_order_relaxed);
    hits = g_download_hits.load(std::memory_order_relaxed);
    readbacks = g_gpu_readbacks.load(std::memory_order_relaxed) + hwdraw::readbacks();
}

void read_image(std::uint8_t *data, std::uint32_t qwords) {
    if (!queue::active()) {
        render_read_image(data, qwords);
        return;
    }
    DownloadKey key = g_shadow;
    key.qwords = qwords;
    g_shadow.offset += qwords * 16;
    const std::size_t bytes = static_cast<std::size_t>(qwords) * 16;
    {
        std::lock_guard lock(g_cache_mutex);
        const auto it = std::find_if(g_download_cache.begin(), g_download_cache.end(), [&](const CachedDownload &c) { return c.key == key; });
        if (it != g_download_cache.end() && it->data.size() == bytes) {
            std::memcpy(data, it->data.data(), bytes);
            it->used = ++g_cache_clock;
            g_download_hits.fetch_add(1, std::memory_order_relaxed);
            queue::post(queue::kDownloadAsync, qwords, 0, &key, sizeof key);
            return;
        }
    }
    g_download_misses.fetch_add(1, std::memory_order_relaxed);
    const std::uint32_t seen = g_downloads.load();
    const std::uintptr_t target = reinterpret_cast<std::uintptr_t>(data);
    queue::post(queue::kDownload, qwords, 0, &target, sizeof target);
    while (g_downloads.load() == seen) queue::wait(g_downloads, seen, queue::Why::Download);
    remember(key, data, bytes);
}

void note_transfer(std::uint32_t reg, std::uint64_t value) {
    switch (reg) {
    case 0x50: g_shadow.buf = value; break;
    case 0x51: g_shadow.pos = value; break;
    case 0x52: g_shadow.reg = value; break;
    default: g_shadow.offset = 0; break;
    }
}

void read_from_memory(std::uint8_t *data, std::uint32_t qwords);

void render_read_image(std::uint8_t *data, std::uint32_t qwords) {
    record::message(record::kDownload, qwords);
    if (hwdraw::g_on) hwdraw::download_now();
    read_from_memory(data, qwords);
}

// A download cache refresh put off to the next vblank (#105): the transfer as it stood, read again from GS memory with the GPU's copy of the source pages in it.
struct DeferredDownload {
    bool on = false;
    DownloadKey key{};
    std::uint32_t qwords = 0;
    Transfer transfer{};
    std::uint8_t carry[4] = {};
    std::size_t carried = 0;
    std::uint64_t buf = 0, pos = 0, reg = 0, dir = 0;
} g_deferred;

void finish_deferred_download() {
    if (!g_deferred.on) return;
    DeferredDownload &d = g_deferred;
    d.on = false;
    const Transfer transfer = g_transfer;
    std::uint8_t carry[4];
    std::memcpy(carry, g_carry, sizeof carry);
    const std::size_t carried = g_carried;
    const std::uint64_t buf = g_state.bitbltbuf, pos = g_state.trxpos, reg = g_state.trxreg, dir = g_state.trxdir;
    g_transfer = d.transfer;
    std::memcpy(g_carry, d.carry, sizeof carry);
    g_carried = d.carried;
    g_state.bitbltbuf = d.buf, g_state.trxpos = d.pos, g_state.trxreg = d.reg, g_state.trxdir = d.dir;
    std::vector<std::uint8_t> fresh(static_cast<std::size_t>(d.qwords) * 16);
    hwdraw::download_resolve_begin();
    read_from_memory(fresh.data(), d.qwords);
    hwdraw::download_resolve_end();
    g_transfer = transfer;
    std::memcpy(g_carry, carry, sizeof carry);
    g_carried = carried;
    g_state.bitbltbuf = buf, g_state.trxpos = pos, g_state.trxreg = reg, g_state.trxdir = dir;
    remember(d.key, fresh.data(), fresh.size());
}

void read_from_memory(std::uint8_t *data, std::uint32_t qwords) {
    const std::size_t bytes = static_cast<std::size_t>(qwords) * 16;
    std::memset(data, 0, bytes);
    if (!g_transfer.active || (g_state.trxdir & 3u) != 1) return;
    const std::uint64_t buf = g_state.bitbltbuf, pos = g_state.trxpos, reg = g_state.trxreg;
    const std::uint32_t sbp = static_cast<std::uint32_t>(buf) & 0x3FFFu, sbw = static_cast<std::uint32_t>(buf >> 16) & 0x3Fu;
    const std::uint32_t spsm = static_cast<std::uint32_t>(buf >> 24) & 0x3Fu;
    const std::uint32_t ssax = static_cast<std::uint32_t>(pos) & 0x7FFu, ssay = static_cast<std::uint32_t>(pos >> 16) & 0x7FFu;
    const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
    const std::uint32_t bits = bits_per_pixel(spsm);
    auto next = [&]() {
        const std::uint32_t v = read_pixel(spsm, sbp, sbw, (ssax + g_transfer.x) & 0x7FFu, (ssay + g_transfer.y) & 0x7FFu);
        if (++g_transfer.x >= rrw) {
            g_transfer.x = 0;
            if (++g_transfer.y >= rrh) g_transfer.active = false;
        }
        return v;
    };
    if (bits == 24) {
        for (std::size_t i = 0; i < bytes && (g_transfer.active || g_carried); ++i) {
            if (!g_carried) {
                const std::uint32_t v = next();
                g_carry[0] = static_cast<std::uint8_t>(v);
                g_carry[1] = static_cast<std::uint8_t>(v >> 8);
                g_carry[2] = static_cast<std::uint8_t>(v >> 16);
                g_carried = 3;
            }
            data[i] = g_carry[3 - g_carried--];
        }
        return;
    }
    for (std::size_t bit = 0; bit + bits <= bytes * 8 && g_transfer.active; bit += bits) {
        const std::uint32_t v = next();
        if (bits == 4) data[bit / 8] |= static_cast<std::uint8_t>((v & 15u) << (bit & 4));
        else std::memcpy(data + bit / 8, &v, bits / 8);
    }
}

std::uint64_t read_privileged(std::uint32_t address) {
    switch (address & 0x1FFFu) {
    case 0x1000: return g_csr | (g_odd_field ? 0x2000u : 0u);
    case 0x1010: return g_imr;
    case 0x1040: return g_busdir;
    case 0x1080: return g_siglblid;
    default: return 0;
    }
}

void write_privileged(std::uint32_t address, std::uint64_t value) {
    switch (address & 0x1FF0u) {
    case 0x0000:
        if (trace_display() && value != g_pmode) std::fprintf(stderr, "[gs] pmode 0x%llX\n", static_cast<unsigned long long>(value));
        g_pmode = value;
        break;
    case 0x0010: g_smode1 = value; break;
    case 0x0020:
        if (trace_display() && value != g_smode2) std::fprintf(stderr, "[gs] smode2 0x%llX\n", static_cast<unsigned long long>(value));
        g_smode2 = value;
        break;
    case 0x0030: g_srfsh = value; break;
    case 0x0040: g_synch1 = value; break;
    case 0x0050: g_synch2 = value; break;
    case 0x0060: g_syncv = value; break;
    case 0x0070:
        if (trace_display() && value != g_dispfb[0]) std::fprintf(stderr, "[gs] dispfb1 0x%llX\n", static_cast<unsigned long long>(value));
        g_dispfb[0] = value;
        break;
    case 0x0080:
        if (trace_display() && value != g_display[0]) std::fprintf(stderr, "[gs] display1 0x%llX\n", static_cast<unsigned long long>(value));
        g_display[0] = value;
        break;
    case 0x0090:
        if (trace_display() && value != g_dispfb[1]) std::fprintf(stderr, "[gs] dispfb2 0x%llX\n", static_cast<unsigned long long>(value));
        g_dispfb[1] = value;
        break;
    case 0x00A0:
        if (trace_display() && value != g_display[1]) std::fprintf(stderr, "[gs] display2 0x%llX\n", static_cast<unsigned long long>(value));
        g_display[1] = value;
        break;
    case 0x00B0: g_extbuf = value; break;
    case 0x00C0: g_extdata = value; break;
    case 0x00D0: g_extwrite = value; break;
    case 0x00E0: g_bgcolor = value; break;
    case 0x1000:
        g_csr &= ~(value & 0x1Fu);
        if ((value & 2u) && g_finish_pending) {
            --g_finish_pending;
            raise(2);
        }
        if (value & 0x200u) {
            g_finish_pending = 0;
            g_csr = 0x551B4000ull;
            if (queue::active()) queue::post(queue::kSoftReset, 0, 0, nullptr, 0);
            else soft_reset();
        }
        break;
    case 0x1010:
        g_imr = value;
        if (g_csr & ~(g_imr >> 8) & 0x1Fu) hw::intc_raise(0);
        break;
    case 0x1040: g_busdir = value; break;
    case 0x1080: g_siglblid = value; break;
    default: break;
    }
}

void vblank(bool start) {
    if (start) {
        capture::vblank();
        g_odd_field = !g_odd_field;
        raise(8);
        // arg0: the frame that starts now, for the census on the render thread; the payload:
        // the display registers, for a GS capture.
        const DisplayRegs regs = display_regs();
        if (queue::active()) queue::post(queue::kVblank, static_cast<std::uint32_t>(frame_count()), 0, &regs, sizeof regs);
        else {
            if (census::g_on) census::vblank(frame_count());
            if (hwdraw::g_on) { MsgScope m(21); hwdraw::vblank(frame_count()); }
            if (gpu_on()) gpu::flush();
            record::vblank(frame_count(), regs);
        }
    }
}

bool interlaced_odd_field() { return g_odd_field; }

bool attach_window(void *layer, std::uint32_t width, std::uint32_t height) {
    if (hwmetal::active()) return hwmetal::attach_surface(layer, width, height);
    if (gpu::mode() != gpu::Mode::primary) return false;
    return gpu::attach_surface(gpu::SurfaceTarget{layer, width, height});
}

void resize_window(std::uint32_t width, std::uint32_t height) {
    if (hwmetal::active()) return hwmetal::resize_surface(width, height);
    gpu::resize_surface(width, height);
}

RenderProfile render_profile() {
    RenderProfile p;
    if (!g_trace_msgs) return p;
    const auto ms = [](int slot) { return static_cast<double>(g_msg_time[slot].ns.load(std::memory_order_relaxed)) / 1e6; };
    p.on = true;
    p.gif = ms(1), p.vblank = ms(5), p.present = ms(6), p.download = ms(7) + ms(13);
    p.before = ms(16), p.after = ms(18), p.transfer = ms(19), p.clut = ms(20);
    if (hwdraw::g_on) hwdraw::wait_totals(p.gpu_wait, p.sema_wait);
    return p;
}

double gpu_busy_ms() {
    if (hwmetal::active()) return hwmetal::busy_ms();
    return gpu::busy_ms();
}

PresentPacing present_pacing() { return hwmetal::active() ? hwmetal::present_pacing() : PresentPacing{}; }

DisplayClock display_clock() {
    if (!hwmetal::active()) return {};
    const hwmetal::DisplayClock c = hwmetal::display_clock();
    return {c.ticks, c.hz};
}

bool wait_display_tick(std::uint64_t after, int timeout_ms) { return hwmetal::active() && hwmetal::wait_display_tick(after, timeout_ms); }

std::uint32_t shown_lines(std::uint32_t dh, std::uint32_t dy, std::uint64_t smode2) {
    // Interlaced modes and 480p (SetGsCrt mode 0x50) count lines at twice the
    // rate of a 240-line field, so DY, DH and the visible span double too.
    const bool double_rate = (smode2 & 1u) || hw::gs_crt_mode() == 0x50u;
    const std::uint32_t scale = double_rate ? 2u : 1u;
    const std::uint32_t lines = (ps2::g_options.pal ? 288u : 240u) * scale;
    const std::uint32_t top = (ps2::g_options.pal ? 36u : 25u) * scale, span = (ps2::g_options.pal ? 256u : 224u) * scale;
    const std::uint32_t below = dy > top ? std::min(dy - top, span) : 0u;
    return std::min({dh, lines, below ? span - below : lines});
}

DisplayRegs display_regs() { return DisplayRegs{g_pmode, g_smode2, {g_dispfb[0], g_dispfb[1]}, {g_display[0], g_display[1]}}; }

bool present() { return present(display_regs()); }

bool display_source(const DisplayRegs &r, DisplaySource &out) {
    const int circuit = (r.pmode & 2u) ? 1 : (r.pmode & 1u) ? 0 : -1;
    if (circuit < 0) return false;
    const std::uint64_t fb = r.dispfb[circuit], disp = r.display[circuit];
    const std::uint32_t magh = (static_cast<std::uint32_t>(disp >> 23) & 0xFu) + 1, magv = (static_cast<std::uint32_t>(disp >> 27) & 3u) + 1;
    out.width = ((static_cast<std::uint32_t>(disp >> 32) & 0xFFFu) + 1) / magh;
    out.height = shown_lines((static_cast<std::uint32_t>(disp >> 44) & 0x7FFu) + 1, static_cast<std::uint32_t>(disp >> 12) & 0x7FFu, r.smode2) / magv;
    if (!out.width || !out.height || out.width > 2048 || out.height > 2048) return false;
    out.bp = (static_cast<std::uint32_t>(fb) & 0x1FFu) * 32;
    out.bw = static_cast<std::uint32_t>(fb >> 9) & 0x3Fu;
    out.psm = static_cast<std::uint32_t>(fb >> 15) & 0x1Fu;
    out.dbx = static_cast<std::uint32_t>(fb >> 32) & 0x7FFu;
    out.dby = static_cast<std::uint32_t>(fb >> 43) & 0x7FFu;
    out.halved = (r.smode2 & 3u) == 3u;
    return true;
}

void set_overlay(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height) {
    if (hwmetal::active()) hwmetal::set_overlay(rgba, width, height);
    else gpu::set_overlay(rgba, width, height);
}

bool present(const DisplayRegs &r) {
    if (hwmetal::active()) {
        // From the hardware renderer's targets (#87); the CPU rasteriser's picture is not used.
        if (!hwmetal::has_surface()) return false;
        DisplaySource src;
        if (!display_source(r, src)) return true;
        return hwmetal::present(src, ps2::g_options.widescreen, (ps2::video_options() & ps2::kVideoMetalFx) != 0);
    }
    if (!gpu::has_surface()) return false;
    const int circuit = (r.pmode & 2u) ? 1 : (r.pmode & 1u) ? 0 : -1;
    if (circuit < 0) return true;
    const std::uint64_t fb = r.dispfb[circuit], disp = r.display[circuit];
    const std::uint32_t magh = (static_cast<std::uint32_t>(disp >> 23) & 0xFu) + 1, magv = (static_cast<std::uint32_t>(disp >> 27) & 3u) + 1;
    const std::uint32_t width = ((static_cast<std::uint32_t>(disp >> 32) & 0xFFFu) + 1) / magh, height = shown_lines((static_cast<std::uint32_t>(disp >> 44) & 0x7FFu) + 1, static_cast<std::uint32_t>(disp >> 12) & 0x7FFu, r.smode2) / magv;
    if (!width || !height || width > 2048 || height > 2048) return true;
    const gpu::DisplaySource src{(static_cast<std::uint32_t>(fb) & 0x1FFu) * 32, static_cast<std::uint32_t>(fb >> 9) & 0x3Fu, static_cast<std::uint32_t>(fb >> 15) & 0x1Fu,
                                 static_cast<std::uint32_t>(fb >> 32) & 0x7FFu, static_cast<std::uint32_t>(fb >> 43) & 0x7FFu, width, height, (r.smode2 & 3u) == 3u};
    return gpu::present(src);
}

bool display(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) {
    if (hwmetal::active()) {
        // Dumps show what the window does: the read-out from the targets at the internal scale (#87). With the render thread running the dump is
        // taken on another thread, so it is the picture last presented.
        DisplaySource src;
        return display_source(display_regs(), src) && hwmetal::display(src, rgba, width, height, !queue::active());
    }
    return display(display_regs(), rgba, width, height);
}

bool display(const DisplayRegs &r, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) {
    const int circuit = (r.pmode & 2u) ? 1 : (r.pmode & 1u) ? 0 : -1;
    if (circuit < 0) return false;
    const std::uint64_t fb = r.dispfb[circuit], disp = r.display[circuit];
    const std::uint32_t fbp = static_cast<std::uint32_t>(fb) & 0x1FFu, fbw = static_cast<std::uint32_t>(fb >> 9) & 0x3Fu;
    const std::uint32_t psm = static_cast<std::uint32_t>(fb >> 15) & 0x1Fu;
    const std::uint32_t dbx = static_cast<std::uint32_t>(fb >> 32) & 0x7FFu, dby = static_cast<std::uint32_t>(fb >> 43) & 0x7FFu;
    const std::uint32_t magh = (static_cast<std::uint32_t>(disp >> 23) & 0xFu) + 1, magv = (static_cast<std::uint32_t>(disp >> 27) & 3u) + 1;
    const std::uint32_t dw = (static_cast<std::uint32_t>(disp >> 32) & 0xFFFu) + 1, dh = shown_lines((static_cast<std::uint32_t>(disp >> 44) & 0x7FFu) + 1, static_cast<std::uint32_t>(disp >> 12) & 0x7FFu, r.smode2);
    width = dw / magh;
    height = dh / magv;
    if (!width || !height || width > 2048 || height > 2048) return false;
    const bool halved = (r.smode2 & 3u) == 3u;
    if (gpu_on()) {
        const gpu::DisplaySource src{fbp * 32, fbw, psm, dbx, dby, width, height, halved};
        if (!cpu_raster()) return gpu::display(src, rgba, width, height);
        static const bool compare = std::getenv("PS2_GS_COMPARE") != nullptr;
        std::uint32_t gw = 0, gh = 0;
        if (compare) g_gpu_frame.clear(), gpu::display(src, g_gpu_frame, gw, gh);
    }
    rgba.resize(static_cast<std::size_t>(width) * height);
    for (std::uint32_t y = 0; y < height; ++y)
        for (std::uint32_t x = 0; x < width; ++x) {
            std::uint32_t c = read_pixel(psm, fbp * 32, fbw, dbx + x, dby + (halved ? y / 2 : y));
            if (psm == PSMCT16 || psm == PSMCT16S)
                c = ((c & 0x1Fu) << 3) | ((c & 0x3E0u) << 6) | ((c & 0x7C00u) << 9) | 0xFF000000u;
            rgba[static_cast<std::size_t>(y) * width + x] = c | 0xFF000000u;
        }
    if (!g_gpu_frame.empty() && g_gpu_frame.size() == rgba.size()) {
        std::size_t differ = 0;
        int worst = 0;
        for (std::size_t i = 0; i < rgba.size(); ++i) {
            int delta = 0;
            for (int ch = 0; ch < 24; ch += 8)
                delta = std::max(delta, std::abs(static_cast<int>((rgba[i] >> ch) & 0xFFu) - static_cast<int>((g_gpu_frame[i] >> ch) & 0xFFu)));
            if (delta > 2) ++differ;
            worst = std::max(worst, delta);
        }
        std::fprintf(stderr, "[gs] gpu differs in %zu of %zu pixels (max %d)\n", differ, rgba.size(), worst);
        if (std::strcmp(std::getenv("PS2_GS_COMPARE"), "show") == 0) rgba.swap(g_gpu_frame);
    }
    return true;
}

bool copy_frame(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) { return copy_frame(display_regs(), rgba, width, height); }

bool copy_frame(const DisplayRegs &r, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) {
    static std::vector<std::uint32_t> previous;
    bool got = false;
    if (gpu_on() && !cpu_raster()) {
        const int circuit = (r.pmode & 2u) ? 1 : (r.pmode & 1u) ? 0 : -1;
        if (circuit < 0) return false;
        const std::uint64_t fb = r.dispfb[circuit], disp = r.display[circuit];
        const std::uint32_t magh = (static_cast<std::uint32_t>(disp >> 23) & 0xFu) + 1, magv = (static_cast<std::uint32_t>(disp >> 27) & 3u) + 1;
        const std::uint32_t w = ((static_cast<std::uint32_t>(disp >> 32) & 0xFFFu) + 1) / magh, h = ((static_cast<std::uint32_t>(disp >> 44) & 0x7FFu) + 1) / magv;
        if (!w || !h || w > 2048 || h > 2048) return false;
        const gpu::DisplaySource src{(static_cast<std::uint32_t>(fb) & 0x1FFu) * 32, static_cast<std::uint32_t>(fb >> 9) & 0x3Fu, static_cast<std::uint32_t>(fb >> 15) & 0x1Fu,
                                     static_cast<std::uint32_t>(fb >> 32) & 0x7FFu, static_cast<std::uint32_t>(fb >> 43) & 0x7FFu, w, h, (r.smode2 & 3u) == 3u};
        got = gpu::display_async(src, rgba, width, height);
    } else
        got = display(r, rgba, width, height);
    if (!got) return false;
    if (previous.size() != rgba.size()) {
        previous = rgba;
        return true;
    }
    static const bool weave_off = std::getenv("PS2_NO_DEINTERLACE") != nullptr;
    const bool blend = (r.smode2 & 3u) == 3u && !weave_off;
    for (std::size_t i = 0; i < rgba.size(); ++i) {
        const std::uint32_t c = rgba[i];
        if (blend) rgba[i] = (c & previous[i]) + (((c ^ previous[i]) & 0xFEFEFEFEu) >> 1);
        previous[i] = c;
    }
    return true;
}

std::atomic<std::uint32_t> g_presented{0};
std::uint32_t g_posted_presents = 0;

void flush_and_wait() {
    if (gpu_on()) gpu::wait_idle();
}

void start_thread() { queue::render().start(32u << 20); }

void post_present() {
    const DisplayRegs regs = display_regs();
    queue::post(queue::kPresent, 0, 0, &regs, sizeof regs);
    ++g_posted_presents;
    for (std::uint32_t done = g_presented.load(); g_posted_presents - done > 2; done = g_presented.load()) queue::wait(g_presented, done, queue::Why::Present);
}

Rendered render_pending(const std::function<void(const DisplayRegs &)> &on_present, double budget_ms) {
    queue::role() = queue::Role::Render;
    queue::Header h;
    const std::uint8_t *payload = nullptr;
    const auto start = std::chrono::steady_clock::now();
    for (std::uint32_t n = 1; queue::render().peek(h, payload); ++n) {
        if (!(n & 7u) && std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count() > budget_ms) return Rendered::busy;
        bool presented = false;
        const auto msg_t0 = g_trace_msgs ? std::chrono::steady_clock::now() : std::chrono::steady_clock::time_point{};
        const std::uint32_t msg_type = h.type;
        switch (h.type) {
        case queue::kGif: gif::render(static_cast<int>(h.arg0), payload, h.arg1); break;
        case queue::kGifReset: gif::render_reset(); break;
        case queue::kReset: render_reset(); break;
        case queue::kSoftReset: soft_reset(); break;
        case queue::kVblank: {
            finish_deferred_download();
            if (census::g_on) census::vblank(h.arg0);
            if (hwdraw::g_on) hwdraw::vblank(h.arg0);
            if (gpu_on()) gpu::flush();
            DisplayRegs regs;
            std::memcpy(&regs, payload, sizeof regs);
            record::vblank(h.arg0, regs);
            break;
        }
        case queue::kPresent: {
            DisplayRegs regs;
            std::memcpy(&regs, payload, sizeof regs);
            on_present(regs);
            presented = true;
            break;
        }
        case queue::kState: serve_state(payload); break;
        case queue::kDownload: {
            std::uintptr_t target;
            std::memcpy(&target, payload, sizeof target);
            exact_download();
            render_read_image(reinterpret_cast<std::uint8_t *>(target), h.arg0);
            g_downloads.fetch_add(1);
            queue::notify(g_downloads);
            break;
        }
        case queue::kDownloadAsync: {
            DownloadKey key;
            std::memcpy(&key, payload, sizeof key);
            std::vector<std::uint8_t> fresh(static_cast<std::size_t>(h.arg0) * 16);
            const bool keep = key.buf == g_state.bitbltbuf && key.pos == g_state.trxpos && key.reg == g_state.trxreg;
            finish_deferred_download();
            // The EE has its answer from the cache already: the refresh is for its next download, so a game run reads the targets' pages at the next vblank instead of
            // waiting for the GPU here (#105).
            if (keep && hwdraw::g_on && !record::g_out && hwdraw::download_defer()) {
                DeferredDownload &d = g_deferred;
                d.on = true, d.key = key, d.qwords = h.arg0, d.transfer = g_transfer, d.carried = g_carried;
                std::memcpy(d.carry, g_carry, sizeof d.carry);
                d.buf = g_state.bitbltbuf, d.pos = g_state.trxpos, d.reg = g_state.trxreg, d.dir = g_state.trxdir;
                read_from_memory(fresh.data(), h.arg0);  // the transfer moves on as the read would move it
                break;
            }
            render_read_image(fresh.data(), h.arg0);
            if (keep) remember(key, fresh.data(), fresh.size());
            else forget(key);
            break;
        }
        default: break;
        }
        queue::render().pop(h);
        if (g_trace_msgs && msg_type < 32) {
            MsgTime &m = g_msg_time[msg_type];
            ++m.n;
            m.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - msg_t0).count();
        }
        if (presented) {
            g_presented.fetch_add(1);
            queue::notify(g_presented);
            return Rendered::presented;
        }
    }
    return Rendered::idle;
}

std::uint64_t primitives_drawn() { return g_primitives; }

void dump_region(const char *spec) {
    if (gpu_on() && !cpu_raster()) gpu::download(g_memory);
    unsigned bp = 0, bw = 0, psm = 0, w = 0, h = 0;
    char path[256] = {};
    if (std::sscanf(spec, "%x,%u,%u,%u,%u,%255s", &bp, &bw, &psm, &w, &h, path) != 6) return;
    std::FILE *f = std::fopen(path, "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%u %u\n255\n", w, h);
    for (unsigned y = 0; y < h; ++y)
        for (unsigned x = 0; x < w; ++x) {
            const std::uint32_t c = read_pixel(psm, bp, bw, x, y);
            const std::uint8_t px[3] = {static_cast<std::uint8_t>(c), static_cast<std::uint8_t>(c >> 8), static_cast<std::uint8_t>(c >> 16)};
            std::fwrite(px, 1, 3, f);
        }
    std::fclose(f);
}

void stats() {
    if (const char *spec = std::getenv("PS2_DUMP_VRAM")) dump_region(spec);
    gpu::stats();
    hwmetal::stats();
    if (hwdraw::g_on) hwdraw::waits_report();
    print_msg_times();
    std::fprintf(stderr, "[gs] %llu primitives drawn, register writes:", static_cast<unsigned long long>(g_primitives));
    for (int r = 0; r < 128; ++r)
        if (g_writes[r]) std::fprintf(stderr, " %02X:%llu", r, static_cast<unsigned long long>(g_writes[r]));
    std::fprintf(stderr, "\n");
}

}

namespace ps2::gs {

namespace {

std::atomic<std::uint32_t> g_state_done{0};
std::string g_state_error;

}

void render_state(ps2::state::Stream &s) {
    finish_deferred_download();  // the transfer and the download cache as they stand (#105)
    flush_and_wait();
    s.pod(g_state);
    ++g_setup_generation;
    s.pod(g_pmode);
    s.pod(g_smode1);
    s.pod(g_smode2);
    s.pod(g_srfsh);
    s.pod(g_synch1);
    s.pod(g_synch2);
    s.pod(g_syncv);
    s.pod(g_dispfb);
    s.pod(g_display);
    s.pod(g_extbuf);
    s.pod(g_extdata);
    s.pod(g_extwrite);
    s.pod(g_bgcolor);
    s.pod(g_csr);
    s.pod(g_imr);
    s.pod(g_busdir);
    s.pod(g_siglblid);
    if (s.version() >= 6) s.pod(g_finish_pending);
    else g_finish_pending = 0;
    s.pod(g_primitives);
    s.pod(g_odd_field);
    s.pod(g_transfer);
    s.pod(g_carry);
    s.size(g_carried);
    std::vector<std::uint32_t> vram, clut;
    std::uint32_t scale = 1;
    if (s.saving() && gpu_on()) {
        gpu::download(g_memory);
        gpu::read_state(vram, scale, clut);
    }
    // The hardware renderer's targets hold the newest contents of the pages they drew: written back at 1x first, so the state is GS memory as every renderer writes it (#88).
    if (s.saving() && hwdraw::g_on) hwdraw::save_memory();
    s.bytes(g_memory, kMemorySize);
    if (s.loading() && hwdraw::g_on) hwdraw::memory_loaded();
    s.pod(scale);
    s.vec(vram);
    s.vec(clut);
    if (s.loading() && gpu_on()) {
        if (vram.empty()) {
            vram.resize(kMemorySize / 4);
            std::memcpy(vram.data(), g_memory, kMemorySize);
            clut.assign(g_state.clut, g_state.clut + 512);
            scale = 1;
        }
        gpu::write_state(vram, scale, clut);
    }
}

void render_extra_state(ps2::state::Stream &s) {
    s.tag("gsextra");
    s.pod(cbp0);
    s.pod(cbp1);
    gpu::rendered_state(s);
}

void serve_state(const void *payload) {
    std::uintptr_t target;
    std::memcpy(&target, payload, sizeof target);
    try {
        render_state(*reinterpret_cast<ps2::state::Stream *>(target));
    } catch (const std::exception &e) {
        g_state_error = e.what();
    }
    g_state_done.fetch_add(1);
    queue::notify(g_state_done);
}

void state(ps2::state::Stream &s) {
    s.tag("gs");
    if (!queue::active()) {
        render_state(s);
        return;
    }
    g_state_error.clear();
    const std::uint32_t seen = g_state_done.load();
    const std::uintptr_t target = reinterpret_cast<std::uintptr_t>(&s);
    queue::post(queue::kState, 0, 0, &target, sizeof target);
    while (g_state_done.load() == seen) queue::wait(g_state_done, seen, queue::Why::State);
    if (!g_state_error.empty()) throw std::runtime_error(g_state_error);
}

}
