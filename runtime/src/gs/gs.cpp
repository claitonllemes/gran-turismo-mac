// The GS (interface in gs.hpp): its registers and privileged registers, primitive kicks and vertices, CLUT loads, reset,
// vblank, the render thread's message loop (render_pending), save states of GS memory, and stats.
// Memory layout and transfers are in transfer.cpp, display read-out in display.cpp, PS2_CAPTURE in capture.cpp; what these
// files share is in gs_state.hpp (#293).

#include "gs_state.hpp"

#include "census.hpp"
#include "hw/draw.hpp"
#include "hw/metal.hpp"
#include "hw/proto.hpp"
#include "gif.hpp"
#include "movie.hpp"
#include "queue.hpp"
#include "raster.hpp"
#include "record.hpp"
#include "strip_loop.hpp"
#include "../hw.hpp"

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

namespace detail {

alignas(64) std::uint8_t g_memory[kMemorySize];

std::uint64_t g_pmode, g_smode1, g_smode2, g_srfsh, g_synch1, g_synch2, g_syncv;
std::uint64_t g_dispfb[2], g_display[2], g_extbuf, g_extdata, g_extwrite, g_bgcolor;
std::uint64_t g_csr = 0x551B4000ull, g_imr = 0x7F00ull, g_busdir, g_siglblid;
std::uint32_t g_finish_pending = 0;
std::uint64_t g_primitives = 0;

// PS2_GS=cpu: the CPU rasteriser (raster.cpp, 1x) draws every primitive, the reference (#62). In a window the Metal backend only presents GS memory.
bool cpu_only() {
    static const bool on = [] {
        const char *gs = std::getenv("PS2_GS");
        return gs && std::strcmp(gs, "cpu") == 0;
    }();
    return on;
}

bool trace_display() {
    static const bool enabled = std::getenv("PS2_TRACE_DISPLAY") != nullptr;
    return enabled;
}
std::uint64_t g_writes[128];
bool g_odd_field = false;

void raise(std::uint32_t bit) {
    g_csr |= bit;
    if (!(g_imr & (bit << 8))) hw::intc_raise(0);
}

// PS2_HW_WAITS=1: where the render thread's time goes by message type (#99).
MsgTime g_msg_time[32];
const bool g_trace_msgs = std::getenv("PS2_HW_WAITS") != nullptr;
// PS2_TRACE_GSSEQ=<n>: 100000 register writes from the n-th on. Read at start: write() and write_packed() test it for every register (#361).
const char *const g_trace_seq = std::getenv("PS2_TRACE_GSSEQ");

constexpr const char *kMsgNames[32] = {
    "wrap",      "gif", "gifReset",  "reset",  "softReset", "vblank",      "present", "download",  "vif1", "vif1Write", "vuReset", "state", "vuFence", "downloadAsync",
    "path3Idle", "",    "hw before", "raster", "hw after",  "hw transfer", "hw clut", "hw vblank", "",     "",          "",        "",      "",        "",
    "",          "",    "",          ""};

// The longest message since the speed line last asked (#355): ns << 8 | type, so the larger value is the longer one.
std::atomic<std::uint64_t> g_longest_msg{0};

void print_msg_times() {
    if (!g_trace_msgs) return;
    std::fprintf(stderr, "[waits] time in the draw path and message handlers (nested calls counted in both), over the frames since the start:");
    const double frames = std::max<double>(1.0, static_cast<double>(g_msg_time[21].n.load()));
    for (int i = 0; i < 32; ++i)
        if (g_msg_time[i].n)
            std::fprintf(stderr, "\n[waits]   %-14s %10llu calls  %8.0f ms  = %6.2f ms/frame (incl. waits)", kMsgNames[i], static_cast<unsigned long long>(g_msg_time[i].n.load()),
                         g_msg_time[i].ns.load() / 1e6, g_msg_time[i].ns.load() / 1e6 / frames);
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

// The entries a CLUT load read, by the token hwdraw::clut_load gives it (#327): the token is the same for the same palette read from GS memory bytes that were not written since, so a
// load with a token in the memo copies the entries it read then. Races reload a few dozen palettes ~1600 times a frame, in turns, so each token keeps its own entries.
struct ClutMemo {
    std::uint64_t token = 0;
    std::uint32_t v[256];
};
ClutMemo g_clut_memo[64];

// The slots a load writes: `n` entries from slot `first`, wrapping at 512 (CSM2 with CSA above 16). `put` copies the memo into them, else they are copied out to the memo.
void clut_slots(std::uint32_t first, std::uint32_t n, std::uint32_t *memo, bool put) {
    const std::uint32_t head = std::min(n, 512u - first);
    if (put) {
        std::memcpy(g_state.clut + first, memo, head * 4u);
        std::memcpy(g_state.clut, memo + head, (n - head) * 4u);
    } else {
        std::memcpy(memo, g_state.clut + first, head * 4u);
        std::memcpy(memo + head, g_state.clut, (n - head) * 4u);
    }
}

void load_clut(std::uint64_t tex0) {
    const std::uint32_t cld = static_cast<std::uint32_t>(tex0 >> 61) & 7u;
    const std::uint32_t cbp = static_cast<std::uint32_t>(tex0 >> 37) & 0x3FFFu;
    switch (cld) {
    case 0: return;
    case 1: break;
    case 2: cbp0 = cbp; break;
    case 3: cbp1 = cbp; break;
    case 4:
        if (cbp0 == cbp) return;
        cbp0 = cbp;
        break;
    case 5:
        if (cbp1 == cbp) return;
        cbp1 = cbp;
        break;
    default: return;
    }
    if (census::g_on) census::clut_load(tex0, g_state.texclut);
    if (hwproto::g_on) hwproto::clut_load(tex0, g_state.texclut);
    std::uint64_t token = 0;
    if (hwdraw::g_on) {
        MsgScope m(20);
        token = hwdraw::clut_load(tex0, g_state.texclut);
    }
    const std::uint32_t psm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu;
    const std::uint32_t csm = static_cast<std::uint32_t>(tex0 >> 55) & 1u;
    const std::uint32_t csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
    const bool eight = psm == PSMT8 || psm == PSMT8H;
    const std::uint32_t entries = eight ? 256u : 16u;
    const std::uint32_t texclut = static_cast<std::uint32_t>(g_state.texclut);
    const std::uint32_t first = csm ? csa * 16u : eight ? 0u : (csa & 15u) * 16u;
    ClutMemo *memo = token ? &g_clut_memo[token & 63u] : nullptr;
    if (memo && memo->token == token) {
        clut_slots(first, entries, memo->v, true);
        return;
    }
    const auto read = [&] {
        std::uint32_t block[256];
        if (!csm && read_clut_block(cpsm == 0 ? PSMCT32 : cpsm, cbp, eight, block)) {
            for (std::uint32_t i = 0; i < entries; ++i) g_state.clut[eight ? i : ((csa & 15u) * 16u + i) & 255u] = block[i];
            return;
        }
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
    };
    read();
    if (memo) {
        memo->token = token;
        clut_slots(first, entries, memo->v, false);
    }
}

}  // namespace detail

std::uint8_t *memory() { return g_memory; }

void init() {
    static bool built = false;
    if (built) return;
    build_tables();
    built = true;
    // PS2_GS_RENDERER=hw (every gt4-run, #62): the Metal backend (#57) owns the window and presents from the hardware renderer's targets (#87). The
    // draw path starts with the first primitive (start_hw_draws); the CPU rasteriser draws only what it declines (#97). Without it (gs-replay, or
    // PS2_GS_RENDERER unset), the CPU rasteriser draws everything at 1x: the reference.
    if (hwmetal::init()) std::fprintf(stderr, cpu_only() ? "[gs] CPU renderer (PS2_GS=cpu), presented through Metal\n" : "[gs] hardware renderer: Metal draws and presents\n");
}

void render_reset() {
    record::message(record::kReset, 0);
    init();
    std::memset(&g_state, 0, sizeof g_state);
    std::memset(g_memory, 0, sizeof g_memory);
    ++g_setup_generation;
    g_transfer = Transfer{};
    g_primitives = 0;
    raster::reset();
    if (census::g_on) census::reset();
    if (hwdraw::g_on) hwdraw::memory_loaded();
    movie::reset();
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

// A game run with PS2_GS_RENDERER=hw (#87): the Metal draw path at the internal scale (PS2_SCALE, "2.5" or "6x5", 1 to 6 per axis), without the
// per-draw check gs-replay does. gs-replay starts its own before the first primitive, so this one is only the game's.
void start_hw_draws() {
    static bool tried = false;
    if (tried) return;
    tried = true;
    if (cpu_only()) return;
    hwdraw::Options o;
    o.check = false;
    o.keys = true;  // #62: record the keys seen and build the ones earlier runs recorded
    // PS2_HW_CPU=1 keeps the CPU rasteriser drawing every primitive too (GS memory then stays current, as in a replay): the reference for comparisons.
    o.cpu_off = std::getenv("PS2_HW_CPU") == nullptr;
    // PS2_HW_PIPELINES=sync|uber (#142), as gs-replay --hw-pipelines: async (the default) draws with the ubershader until a specialised pipeline is
    // compiled, so which one drew a frame depends on timing and dumps are not reproducible; sync compiles each one when first needed.
    if (const char *how = std::getenv("PS2_HW_PIPELINES")) {
        const std::string h = how;
        if (h == "sync") o.pipelines = hwdraw::Options::Pipelines::Sync;
        else if (h == "uber") o.pipelines = hwdraw::Options::Pipelines::Uber;
        else if (h != "async") std::fprintf(stderr, "[gs] PS2_HW_PIPELINES is async, sync or uber; using async\n");
    }
    if (const char *scale = std::getenv("PS2_SCALE")) {
        char *end = nullptr;
        o.scale_x = o.scale_y = std::strtod(scale, &end);
        if (end && *end == 'x') o.scale_y = std::strtod(end + 1, nullptr);
        o.scale_x = std::clamp(o.scale_x, 1.0, 6.0), o.scale_y = std::clamp(o.scale_y, 1.0, 6.0);
    }
    if (!hwdraw::start(o)) std::fprintf(stderr, "[gs] the Metal draw path did not start: the window shows GS memory\n");
}

// False once a primitive found nothing but the Metal draw path to serve (#361): no trace, capture, census, prototype, snapshot count or checked run, so draw_queue tests this
// alone. Every option behind it is read at start; what turns one on later (hwproto::start, a replay's snapshot) sets it back to true.
bool g_draw_hooks = true;

namespace {

[[gnu::noinline]] void draw_queue_hooked(State &s, int needed) {
    if (hwproto::g_on) hwproto::draw(s, s.queue, needed);
    if (!hwdraw::g_on && hwmetal::active()) start_hw_draws();
    // gs-replay --renderer hw (#69): Metal draws the untextured primitive from the memory the CPU renderer is about to change.
    const bool hw_drawn = hwdraw::g_on && [&] {
        MsgScope m(16);
        return hwdraw::before(s, s.queue, needed);
    }();
    // A game run (#97): a primitive the Metal path drew is not drawn again by the CPU rasteriser (draws the Metal path declines still are).
    if (!(hw_drawn && hwdraw::cpu_left_out())) {
        MsgScope m(17);
        raster::draw(s, s.queue, needed);
    }
    if (hw_drawn) {
        MsgScope m(18);
        hwdraw::after();
    }
    // A movie uploaded one field per vsync is shown deinterlaced by the presenter (#154).
    if (hwdraw::g_on) movie::draw(s, needed);
    if (capture::g_on) capture::prim(s, needed);
    if (census::g_on) census::draw(s, s.queue, needed);
    ++g_primitives;
    record::step(record::Step::primitive);
    g_draw_hooks = !hwdraw::unchecked_game() || hwproto::g_on || g_trace_msgs || capture::g_on || census::g_on || record::g_counting;
}

}  // namespace

// Draws the primitive whose vertices are the first `needed` of the queue.
void draw_queue(State &s, int needed) {
    if (g_draw_hooks) [[unlikely]] {
        draw_queue_hooked(s, needed);
        return;
    }
    if (!hwdraw::before(s, s.queue, needed)) raster::draw(s, s.queue, needed);
    movie::draw(s, needed);
    ++g_primitives;
}

void kick(bool draw) {
    State &s = g_state;
    const std::uint32_t prim = static_cast<std::uint32_t>(s.prim) & 7u;
    const int needed = prim == 0 ? 1 : (prim == 1 || prim == 2 || prim == 6) ? 2 : prim == 7 ? 1 : 3;
    if (s.count < needed) return;
    if (draw) draw_queue(s, needed);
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
    default: s.count = 0; break;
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
    case 0x06:
    case 0x07: return &s.ctx[reg - 6].tex0;
    case 0x08:
    case 0x09: return &s.ctx[reg - 8].clamp;
    case 0x14:
    case 0x15: return &s.ctx[reg - 0x14].tex1;
    case 0x18:
    case 0x19: return &s.ctx[reg - 0x18].xyoffset;
    case 0x1A: return &s.prmodecont;
    case 0x1B: return &s.prmode;
    case 0x1C: return &s.texclut;
    case 0x22: return &s.scanmsk;
    case 0x34:
    case 0x35: return &s.ctx[reg - 0x34].miptbp1;
    case 0x36:
    case 0x37: return &s.ctx[reg - 0x36].miptbp2;
    case 0x3B: return &s.texa;
    case 0x3D: return &s.fogcol;
    case 0x40:
    case 0x41: return &s.ctx[reg - 0x40].scissor;
    case 0x42:
    case 0x43: return &s.ctx[reg - 0x42].alpha;
    case 0x44: return &s.dimx;
    case 0x45: return &s.dthe;
    case 0x46: return &s.colclamp;
    case 0x47:
    case 0x48: return &s.ctx[reg - 0x47].test;
    case 0x49: return &s.pabe;
    case 0x4A:
    case 0x4B: return &s.ctx[reg - 0x4A].fba;
    case 0x4C:
    case 0x4D: return &s.ctx[reg - 0x4C].frame;
    case 0x4E:
    case 0x4F: return &s.ctx[reg - 0x4E].zbuf;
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
    if (g_trace_seq) [[unlikely]] {
        static std::uint64_t n = 0, start = std::strtoull(g_trace_seq, nullptr, 10);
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
    case 0x04:
        vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu, static_cast<std::uint32_t>(value >> 32) & 0xFFFFFFu,
               static_cast<std::uint8_t>(value >> 56), true);
        break;
    case 0x05:
        vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu, static_cast<std::uint32_t>(value >> 32),
               static_cast<std::uint8_t>(s.fog >> 56), true);
        break;
    case 0x06:
    case 0x07:
        s.ctx[reg - 6].tex0 = value;
        load_clut(value);
        break;
    case 0x08:
    case 0x09: s.ctx[reg - 8].clamp = value; break;
    case 0x0A: s.fog = value; break;
    case 0x0C:
        vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu, static_cast<std::uint32_t>(value >> 32) & 0xFFFFFFu,
               static_cast<std::uint8_t>(value >> 56), false);
        break;
    case 0x0D:
        vertex(static_cast<std::uint32_t>(value) & 0xFFFFu, static_cast<std::uint32_t>(value >> 16) & 0xFFFFu, static_cast<std::uint32_t>(value >> 32),
               static_cast<std::uint8_t>(s.fog >> 56), false);
        break;
    case 0x14:
    case 0x15: s.ctx[reg - 0x14].tex1 = value; break;
    case 0x16:
    case 0x17: {
        Context &c = s.ctx[reg - 0x16];
        const std::uint64_t mask = 0xFFFFFFE0'03F00000ull;
        c.tex0 = (c.tex0 & ~mask) | (value & mask);
        load_clut(c.tex0);
        break;
    }
    case 0x18:
    case 0x19: s.ctx[reg - 0x18].xyoffset = value; break;
    case 0x1A: s.prmodecont = value; break;
    case 0x1B: s.prmode = value; break;
    case 0x1C: s.texclut = value; break;
    case 0x22: s.scanmsk = value; break;
    case 0x34:
    case 0x35: s.ctx[reg - 0x34].miptbp1 = value; break;
    case 0x36:
    case 0x37: s.ctx[reg - 0x36].miptbp2 = value; break;
    case 0x3B: s.texa = value; break;
    case 0x3D: s.fogcol = value; break;
    case 0x3F: break;
    case 0x40:
    case 0x41: s.ctx[reg - 0x40].scissor = value; break;
    case 0x42:
    case 0x43: s.ctx[reg - 0x42].alpha = value; break;
    case 0x44: s.dimx = value; break;
    case 0x45: s.dthe = value; break;
    case 0x46: s.colclamp = value; break;
    case 0x47:
    case 0x48: s.ctx[reg - 0x47].test = value; break;
    case 0x49: s.pabe = value; break;
    case 0x4A:
    case 0x4B: s.ctx[reg - 0x4A].fba = value; break;
    case 0x4C:
    case 0x4D: s.ctx[reg - 0x4C].frame = value; break;
    case 0x4E:
    case 0x4F: s.ctx[reg - 0x4E].zbuf = value; break;
    case 0x50: s.bitbltbuf = value; break;
    case 0x51: s.trxpos = value; break;
    case 0x52: s.trxreg = value; break;
    case 0x53:
        if (trace_display()) {
            std::fprintf(stderr, "[gs] trx dir %llu buf 0x%016llX pos 0x%016llX reg 0x%016llX\n", static_cast<unsigned long long>(value & 3u),
                         static_cast<unsigned long long>(s.bitbltbuf), static_cast<unsigned long long>(s.trxpos), static_cast<unsigned long long>(s.trxreg));
        }
        if (capture::g_on) capture::transfer(s, value);
        if (census::g_on) census::transfer(s, value);
        if (hwproto::g_on) hwproto::transfer(s, value);
        if (hwdraw::g_on) {
            MsgScope m(19);
            hwdraw::transfer(s, value);
        }
        if (hwdraw::g_on) movie::transfer(s, value);
        s.trxdir = value;
        g_transfer = Transfer{};
        g_carried = 0;
        if ((value & 3u) == 0) g_transfer.active = true;
        else if ((value & 3u) == 2) {
            local_copy();
            record::step(record::Step::copy);
        } else if ((value & 3u) == 1) g_transfer.active = true;
        break;
    case 0x54: feed_image(reinterpret_cast<const std::uint8_t *>(&value), 8); break;
    case 0x60:
    case 0x61:
    case 0x62:
        if (!queue::active()) signal(reg, value);
        break;
    default: break;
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
    if (g_trace_seq) [[unlikely]] {
        static std::uint64_t n = 0, start = std::strtoull(g_trace_seq, nullptr, 10);
        if (++n >= start && n < start + 100000) std::fprintf(stderr, "[gs] w %02X %016llX\n", reg, static_cast<unsigned long long>(q.d[0]));
    }
    switch (reg) {
    case 0x0: write(0x00, q.d[0] & 0x7FFu); break;
    case 0x1: {
        std::uint32_t qbits;
        std::memcpy(&qbits, &s.q, 4);
        s.rgbaq = (q.w[0] & 0xFFu) | ((q.w[1] & 0xFFu) << 8) | ((q.w[2] & 0xFFu) << 16) | ((q.w[3] & 0xFFu) << 24) | (static_cast<std::uint64_t>(qbits) << 32);
        break;
    }
    case 0x2:
        s.st = q.d[0];
        std::memcpy(&s.q, &q.w[2], 4);
        break;
    case 0x3: s.uv = (q.w[0] & 0x3FFFu) | ((q.w[1] & 0x3FFFu) << 16); break;
    case 0x4: {
        const std::uint64_t v = (q.w[0] & 0xFFFFu) | (static_cast<std::uint64_t>(q.w[1] & 0xFFFFu) << 16) | (static_cast<std::uint64_t>((q.w[2] >> 4) & 0xFFFFFFu) << 32) |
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
    case 0xC:
        write(0x0C, (q.w[0] & 0xFFFFu) | (static_cast<std::uint64_t>(q.w[1] & 0xFFFFu) << 16) | (static_cast<std::uint64_t>((q.w[2] >> 4) & 0xFFFFFFu) << 32) |
                        (static_cast<std::uint64_t>((q.w[3] >> 4) & 0xFFu) << 56));
        break;
    case 0xD: write(0x0D, (q.w[0] & 0xFFFFu) | (static_cast<std::uint64_t>(q.w[1] & 0xFFFFu) << 16) | (static_cast<std::uint64_t>(q.w[2]) << 32)); break;
    case 0xE: write(static_cast<std::uint32_t>(q.d[1] & 0xFFu), q.d[0]); break;
    case 0xF: break;
    default: write(reg, q.d[0]); break;
    }
}

bool write_strip(const std::uint8_t *data, std::uint32_t loops) {
    State &s = g_state;
    if ((s.prim & 7u) != 4 || s.count > 2 || g_trace_seq || census::g_on || hwproto::g_on) return false;
    const std::uint32_t kicks = strip_loop(s, data, loops, [] { draw_queue(g_state, 3); });
    g_writes[0x04] += kicks;
    g_writes[0x0C] += loops - kicks;
    return true;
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
            if (hwdraw::g_on) {
                MsgScope m(21);
                hwdraw::vblank(frame_count(), regs);
            }
            movie::vblank();
            record::vblank(frame_count(), regs);
        }
    }
}

std::atomic<std::uint32_t> g_presented{0};
std::uint32_t g_posted_presents = 0;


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
    // The clock is read per 8 GIF packets (hundreds a frame) and around each message of another type (a few a frame): the time since the last read is one type's, and the longest
    // is kept for the speed line (#355). A run of packets counts as one message.
    const auto start = std::chrono::steady_clock::now();
    auto mark = start;
    std::uint32_t packets = 0;  // since `mark`
    const auto lap = [&](std::uint32_t type) {
        const auto now = std::chrono::steady_clock::now();
        const std::uint64_t v = static_cast<std::uint64_t>(std::chrono::duration_cast<std::chrono::nanoseconds>(now - mark).count()) << 8 | type;
        mark = now, packets = 0;
        if (v > g_longest_msg.load(std::memory_order_relaxed)) g_longest_msg.store(v, std::memory_order_relaxed);
    };
    while (queue::render().peek(h, payload)) {
        if (packets == 8 || (packets && h.type != queue::kGif)) lap(queue::kGif);
        if (std::chrono::duration<double, std::milli>(mark - start).count() > budget_ms) return Rendered::busy;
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
            DisplayRegs regs;
            std::memcpy(&regs, payload, sizeof regs);
            if (hwdraw::g_on) hwdraw::vblank(h.arg0, regs);
            movie::vblank();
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
        if (msg_type == queue::kGif) ++packets;
        else lap(msg_type);
        if (presented) {
            g_presented.fetch_add(1);
            queue::notify(g_presented);
            return Rendered::presented;
        }
    }
    if (packets) lap(queue::kGif);
    return Rendered::idle;
}

const char *longest_message(double &ms) {
    const std::uint64_t v = g_longest_msg.exchange(0, std::memory_order_relaxed);
    ms = static_cast<double>(v >> 8) / 1e6;
    return kMsgNames[v & 31u];
}

std::uint64_t primitives_drawn() { return g_primitives; }

void dump_region(const char *spec) {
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

bool g_exit_report_due = false;

void stats() {
    if (const char *spec = std::getenv("PS2_DUMP_VRAM")) dump_region(spec);
    hwmetal::stats();
    if (hwdraw::g_on) {
        // The report commits command buffers: with the render thread running it is that thread's to do (#315), after the emulation thread is done.
        if (queue::active()) g_exit_report_due = true;
        else hwdraw::waits_report();
    }
    const movie::Stats m = movie::stats();
    if (m.copies)
        std::fprintf(stderr,
                     "[gs] movie fields (#154): %llu 1:1 copies, %llu without fresh uploads, %llu recognised, %llu fields shown deinterlaced in %llu read-outs, %llu cancelled\n",
                     static_cast<unsigned long long>(m.copies), static_cast<unsigned long long>(m.stale), static_cast<unsigned long long>(m.snapshots),
                     static_cast<unsigned long long>(m.fields), static_cast<unsigned long long>(m.shown), static_cast<unsigned long long>(m.cancelled));
    print_msg_times();
    std::fprintf(stderr, "[gs] %llu primitives drawn, register writes:", static_cast<unsigned long long>(g_primitives));
    for (int r = 0; r < 128; ++r)
        if (g_writes[r]) std::fprintf(stderr, " %02X:%llu", r, static_cast<unsigned long long>(g_writes[r]));
    std::fprintf(stderr, "\n");
}

}

namespace ps2::gs {

void exit_report() {
    if (!g_exit_report_due) return;
    g_exit_report_due = false;
    hwdraw::waits_report();
}

namespace {

std::atomic<std::uint32_t> g_state_done{0};
std::string g_state_error;

}

void render_state(ps2::state::Stream &s) {
    finish_deferred_download();  // the transfer and the download cache as they stand (#105)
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
    // The compute renderer's copy of GS memory at its scale and its CLUT (removed in #62): saved empty and skipped on load, so the format and states
    // made by the compute renderer still load (GS memory below is complete in them).
    std::vector<std::uint32_t> vram, clut;
    std::uint32_t scale = 1;
    // The hardware renderer's targets hold the newest contents of the pages they drew: written back at 1x first, so the state is GS memory as every renderer writes it (#88).
    if (s.saving() && hwdraw::g_on) hwdraw::save_memory();
    s.bytes(g_memory, kMemorySize);
    if (s.loading() && hwdraw::g_on) hwdraw::memory_loaded(), hwdraw::display_mode((g_smode2 & 3u) == 3u);
    if (s.loading()) movie::reset();
    s.pod(scale);
    s.vec(vram);
    s.vec(clut);
}

void render_extra_state(ps2::state::Stream &s) {
    s.tag("gsextra");
    s.pod(cbp0);
    s.pod(cbp1);
    // Which pages the compute renderer had drawn (removed in #62): kept in the format, unused.
    bool rendered[512] = {};
    s.pod(rendered);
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
