#pragma once

// The GS's interface to the rest of the runtime: GS memory and its pixel addressing, register writes from the GIF and the EE
// (write, write_packed, privileged registers), image transfers both ways, vblank, the display registers and their read-out
// (present, display, copy_frame), the render thread and its profile, and save states. Implemented in gs.cpp, transfer.cpp,
// display.cpp and capture.cpp; what those share privately is in gs_state.hpp.

#include "ps2/cpu.hpp"
#include "ps2/system.hpp"

#include <cstdint>
#include <functional>
#include <vector>

namespace ps2::state {
class Stream;
}

namespace ps2::gs {

inline constexpr std::uint32_t kMemorySize = 4u << 20;

enum Psm : std::uint32_t {
    PSMCT32 = 0x00,
    PSMCT24 = 0x01,
    PSMCT16 = 0x02,
    PSMCT16S = 0x0A,
    PSMT8 = 0x13,
    PSMT4 = 0x14,
    PSMT8H = 0x1B,
    PSMT4HL = 0x24,
    PSMT4HH = 0x2C,
    PSMZ32 = 0x30,
    PSMZ24 = 0x31,
    PSMZ16 = 0x32,
    PSMZ16S = 0x3A,
};

struct Vertex {
    std::uint32_t x, y, z;
    std::uint8_t r, g, b, a;
    float q, s, t;
    std::uint32_t u, v;
    std::uint8_t f;
};

struct Context {
    std::uint64_t tex0, clamp, tex1, tex2, xyoffset, miptbp1, miptbp2, scissor, alpha, test, fba, frame, zbuf;
};

struct State {
    std::uint64_t prim, prmode, prmodecont, rgbaq, st, uv, fog, texclut, scanmsk, texa, fogcol, dimx, dthe, colclamp, pabe;
    std::uint64_t bitbltbuf, trxpos, trxreg, trxdir;
    Context ctx[2];
    float q;
    Vertex queue[3];
    int count;
    std::uint32_t clut[512];
};

extern State g_state;
extern std::uint32_t g_setup_generation;
std::uint8_t *memory();

void init();
void state(ps2::state::Stream &s);
void reset();
void write(std::uint32_t reg, std::uint64_t value);
void signal(std::uint32_t reg, std::uint64_t value);
void note_transfer(std::uint32_t reg, std::uint64_t value);
void write_packed(std::uint32_t reg, const Reg128 &q);
// Whole ST / RGBAQ / XYZF2 loops of a PACKED tag at once (#360, strip_loop.hpp). False, with nothing done, when they are not a triangle strip or a trace or census wants each write.
bool write_strip(const std::uint8_t *data, std::uint32_t loops);
void write_image(const std::uint8_t *data, std::uint32_t qwords);
void read_image(std::uint8_t *data, std::uint32_t qwords);
// GS->host downloads the emulation thread made through queue: misses waited for the render thread, hits came from the cache.
void download_counts(std::uint64_t &misses, std::uint64_t &hits, std::uint64_t &readbacks);
void render_read_image(std::uint8_t *data, std::uint32_t qwords);
void render_reset();
// A reset through CSR, on the thread that runs the GS.
void soft_reset();
// The GS state that drawing depends on (registers, local memory, CLUT, the GPU's copy at its
// scale), on the thread that runs the GS. Save states and GS captures (#66) keep it.
void render_state(ps2::state::Stream &s);
// What GS captures keep beyond render_state (save states do not): the CLD 4/5 base pointers and
// which pages the GPU has drawn to. After render_state, whose load resets the latter.
void render_extra_state(ps2::state::Stream &s);

std::uint64_t read_privileged(std::uint32_t address);
void write_privileged(std::uint32_t address, std::uint64_t value);
void vblank(bool start);
bool interlaced_odd_field();

std::uint32_t address32(std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y);
// The bytes of GS memory pixel (x, y) of a buffer in `psm` occupies: `bytes` bytes from `a` (wrap it to the memory's size), `bits` the bits it uses in them (byte i in bits 8i..8i+7).
void pixel_bits(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t &a, std::uint32_t &bytes, std::uint32_t &bits);
std::uint32_t read_pixel(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y);
void write_pixel(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y, std::uint32_t value);
// The 16 or 256 colours of a storage-mode-0 CLUT block, as read_pixel gives them one by one; false when the format is not covered (#323).
bool read_clut_block(std::uint32_t cpsm, std::uint32_t cbp, bool eight, std::uint32_t *out);

struct DisplayRegs {
    std::uint64_t pmode, smode2, dispfb[2], display[2];
};
DisplayRegs display_regs();
// What the PCRTC reads out for the picture (the read circuit's DISPFB and DISPLAY): a width x height rectangle at (dbx, dby) of the frame buffer at block bp. `halved`
// (interlaced field mode, SMODE2 INT and FFMD) shows each buffer line twice. False when no circuit is on or the size is out of range.
struct DisplaySource {
    std::uint32_t bp = 0, bw = 0, psm = 0, dbx = 0, dby = 0, width = 0, height = 0;
    bool halved = false;
};
bool display_source(const DisplayRegs &regs, DisplaySource &out);
// The runner's in-game menu, drawn over the picture (RGBA, straight alpha); null or a zero size removes it.
void set_overlay(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height);
// #225: whether the draw path's pipelines are in the binary archive on disk, and the draw path's start, which the first primitive otherwise does on the render
// thread. Compiling every ubershader takes minutes on a cold archive, so the runner starts it on a thread of its own and keeps the window alive meanwhile.
bool graphics_cached();
void start_graphics();

bool display(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height);
bool display(const DisplayRegs &regs, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height);
// Frame for hosts that draw it themselves, with interlaced fields blended like present(); may lag a frame.
bool copy_frame(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height);
bool copy_frame(const DisplayRegs &regs, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height);
bool attach_window(void *layer, std::uint32_t width, std::uint32_t height);
void resize_window(std::uint32_t width, std::uint32_t height);
bool present();
bool present(const DisplayRegs &regs);
void start_thread();
void post_present();
Rendered render_pending(const std::function<void(const DisplayRegs &)> &on_present, double budget_ms);
double gpu_busy_ms();
// How the window was fed (#61), running totals. `histogram[n]` counts the frames the system presented n ms after the previous one (the last
// bucket is 63 ms and over); `repeats` are display ticks that had no new picture, `dropped` pictures replaced before a tick showed them,
// `skipped` ticks with no window pass free, `system_dropped` drawables the system never showed. All zero without the Metal backend.
constexpr int kPresentPacingBuckets = 64;
struct PresentPacing {
    std::uint64_t ticks = 0, repeats = 0, dropped = 0, skipped = 0, system_dropped = 0;
    std::uint32_t histogram[kPresentPacingBuckets] = {};
};
PresentPacing present_pacing();
// The display link as a clock for the game (#61): ticks so far and their rate in Hz (0 while the window gets none, or without the hardware renderer), and a wait for a tick
// after the given count (false on timeout).
struct DisplayClock {
    std::uint64_t ticks = 0;
    double hz = 0.0;
};
DisplayClock display_clock();
bool wait_display_tick(std::uint64_t after, int timeout_ms);
// PS2_HW_WAITS=1 only (all zero otherwise): running totals, in ms, of where the render thread's time goes, for the speed line. `gif` is the whole of the GS
// packets (before, after, transfer and clut are inside it; so are the waits on the GPU).
struct RenderProfile {
    bool on = false;
    double gif = 0, vblank = 0, present = 0, download = 0, before = 0, after = 0, transfer = 0, clut = 0;
    // Always on, hardware renderer only (#339): the frame command buffers' time split into the wait to start (queue), driver to GPU start (sched), GPU run and the late
    // completion handler (callback), running totals in ms over cb_n buffers; the two maxima are those since the last call; the state that could pile up.
    std::uint64_t cb_n = 0;
    double cb_queue = 0, cb_sched = 0, cb_run = 0, cb_callback = 0, cb_queue_max = 0, cb_callback_max = 0, alloc_mb = 0;
    std::uint32_t targets = 0, textures = 0;  // `textures`, `texture_mb`: the texture cache (#366)
    double texture_mb = 0;
    // Always on (#355), running totals: the GPU's own time in the GS work and in the window side (ms), and the render thread's waits on the GPU that blocked, by class
    // (write-back, settle, download, semaphore: meters::Wait). Then the render thread's longest message since the last call, and its type.
    double gpu_gs = 0, gpu_window = 0, wait_ms[4] = {};
    std::uint64_t wait_n[4] = {};
    double long_msg_ms = 0;
    const char *long_msg = "";
};
RenderProfile render_profile();
// The render thread's longest message since the last call, in ms (a run of up to 8 GIF packets counts as one), and its type.
const char *longest_message(double &ms);
std::uint64_t primitives_drawn();
void stats();
// The part of stats() that records GPU work (the waits report commits what is recorded): when the render thread is running, stats() leaves it to be called on that thread once the emulation has ended (#315).
void exit_report();

}
