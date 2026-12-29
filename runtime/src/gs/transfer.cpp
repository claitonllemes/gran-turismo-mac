// GS memory: the swizzle tables and pixel addressing (read_pixel, write_pixel, address32), host-to-local transfers
// (feed_image, #104), local-to-local copies, and local-to-host downloads with their cache and deferred refresh (#105, #143).
// Part of the GS (gs.hpp); what the GS files share is in gs_state.hpp (#293).

#include "gs_state.hpp"

#include "hw/draw.hpp"
#include "queue.hpp"
#include "record.hpp"

#include "ps2/flares.hpp"

#include <arm_neon.h>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>
#include <vector>

namespace ps2::gs {

namespace detail {

Transfer g_transfer;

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
void put(std::uint32_t a, T v) {
    std::memcpy(g_memory + wrap(a), &v, sizeof v);
}

std::uint32_t page_address(std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t pw, std::uint32_t ph) {
    const std::uint32_t per_row = std::max<std::uint32_t>(1, bw * 64 / pw);
    return bp * 256 + ((x / pw) + (y / ph) * per_row) * 8192;
}

std::uint32_t bits_per_pixel(std::uint32_t psm) {
    switch (psm) {
    case PSMCT24:
    case PSMZ24: return 24;
    case PSMCT16:
    case PSMCT16S:
    case PSMZ16:
    case PSMZ16S: return 16;
    case PSMT8: return 8;
    case PSMT4: return 4;
    case PSMT8H: return 8;
    case PSMT4HL:
    case PSMT4HH: return 4;
    default: return 32;
    }
}


std::mutex g_cache_mutex;
std::vector<CachedDownload> g_download_cache;
DownloadKey g_shadow{};

// The same part of the same table, whatever frame and address it was read at.
static bool same_table(const DownloadTag &a, const DownloadTag &b) { return a.slot == b.slot && a.key.offset == b.key.offset && a.key.qwords == b.key.qwords; }

void remember(const DownloadTag &tag, const std::uint8_t *data, std::size_t bytes) {
    std::lock_guard lock(g_cache_mutex);
    auto it = std::find_if(g_download_cache.begin(), g_download_cache.end(), [&](const CachedDownload &c) { return same_table(c.tag, tag); });
    if (it == g_download_cache.end()) {
        if (g_download_cache.size() >= 16)
            g_download_cache.erase(
                std::min_element(g_download_cache.begin(), g_download_cache.end(), [](const CachedDownload &a, const CachedDownload &b) { return a.tag.frame < b.tag.frame; }));
        it = g_download_cache.insert(g_download_cache.end(), CachedDownload{});
    }
    it->tag = tag;
    it->data.assign(data, data + bytes);
}

// Only GT4's flare visibility table (64x8 CT32, read once per frame) may be answered from the cache (#143). Its one reader is a VU1 DMA REF tag, so the previous
// frame's bytes are safe there (#131). Every other download (rank-list car icons, the loading picture, the screen thumbnail, photo-mode autofocus Z, photo
// tiles) can repeat a key with different pixels behind it, and the EE uses the answer at once: those wait for the real pixels.
// PS2_EXACT_DOWNLOADS=1 makes the flare table wait for its real pixels too, as headless runs always do (#131: what the exact read costs in a windowed night race).
bool cacheable(const DownloadKey &key) {
    static const bool exact = std::getenv("PS2_EXACT_DOWNLOADS") != nullptr;
    if (exact) return false;
    const std::uint32_t spsm = static_cast<std::uint32_t>(key.buf >> 24) & 0x3Fu;
    const std::uint32_t rrw = static_cast<std::uint32_t>(key.reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(key.reg >> 32) & 0xFFFu;
    return spsm == PSMCT32 && rrw == 64 && rrh == 8;
}

void forget(const DownloadTag &tag) {
    std::lock_guard lock(g_cache_mutex);
    std::erase_if(g_download_cache, [&](const CachedDownload &c) { return same_table(c.tag, tag); });
}

// An answer older than this is not used: the lights of a camera or a road the game has left made the ones in view go out for a frame or two. The wait it costs comes once, at
// the first table after a stretch without any.
constexpr std::uint64_t kMaxAnswerAge = 6;
constexpr std::uint32_t kCutLights = 4;

static std::uint32_t g_flare_lights = ~0u, g_flare_light[ps2::kMaxFlareLights];  // emulation thread (set_flare_lights)

// Answers a read of `now` with an earlier table, when it can: a recent one, light by light, since one that leaves or comes into view moves every one after it to another
// texel. A light the earlier table does not have is dark until the next one, a frame or two after it came into view. When most of them are new and most of the earlier ones are
// gone the camera cut, and the read waits for the real pixels, which the cut hides; not for fewer than kCutLights
// new ones: on a dark stretch of road one lamp takes the place of the only other. Without the lights (no hook), only a table of the same address answers: it changes with most cuts.
static bool answer(const CachedDownload &c, const DownloadTag &now, std::uint8_t *data) {
    const DownloadTag &old = c.tag;
    if (now.frame - old.frame > kMaxAnswerAge) return false;
    const std::size_t bytes = c.data.size();
    if (now.lights == ~0u || old.lights == ~0u || now.key.offset || now.lights > ps2::kMaxFlareLights || old.lights > ps2::kMaxFlareLights || now.lights * 4u > bytes) {
        if (now.lights == ~0u ? !(old.key == now.key) : old.lights != now.lights) return false;
        std::memcpy(data, c.data.data(), bytes);
        return true;
    }
    std::uint32_t from[ps2::kMaxFlareLights], unknown = 0, at = 0;
    for (std::uint32_t i = 0; i < now.lights; ++i) {
        from[i] = ~0u;
        // The game walks its lights in the same order every frame: the next one is nearly always the one after the last found.
        for (std::uint32_t n = 0; n < old.lights && now.light[i]; ++n, ++at) {
            if (at >= old.lights) at = 0;
            if (old.light[at] == now.light[i]) {
                from[i] = at++;
                break;
            }
        }
        unknown += from[i] == ~0u;
    }
    if (unknown >= kCutLights && unknown * 2 > now.lights && (now.lights - unknown) * 2 < old.lights) return false;
    std::memcpy(data, c.data.data(), bytes);
    for (std::uint32_t i = 0; i < now.lights; ++i) {
        if (from[i] == ~0u) std::memset(data + i * 4u, 0, 4);
        else std::memcpy(data + i * 4u, c.data.data() + from[i] * 4u, 4);
    }
    return true;
}

// The tag of the EE's next download (emulation thread).
static DownloadTag tag_of(const DownloadKey &key) {
    static std::uint64_t frame = ~0ull;
    static std::uint32_t slot = 0;
    const std::uint64_t now = ps2::frame_count();
    if (now != frame) frame = now, slot = 0;
    else if (key.offset == 0) ++slot;
    DownloadTag tag{key, now, slot, g_flare_lights, {}};
    if (g_flare_lights <= ps2::kMaxFlareLights) std::memcpy(tag.light, g_flare_light, g_flare_lights * sizeof tag.light[0]);
    return tag;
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
    if (++g_transfer.x >= rrw) {
        g_transfer.x = 0;
        if (++g_transfer.y >= rrh) g_transfer.active = false;
    }
}

// The formats a host-to-local upload writes without reading the destination first (#325): the element type, the page's size in pixels and the table of byte offsets of a pixel
// inside its page. The others (4-bit, the 24-bit and the upper-byte formats) read the word they change and keep the per-pixel write.
template <std::uint32_t Psm>
struct RowFormat {
    static constexpr bool kRows = false;
};
template <>
struct RowFormat<PSMCT32> {
    static constexpr bool kRows = true;
    using Elem = std::uint32_t;
    static constexpr std::uint32_t kPw = 64, kPh = 32;
    static const std::uint32_t *row(std::uint32_t y) { return g_off32[y]; }
};
template <>
struct RowFormat<PSMZ32> {
    static constexpr bool kRows = true;
    using Elem = std::uint32_t;
    static constexpr std::uint32_t kPw = 64, kPh = 32;
    static const std::uint32_t *row(std::uint32_t y) { return g_offz32[y]; }
};
template <>
struct RowFormat<PSMCT16> {
    static constexpr bool kRows = true;
    using Elem = std::uint16_t;
    static constexpr std::uint32_t kPw = 64, kPh = 64;
    static const std::uint32_t *row(std::uint32_t y) { return g_off16[y]; }
};
template <>
struct RowFormat<PSMCT16S> {
    static constexpr bool kRows = true;
    using Elem = std::uint16_t;
    static constexpr std::uint32_t kPw = 64, kPh = 64;
    static const std::uint32_t *row(std::uint32_t y) { return g_off16s[y]; }
};
template <>
struct RowFormat<PSMZ16> {
    static constexpr bool kRows = true;
    using Elem = std::uint16_t;
    static constexpr std::uint32_t kPw = 64, kPh = 64;
    static const std::uint32_t *row(std::uint32_t y) { return g_offz16[y]; }
};
template <>
struct RowFormat<PSMZ16S> {
    static constexpr bool kRows = true;
    using Elem = std::uint16_t;
    static constexpr std::uint32_t kPw = 64, kPh = 64;
    static const std::uint32_t *row(std::uint32_t y) { return g_offz16s[y]; }
};
template <>
struct RowFormat<PSMT8> {
    static constexpr bool kRows = true;
    using Elem = std::uint8_t;
    static constexpr std::uint32_t kPw = 128, kPh = 64;
    static const std::uint32_t *row(std::uint32_t y) { return g_off8[y]; }
};

// The formats written a whole block (256 bytes) at a time where the data and the rectangle allow it (#364): the block's size in pixels, its byte offset inside the page from the
// pixel at its corner, and the write of one block from rows of pixels `stride` bytes apart. GT4's uploads arrive whole and start on a block: 99.9 % of the CT32 bytes and
// 77 % of the 4-bit ones of a race are whole blocks. The other formats are too few bytes per frame to pay for a shuffle of their own.
template <std::uint32_t Psm>
struct BlockFormat {
    static constexpr bool kBlocks = false;
};
template <>
struct BlockFormat<PSMCT32> {
    static constexpr bool kBlocks = true;
    static constexpr std::uint32_t kPw = 64, kPh = 32, kBw = 8, kBh = 8;
    static std::uint32_t offset(std::uint32_t x, std::uint32_t y) { return g_off32[y][x]; }
    // A column is two rows of eight pixels, their pairs taken in turn: a0 a1 b0 b1, a2 a3 b2 b3, ...
    static void write(std::uint8_t *out, const std::uint8_t *in, std::size_t stride) {
        for (int column = 0; column < 4; ++column, in += stride * 2, out += 64) {
            const uint64x2x2_t a = vld1q_u64_x2(reinterpret_cast<const std::uint64_t *>(in)), b = vld1q_u64_x2(reinterpret_cast<const std::uint64_t *>(in + stride));
            const uint64x2x4_t o = {{vzip1q_u64(a.val[0], b.val[0]), vzip2q_u64(a.val[0], b.val[0]), vzip1q_u64(a.val[1], b.val[1]), vzip2q_u64(a.val[1], b.val[1])}};
            vst1q_u64_x4(reinterpret_cast<std::uint64_t *>(out), o);
        }
    }
};
template <>
struct BlockFormat<PSMT4> {
    static constexpr bool kBlocks = true;
    static constexpr std::uint32_t kPw = 128, kPh = 128, kBw = 32, kBh = 16;
    static std::uint32_t offset(std::uint32_t x, std::uint32_t y) { return g_off4[y][x] / 2; }
    // A column is four rows of 32 pixels. Word k of a row pair holds pixel k of each group of eight, one group per byte; rows 0 and 1 are the low nibbles and rows 2 and 3 the
    // high ones, and one of the two (rows 2 and 3 in an even column, 0 and 1 in an odd one) has its words 0-3 and 4-7 swapped. Words then pair up as in CT32.
    static void write(std::uint8_t *out, const std::uint8_t *in, std::size_t stride) {
        static constexpr std::uint8_t kGroups[16] = {0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15};
        const uint8x16_t straight = vld1q_u8(kGroups), swapped = vextq_u8(straight, straight, 8);
        for (int column = 0; column < 4; ++column, in += stride * 4, out += 64) {
            const uint8x16_t low = (column & 1) ? swapped : straight, high = (column & 1) ? straight : swapped;
            uint64x2_t words[2][2];
            for (int r = 0; r < 2; ++r) {
                const uint8x16_t l = vqtbl1q_u8(vld1q_u8(in + stride * r), low), h = vqtbl1q_u8(vld1q_u8(in + stride * (r + 2)), high);
                const uint32x4_t even = vreinterpretq_u32_u8(vsliq_n_u8(l, h, 4)), odd = vreinterpretq_u32_u8(vsriq_n_u8(h, l, 4));
                words[r][0] = vreinterpretq_u64_u32(vzip1q_u32(even, odd)), words[r][1] = vreinterpretq_u64_u32(vzip2q_u32(even, odd));
            }
            const uint64x2x4_t o = {
                {vzip1q_u64(words[0][0], words[1][0]), vzip2q_u64(words[0][0], words[1][0]), vzip1q_u64(words[0][1], words[1][1]), vzip2q_u64(words[0][1], words[1][1])}};
            vst1q_u64_x4(reinterpret_cast<std::uint64_t *>(out), o);
        }
    }
};

// The rows [y, y + kBh) of a transfer, all of them in `data` and `y` on a block's first row: whole blocks where the rectangle covers them, single pixels at its left and right
// edges. Left to right, so a rectangle wider than the 2048 pixels it wraps at leaves the same pixels as one written row by row. False, and nothing written, where it does not
// cover a whole block, or where a row or a block starts inside a byte.
template <std::uint32_t Psm, std::uint32_t Bits>
bool feed_block_row(const std::uint8_t *data, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dsax, std::uint32_t ypos, std::uint32_t rrw) {
    using F = BlockFormat<Psm>;
    const std::uint32_t left = (0u - dsax) & (F::kBw - 1);
    if (rrw < left + F::kBw || ((rrw | left) * Bits & 7u)) return false;
    const std::uint32_t right = left + (rrw - left) / F::kBw * F::kBw;
    const std::size_t stride = static_cast<std::size_t>(rrw) * Bits / 8;
    auto edge = [&](std::uint32_t from, std::uint32_t to) {
        for (std::uint32_t r = 0; r < F::kBh; ++r)
            for (std::uint32_t x = from; x < to; ++x) {
                std::uint32_t v;
                if constexpr (Bits == 32) std::memcpy(&v, data + stride * r + x * 4, 4);
                else v = (data[stride * r + x / 2] >> ((x & 1u) * 4)) & 15u;
                write_px(Psm, dbp, dbw, (dsax + x) & 0x7FFu, ypos + r, v);
            }
    };
    edge(0, left);
    for (std::uint32_t x = left; x < right;) {
        const std::uint32_t xpos = (dsax + x) & 0x7FFu, in_page = xpos & (F::kPw - 1);
        const std::uint32_t base = page_address(dbp, dbw, xpos, ypos, F::kPw, F::kPh);
        const std::uint32_t run = std::min(right - x, F::kPw - in_page);
        for (std::uint32_t k = 0; k < run; k += F::kBw)
            F::write(g_memory + wrap(base + F::offset(in_page + k, ypos & (F::kPh - 1))), data + static_cast<std::size_t>(x + k) * Bits / 8, stride);
        x += run;
    }
    edge(right, rrw);
    return true;
}

// Host-to-local pixels of 4, 8, 16 or 32 bits (#104): the same writes in the same order as transfer_pixel makes one by one, with the transfer registers decoded once per
// call, each value read at its fixed width (a memcpy of a variable size was a call to memmove per pixel) and the write inlined for the format. The formats of RowFormat
// work a row at a time (#325): the offset table's row is picked once per row and the page address once per page crossed, so the pixels of a run cost one table read and one
// store each. A transfer wraps at 2048 pixels, which is a multiple of every page width, so a run never has to straddle the wrap.
// Where a row starts on a block's first row and the data holds the block's other rows too, CT32 and 4-bit write whole blocks (#364, feed_block_row).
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
    auto value_at = [&](std::size_t i) -> std::uint32_t {
        if constexpr (Bits == 32) {
            std::uint32_t v;
            std::memcpy(&v, data + i * 4, 4);
            return v;
        } else if constexpr (Bits == 16) {
            std::uint16_t h;
            std::memcpy(&h, data + i * 2, 2);
            return h;
        } else if constexpr (Bits == 8) return data[i];
        else return (data[i / 2] >> ((i & 1u) * 4)) & 15u;
    };
    std::size_t i = 0;
    while (i < count && active) {
        const std::uint32_t ypos = (dsay + y) & 0x7FFu;
        if constexpr (BlockFormat<Psm>::kBlocks) {
            constexpr std::uint32_t kBh = BlockFormat<Psm>::kBh;
            const std::size_t pixels = static_cast<std::size_t>(rrw) * kBh;
            if (!x && !(ypos & (kBh - 1)) && y + kBh <= rrh && count - i >= pixels && feed_block_row<Psm, Bits>(data + i * Bits / 8, dbp, dbw, dsax, ypos, rrw)) {
                i += pixels, y += kBh, active = y < rrh;
                continue;
            }
        }
        const std::uint32_t row_n = static_cast<std::uint32_t>(std::min<std::size_t>(rrw - x, count - i));  // the pixels of this row
        const bool row_ends = row_n == rrw - x;
        if constexpr (RowFormat<Psm>::kRows) {
            using F = RowFormat<Psm>;
            const std::uint32_t *row = F::row(ypos & (F::kPh - 1));
            for (std::uint32_t n = row_n; n;) {
                const std::uint32_t xpos = (dsax + x + (row_n - n)) & 0x7FFu;
                const std::uint32_t base = page_address(dbp, dbw, xpos, ypos, F::kPw, F::kPh);
                const std::uint32_t run = std::min(n, F::kPw - (xpos & (F::kPw - 1)));
                for (std::uint32_t k = 0; k < run; ++k) put<typename F::Elem>(base + row[(xpos + k) & (F::kPw - 1)], static_cast<typename F::Elem>(value_at(i + k)));
                i += run, n -= run;
            }
        } else {
            for (std::uint32_t k = 0; k < row_n; ++k) write_px(Psm, dbp, dbw, (dsax + x + k) & 0x7FFu, ypos, value_at(i + k));
            i += row_n;
        }
        if (row_ends) {
            x = 0;
            if (++y >= rrh) active = false;
        } else x += row_n;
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
        const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu,
                            dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
        const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu, dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
        const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
        if (!rrw) return;
        for (std::size_t i = 0; i < bytes / 4 && g_transfer.active; ++i) {
            std::uint32_t v;
            std::memcpy(&v, data + i * 4, 4);
            write_px(dpsm, dbp, dbw, (dsax + g_transfer.x) & 0x7FFu, (dsay + g_transfer.y) & 0x7FFu, v);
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
    const bool was = g_transfer.active;
    feed_image_now(data, bytes);
    if ((g_state.trxdir & 3u) == 0) {
        if (was && !g_transfer.active) hwdraw::upload_done();  // (#314) a target that took the upload loads it now
        record::step(record::Step::image);
    }
}

void local_copy() {
    const std::uint64_t buf = g_state.bitbltbuf, pos = g_state.trxpos, reg = g_state.trxreg;
    const std::uint32_t sbp = static_cast<std::uint32_t>(buf) & 0x3FFFu, sbw = static_cast<std::uint32_t>(buf >> 16) & 0x3Fu, spsm = static_cast<std::uint32_t>(buf >> 24) & 0x3Fu;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu,
                        dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
    const std::uint32_t ssax = static_cast<std::uint32_t>(pos) & 0x7FFu, ssay = static_cast<std::uint32_t>(pos >> 16) & 0x7FFu;
    const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu, dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
    const std::uint32_t dir = static_cast<std::uint32_t>(pos >> 59) & 3u;
    const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
    std::vector<std::uint32_t> pixels(static_cast<std::size_t>(rrw) * rrh);
    for (std::uint32_t y = 0; y < rrh; ++y)
        for (std::uint32_t x = 0; x < rrw; ++x) pixels[y * rrw + x] = read_pixel(spsm, sbp, sbw, (ssax + x) & 0x7FFu, (ssay + y) & 0x7FFu);
    for (std::uint32_t y = 0; y < rrh; ++y) {
        const std::uint32_t sy = (dir & 2u) ? rrh - 1 - y : y;
        for (std::uint32_t x = 0; x < rrw; ++x) {
            const std::uint32_t sx = (dir & 1u) ? rrw - 1 - x : x;
            write_pixel(dpsm, dbp, dbw, (dsax + x) & 0x7FFu, (dsay + y) & 0x7FFu, pixels[sy * rrw + sx]);
        }
    }
}

}  // namespace detail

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

std::uint32_t address32(std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) { return wrap(page_address(bp, bw, x, y, 64, 32) + g_off32[y & 31][x & 63]); }

void pixel_bits(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t &a, std::uint32_t &bytes, std::uint32_t &bits) {
    px_bits(psm, bp, bw, x, y, a, bytes, bits);
}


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

// The CLUT block CLD loads in storage mode 0 (#323): `entries` colours (16, or 256 in the 8-bit swizzle), as read_pixel (cpsm, cbp, 1, x, y) gives them one by one, with the page
// address worked out once (a 16x16 block of 32 or 16 bit pixels is inside the buffer's first page). The formats it does not cover (and a 24-bit CLUT) return false.
bool read_clut_block(std::uint32_t cpsm, std::uint32_t cbp, bool eight, std::uint32_t *out) {
    const std::uint32_t entries = eight ? 256u : 16u;
    auto coord = [&](std::uint32_t i, std::uint32_t &x, std::uint32_t &y) {
        if (eight) {
            const std::uint32_t j = (i & ~0x18u) | ((i & 0x08u) << 1) | ((i & 0x10u) >> 1);
            x = j & 15u, y = j >> 4;
        } else {
            x = i & 7u, y = i >> 3;
        }
    };
    std::uint32_t x, y;
    switch (cpsm) {
    case PSMCT32: {
        const std::uint32_t base = page_address(cbp, 1, 0, 0, 64, 32);
        for (std::uint32_t i = 0; i < entries; ++i) coord(i, x, y), out[i] = get<std::uint32_t>(base + g_off32[y][x]);
        return true;
    }
    case PSMCT16: {
        const std::uint32_t base = page_address(cbp, 1, 0, 0, 64, 64);
        for (std::uint32_t i = 0; i < entries; ++i) coord(i, x, y), out[i] = get<std::uint16_t>(base + g_off16[y][x]);
        return true;
    }
    case PSMCT16S: {
        const std::uint32_t base = page_address(cbp, 1, 0, 0, 64, 64);
        for (std::uint32_t i = 0; i < entries; ++i) coord(i, x, y), out[i] = get<std::uint16_t>(base + g_off16s[y][x]);
        return true;
    }
    default: return false;
    }
}

void write_pixel(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t value) { write_px(psm, bp, bw, x, y, value); }

void write_image(const std::uint8_t *data, std::uint32_t qwords) { feed_image(data, static_cast<std::size_t>(qwords) * 16); }

std::atomic<std::uint32_t> g_downloads{0};
std::atomic<std::uint64_t> g_download_misses{0}, g_download_hits{0};

void download_counts(std::uint64_t &misses, std::uint64_t &hits, std::uint64_t &readbacks) {
    misses = g_download_misses.load(std::memory_order_relaxed);
    hits = g_download_hits.load(std::memory_order_relaxed);
    readbacks = hwdraw::readbacks();
}

// PS2_TRACE_DOWNLOADS=1: one line per GS-to-host download with its shape, whether its key repeats an earlier download's (the cases the cache would
// answer with old bytes if it took every key), whether it may be cached, whether it was answered from the cache (#143) and an FNV-1a hash of the bytes the
// EE got (#131: two runs' traces show whether a renderer, a scale or the cache changed what the game read). Headless runs have no GS thread: the key there is
// the transfer registers and the transfer's progress, from GS state.
const bool g_trace_downloads = std::getenv("PS2_TRACE_DOWNLOADS") != nullptr;
std::vector<DownloadKey> g_traced_keys;

void trace_download(const DownloadKey &key, bool hit, const std::uint8_t *data) {
    const bool repeat = std::find(g_traced_keys.begin(), g_traced_keys.end(), key) != g_traced_keys.end();
    if (!repeat) g_traced_keys.push_back(key);
    std::uint64_t hash = 0xCBF29CE484222325ull;
    for (std::size_t i = 0; i < static_cast<std::size_t>(key.qwords) * 16; ++i) hash = (hash ^ data[i]) * 0x100000001B3ull;
    std::fprintf(stderr, "[download] frame %llu psm 0x%02X %ux%u dbp 0x%04X qwords %u offset %u repeat %d cacheable %d lights %d hit %d bytes %016llX\n",
                 static_cast<unsigned long long>(ps2::frame_count()), static_cast<unsigned>((key.buf >> 24) & 0x3Fu), static_cast<unsigned>(key.reg & 0xFFFu),
                 static_cast<unsigned>((key.reg >> 32) & 0xFFFu), static_cast<unsigned>(key.buf & 0x3FFFu), key.qwords, key.offset, repeat ? 1 : 0, cacheable(key) ? 1 : 0,
                 static_cast<int>(g_flare_lights), hit ? 1 : 0, static_cast<unsigned long long>(hash));
    // PS2_TRACE_DOWNLOADS=bytes also prints the bytes of a download of up to 4 KiB, 32 bytes a line (#156: the flare table is 2 KiB).
    static const bool bytes = std::strcmp(std::getenv("PS2_TRACE_DOWNLOADS"), "bytes") == 0;
    const std::size_t n = static_cast<std::size_t>(key.qwords) * 16;
    if (!bytes || n > 4096) return;
    for (std::size_t at = 0; at < n; at += 32) {
        char line[80];
        for (std::size_t i = 0; i < 32 && at + i < n; ++i) std::snprintf(line + 2 * i, 3, "%02x", data[at + i]);
        std::fprintf(stderr, "[download]   %04zx %s\n", at, line);
    }
}

void read_image(std::uint8_t *data, std::uint32_t qwords) {
    if (!queue::active()) {
        const DownloadKey key{g_state.bitbltbuf, g_state.trxpos, g_state.trxreg, g_transfer.y << 16 | g_transfer.x, qwords};
        render_read_image(data, qwords);
        if (g_trace_downloads) trace_download(key, false, data);
        return;
    }
    DownloadKey key = g_shadow;
    key.qwords = qwords;
    g_shadow.offset += qwords * 16;
    const std::size_t bytes = static_cast<std::size_t>(qwords) * 16;
    const bool keep = cacheable(key);
    const DownloadTag tag = keep ? tag_of(key) : DownloadTag{key, 0, 0, 0, {}};
    if (keep) {
        std::lock_guard lock(g_cache_mutex);
        const auto it = std::find_if(g_download_cache.begin(), g_download_cache.end(), [&](const CachedDownload &c) { return same_table(c.tag, tag); });
        if (it != g_download_cache.end() && it->data.size() == bytes && answer(*it, tag, data)) {
            g_download_hits.fetch_add(1, std::memory_order_relaxed);
            queue::post(queue::kDownloadAsync, qwords, 0, &tag, sizeof tag);
            if (g_trace_downloads) trace_download(key, true, data);
            return;
        }
    }
    g_download_misses.fetch_add(1, std::memory_order_relaxed);
    const std::uint32_t seen = g_downloads.load();
    const std::uintptr_t target = reinterpret_cast<std::uintptr_t>(data);
    queue::post(queue::kDownload, qwords, 0, &target, sizeof target);
    while (g_downloads.load() == seen) queue::wait(g_downloads, seen, queue::Why::Download);
    if (g_trace_downloads) trace_download(key, false, data);
    if (keep) remember(tag, data, bytes);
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

DeferredDownload g_deferred;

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
    remember(d.tag, fresh.data(), fresh.size());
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

}  // namespace ps2::gs

void ps2::set_flare_lights(std::uint32_t lights, const std::uint32_t *ids) {
    ps2::gs::detail::g_flare_lights = lights;
    if (lights <= kMaxFlareLights) std::memcpy(ps2::gs::detail::g_flare_light, ids, lights * sizeof *ids);
}
