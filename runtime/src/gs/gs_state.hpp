#pragma once

// State shared by the GS's own files (gs.cpp, transfer.cpp, capture.cpp, display.cpp), and nothing else may include it
// (#293): the GS registers and memory, transfer and download state, render-thread message timing, and the functions one
// of those files defines for the others. The GS's interface is gs.hpp.

#include "gs.hpp"

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>
#include <vector>

namespace ps2::gs {

namespace detail {

struct MsgTime {
    std::atomic<std::uint64_t> n{0}, ns{0};  // atomic: the speed line reads them from another thread (render_profile)
};

struct Transfer {
    bool active = false;
    std::uint32_t x = 0, y = 0;
    std::uint32_t pending_bits = 0, pending = 0;
};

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

// ---- gs.cpp ----
alignas(64) extern std::uint8_t g_memory[kMemorySize];
extern std::uint64_t g_pmode, g_smode2;
extern std::uint64_t g_dispfb[2], g_display[2];
extern std::uint64_t g_primitives;
extern bool g_odd_field;
bool cpu_only();
extern MsgTime g_msg_time[32];
extern const bool g_trace_msgs;

// ---- transfer.cpp ----
extern Transfer g_transfer;
extern std::mutex g_cache_mutex;
extern std::vector<CachedDownload> g_download_cache;
extern DownloadKey g_shadow;
extern std::uint8_t g_carry[4];
extern std::size_t g_carried;
void build_tables();
void feed_image(const std::uint8_t *data, std::size_t bytes);
void local_copy();
void remember(const DownloadKey &key, const std::uint8_t *data, std::size_t bytes);
void forget(const DownloadKey &key);

}  // namespace detail

using namespace detail;

// A download cache refresh put off to the next vblank (#105): the transfer as it stood, read again from GS memory with the GPU's copy of the source pages in it.
struct DeferredDownload {
    bool on = false;
    DownloadKey key{};
    std::uint32_t qwords = 0;
    Transfer transfer{};
    std::uint8_t carry[4] = {};
    std::size_t carried = 0;
    std::uint64_t buf = 0, pos = 0, reg = 0, dir = 0;
};

extern DeferredDownload g_deferred;
extern std::atomic<std::uint32_t> g_downloads;
void finish_deferred_download();
void read_from_memory(std::uint8_t *data, std::uint32_t qwords);

// ---- capture.cpp ----
namespace capture {
extern const bool g_on;  // PS2_CAPTURE is set
bool active();
void prim(const State &s, int needed);
void transfer(const State &s, std::uint64_t dir);
void vblank();
}  // namespace capture

// ---- gs.cpp ----
void start_hw_draws();
extern bool g_draw_hooks;

}  // namespace ps2::gs
