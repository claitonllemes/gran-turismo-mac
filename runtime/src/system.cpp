// Implementation of include/ps2/system.hpp: boot and the run loop, the event scheduler and thread preemption, vblank and frame pacing,
// pad input and scripted input, frame capture and presentation, the render and VU threads, and save / load state.

#include "dmac.hpp"
#include "gs/gif.hpp"
#include "vif.hpp"
#include "vu_micro.hpp"
#include "gs/gs.hpp"
#include "gs/queue.hpp"
#include "hw.hpp"
#include "iop/iop.hpp"
#include "iop/sif.hpp"
#include "iop/sio2.hpp"
#include "iop/spu2.hpp"
#include "ipu/ipu.hpp"
#include "ps2/disc.hpp"
#include "kernel.hpp"
#include "ps2/generated.hpp"
#include "ps2/memory.hpp"
#include "ps2/state.hpp"
#include "ps2/state_request.hpp"
#include "ps2/system.hpp"
#include "ps2/video.hpp"


#include <algorithm>
#include <atomic>
#include <cctype>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <cstdlib>
#include <iterator>
#include <mutex>
#include <stdexcept>

namespace ps2 {

Cpu g_cpu;
Options g_options;
Gameplay g_gameplay;

namespace {

constexpr std::int64_t kMaxSlice = 20000;

struct Event {
    int id;
    std::uint64_t at;
    std::function<void()> action;
};

std::uint64_t g_base = 0;
std::int64_t g_given = 0;
std::vector<Event> g_events;
bool g_halted = false;
std::string g_halt_reason;
std::uint64_t g_frames = 0;
std::uint64_t g_iop_synced = 0;
bool g_state_request = false;
bool g_resumed = false;
std::atomic<int> g_state_operation{0};
std::mutex g_state_mutex;
std::string g_state_path;
void (*g_state_complete)(bool, bool) = nullptr;

std::atomic<std::uint32_t> g_video_options{0};
// Constant-initialised: game hooks register it from static initialisers.
std::atomic<WideQuery> g_wide_query{nullptr};
std::atomic<FillQuery> g_fill_query{nullptr};
std::atomic<void (*)()> g_state_loaded{nullptr};
std::atomic<float> g_window_aspect{0.0f};

void note_window_size(std::uint32_t width, std::uint32_t height) {
    if (width && height) g_window_aspect.store(static_cast<float>(width) / static_cast<float>(height), std::memory_order_relaxed);
}

std::uint64_t next_event_time() {
    std::uint64_t t = UINT64_MAX;
    for (const Event &e : g_events) t = std::min(t, e.at);
    return t;
}

void run_due_events() {
    sync_iop();
    for (;;) {
        const std::uint64_t t = now();
        auto it = std::min_element(g_events.begin(), g_events.end(), [](const Event &a, const Event &b) { return a.at < b.at; });
        if (it == g_events.end() || it->at > t) return;
        auto action = std::move(it->action);
        g_events.erase(it);
        action();
    }
}

void refill(Cpu &c) {
    const std::uint64_t t = now(), next = next_event_time();
    std::int64_t slice = kMaxSlice;
    if (next != UINT64_MAX) slice = std::clamp<std::int64_t>(static_cast<std::int64_t>(next - std::min(next, t)), 1, kMaxSlice);
    set_budget(c, slice);
}

std::uint64_t frame_cycles() { return kEeClock / (g_options.pal ? 50u : 60u); }

void dump_frame() {
    std::vector<std::uint32_t> rgba;
    std::uint32_t w = 0, h = 0;
    if (!gs::display(rgba, w, h)) return;
    char name[512];
    std::snprintf(name, sizeof name, "%s/frame_%05llu.ppm", g_options.frames_dir.c_str(), static_cast<unsigned long long>(g_frames));
    std::FILE *f = std::fopen(name, "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%u %u\n255\n", w, h);
    for (std::uint32_t p : rgba) {
        const std::uint8_t px[3] = {static_cast<std::uint8_t>(p), static_cast<std::uint8_t>(p >> 8), static_cast<std::uint8_t>(p >> 16)};
        std::fwrite(px, 1, 3, f);
    }
    std::fclose(f);
}

// Controller input recording (#146). The host's pad writes (the window's controller and keyboard) normally reach the
// pad at once, whenever the window thread polls. While a recording or a replay runs they are held instead and reach the
// pad at a vblank, so the game reads during a frame exactly the values a line of the file holds:
//
//   <frame> <buttons> <rx><ry><lx><ly> <pressure> <tilt rx> <tilt ry> <tilt lx> <tilt ly>
//
// frame: the vblank that starts the frame; buttons: 4 hex digits, bit 0 Select to bit 15 Square, set = held; the axes
// and the 16 pressure bytes (by button bit): 2 hex digits each; tilts: the host stick in proportion (#135), %.9g.
// Lines starting with '#' are comments. Only the first port is recorded; a replay ignores the host on both ports.
struct PadFrame {
    iop::sio2::Input in;
    float tilt[4] = {};
};

std::atomic<float> g_pad_tilt[2][4];
std::mutex g_host_mutex;
bool g_host_held = false;    // g_host_mutex: host writes go to g_host_pad instead of the pad
bool g_host_ignored = false; // g_host_mutex: a replay runs; the host reaches neither port
PadFrame g_host_pad;         // g_host_mutex: the first port as the host last set it while held
std::FILE *g_record = nullptr;
std::uint64_t g_record_last = 0;
std::vector<PadFrame> g_replay;
std::uint64_t g_replay_first = 0;
bool g_replay_on = false, g_replay_started = false;

void put_pad(int pad, const PadFrame &f) {
    iop::sio2::set_buttons(pad, f.in.buttons);
    for (int a = 0; a < 4; ++a) iop::sio2::set_axis(pad, a, f.in.axes[a]);
    for (int b = 0; b < 16; ++b) iop::sio2::set_pressure(pad, b, f.in.pressure[b]);
    for (int a = 0; a < 4; ++a) g_pad_tilt[pad][a].store(f.tilt[a], std::memory_order_relaxed);
}

// Lets the host reach the pad directly again, with what it last set while held, once neither a recording nor a replay runs.
void release_host() {
    std::lock_guard<std::mutex> lock(g_host_mutex);
    if (g_record || g_replay_on) {
        g_host_ignored = g_replay_on;
        return;
    }
    if (g_host_held) put_pad(0, g_host_pad);
    g_host_held = g_host_ignored = false;
}

void write_record_line() {
    PadFrame f;
    f.in = iop::sio2::input(0);
    for (int a = 0; a < 4; ++a) f.tilt[a] = g_pad_tilt[0][a].load(std::memory_order_relaxed);
    std::fprintf(g_record, "%llu %04x %02x%02x%02x%02x ", static_cast<unsigned long long>(g_frames), f.in.buttons, f.in.axes[0], f.in.axes[1], f.in.axes[2], f.in.axes[3]);
    for (std::uint8_t p : f.in.pressure) std::fprintf(g_record, "%02x", p);
    std::fprintf(g_record, " %.9g %.9g %.9g %.9g\n", static_cast<double>(f.tilt[0]), static_cast<double>(f.tilt[1]), static_cast<double>(f.tilt[2]),
                 static_cast<double>(f.tilt[3]));
}

void stop_recording(const char *why) {
    if (!g_record) return;
    std::fprintf(stderr, "[input] recording stopped at frame %llu: %s\n", static_cast<unsigned long long>(g_record_last), why);
    std::fclose(g_record);
    g_record = nullptr;
    release_host();
}

void apply_presses() {
    // Once the last press is over the pad is left alone, so the web page's live input works after a scripted start.
    std::uint64_t last = 0;
    for (const Press &p : g_options.presses) last = std::max<std::uint64_t>(last, p.frame + p.frames);
    if (!g_options.presses.empty() && g_frames <= last) {
        std::uint16_t mask = 0;
        std::uint8_t stick = 0;
        for (const Press &p : g_options.presses)
            if (g_frames >= p.frame && g_frames < p.frame + p.frames) {
                mask |= p.buttons;
                stick |= p.stick;
            }
        iop::sio2::set_buttons(0, mask);
        iop::sio2::set_axis(0, 2, (stick & 4u) ? 0x00 : (stick & 8u) ? 0xFF : 0x80);
        iop::sio2::set_axis(0, 3, (stick & 1u) ? 0x00 : (stick & 2u) ? 0xFF : 0x80);
    }
    if (!g_options.axis_presses.empty()) {
        // Outside a hold the stick rests; within one it takes the given tilt.
        std::uint8_t axes[4] = {0x80, 0x80, 0x80, 0x80};
        for (const AxisPress &p : g_options.axis_presses)
            if (g_frames >= p.frame && g_frames < p.frame + p.frames) axes[p.axis] = p.value;
        for (int a = 0; a < 4; ++a) {
            iop::sio2::set_axis(0, a, axes[a]);
            g_pad_tilt[0][a].store(std::clamp((axes[a] - 128) / 127.0f, -1.0f, 1.0f), std::memory_order_relaxed);
        }
    }
}

// The pad for the frame this vblank starts: the host's held writes, then --press and --axis, then a replay's line over
// all of them; a recording writes down the result.
void apply_input() {
    if (g_record) {
        if (g_record_last && g_frames != g_record_last + 1) stop_recording("the frame count jumped (a state was loaded)");
        else {
            std::lock_guard<std::mutex> lock(g_host_mutex);
            put_pad(0, g_host_pad);
        }
    }
    apply_presses();
    if (g_replay_on) {
        if (!g_replay_started) {
            g_replay_started = true;
            if (g_frames != g_replay_first)
                std::fprintf(stderr, "[input] replay starts at frame %llu, the run at %llu: lines follow frame numbers\n", static_cast<unsigned long long>(g_replay_first),
                             static_cast<unsigned long long>(g_frames));
        }
        if (g_frames >= g_replay_first && g_frames - g_replay_first < g_replay.size()) {
            put_pad(0, g_replay[g_frames - g_replay_first]);
        } else if (g_frames >= g_replay_first) {
            std::fprintf(stderr, "[input] replay ended at frame %llu\n", static_cast<unsigned long long>(g_frames - 1));
            g_replay_on = false;
            g_replay.clear();
            release_host();
        }
    }
    if (g_record) {
        write_record_line();
        g_record_last = g_frames;
    }
}

void time_frames() {
    static const char *spec = std::getenv("PS2_TIME");
    if (!spec) return;
    static const std::uint64_t from = (spec[0] == '+' ? g_frames : 0) + std::strtoull(spec + (spec[0] == '+'), nullptr, 10);
    static const std::uint64_t count = std::strchr(spec, ',') ? std::strtoull(std::strchr(spec, ',') + 1, nullptr, 10) : 500;
    static std::chrono::steady_clock::time_point start;
    if (g_frames == from) {
        start = std::chrono::steady_clock::now();
    } else if (g_frames == from + count) {
        const double ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
        std::fprintf(stderr, "[time] frames %llu-%llu: %.2f ms per frame\n", static_cast<unsigned long long>(from), static_cast<unsigned long long>(from + count),
                     ms / static_cast<double>(count));
    }
}

void apply_patches(bool boot) {
    for (const Patch &p : g_options.patches) {
        if (boot ? p.place == 1 : p.place == 0) continue;
        switch (p.bytes) {
        case 1: st8(p.address, static_cast<std::uint8_t>(p.value)); break;
        case 2: st16(p.address, static_cast<std::uint16_t>(p.value)); break;
        case 4: st32(p.address, static_cast<std::uint32_t>(p.value)); break;
        default: st64(p.address, p.value); break;
        }
    }
}

void vblank() {
    ++g_frames;
    time_frames();
    apply_input();
    apply_patches(false);
    if (g_options.on_vblank) g_options.on_vblank();
    iop::sio2::flush_cards();
    if (g_options.trace_iop_modules && g_frames % 25 == 0)
        std::fprintf(stderr, "[frame] %llu prims %llu\n", static_cast<unsigned long long>(g_frames), static_cast<unsigned long long>(gs::primitives_drawn()));
    if (!g_options.frames_dir.empty() && g_options.frame_every && g_frames % g_options.frame_every == 0) dump_frame();
    hw::vblank_start();
    iop::vblank(true);
    schedule(hw::kEventVblankEnd + 100, now() + hblank_cycles() * 22u, [] { iop::vblank(false); });
    kernel::on_vblank_start();
    if (g_options.max_frames && g_frames >= g_options.max_frames) halt("frame limit reached");
    if (g_options.save_state_frame && g_frames == g_options.save_state_frame) g_state_request = true;
    schedule(hw::kEventVblank, now() + frame_cycles(), vblank);
}

void idle(Cpu &c) {
    std::uint64_t next = next_event_time();
    if (next == UINT64_MAX && iop::idle()) {
        halt("deadlock: every thread waits and no event is pending");
        return;
    }
    next = std::min(next, now() + kEeClock / 2000);
    g_base = std::max(now(), next);
    g_given = 0;
    c.budget = 0;
    run_due_events();
}

}

void save_context(const Cpu &c, ThreadContext &t) {
    std::memcpy(t.r, c.r, sizeof t.r);
    t.hi = c.hi;
    t.lo = c.lo;
    t.sa = c.sa;
    t.pc = c.pc & ~kUnwind;
    std::memcpy(t.f, c.f, sizeof t.f);
    t.facc = c.facc;
    t.fcr31 = c.fcr31;
}

void load_context(Cpu &c, const ThreadContext &t) {
    std::memcpy(c.r, t.r, sizeof t.r);
    c.hi = t.hi;
    c.lo = t.lo;
    c.sa = t.sa;
    c.pc = t.pc;
    std::memcpy(c.f, t.f, sizeof t.f);
    c.facc = t.facc;
    c.fcr31 = t.fcr31;
}

std::uint64_t now() { return g_base + static_cast<std::uint64_t>(g_given - g_cpu.budget); }

std::uint64_t hblank_cycles() { return frame_cycles() * 2u / (g_options.pal ? 625u : 525u); }

void set_budget(Cpu &c, std::int64_t cycles) {
    g_base = now();
    g_given = cycles;
    c.budget = static_cast<std::int32_t>(cycles);
}

void schedule(int event, std::uint64_t at, std::function<void()> action) {
    g_events.erase(std::remove_if(g_events.begin(), g_events.end(), [&](const Event &e) { return e.id == event; }), g_events.end());
    g_events.push_back({event, at, std::move(action)});
}

std::uint64_t scheduled_at(int event) {
    for (const Event &e : g_events)
        if (e.id == event) return e.at;
    return UINT64_MAX;
}

bool preempt(Cpu &c) {
    run_due_events();
    refill(c);
    return g_halted || g_state_request || g_state_operation.load(std::memory_order_relaxed) || kernel::must_unwind();
}

void halt(const std::string &reason) {
    if (!g_halted) std::fprintf(stderr, "[ee] halted: %s\n", reason.c_str());
    g_halted = true;
    g_halt_reason = reason;
}

bool halted() { return g_halted; }
const std::string &halt_reason() { return g_halt_reason; }

bool request_state_operation(bool loading, const char *path, void (*complete)(bool, bool)) {
    std::lock_guard<std::mutex> lock(g_state_mutex);
    if (g_state_operation.load(std::memory_order_acquire)) return false;
    g_state_path = path;
    g_state_complete = complete;
    g_state_operation.store(loading ? 2 : 1, std::memory_order_release);
    return true;
}

void set_video_options(std::uint32_t options) { g_video_options.store(options, std::memory_order_relaxed); }
std::uint32_t video_options() { return g_video_options.load(std::memory_order_relaxed); }

void set_wide_query(WideQuery query) { g_wide_query.store(query, std::memory_order_relaxed); }

bool picture_wide() {
    if (g_options.widescreen) return true;
    const WideQuery query = g_wide_query.load(std::memory_order_relaxed);
    return query && query();
}

void set_fill_query(FillQuery query) { g_fill_query.store(query, std::memory_order_relaxed); }
void set_state_loaded(void (*loaded)()) { g_state_loaded.store(loaded); }

float picture_aspect() {
    const FillQuery query = g_fill_query.load(std::memory_order_relaxed);
    const float fill = query ? query() : 0.0f;
    if (fill > 0.0f) return fill;
    return picture_wide() ? 16.0f / 9.0f : 4.0f / 3.0f;
}

float window_aspect() { return g_window_aspect.load(std::memory_order_relaxed); }

namespace {

constexpr char kStateMagic[8] = {'P', 'S', '2', 'S', 'T', 'A', 'T', 'E'};
constexpr std::uint32_t kStateVersion = 8;

std::function<void()> event_action(int id, std::uint64_t at) {
    if (id == hw::kEventVblank) return vblank;
    if (id == hw::kEventVblankEnd + 100) return [] { iop::vblank(false); };
    if (id >= hw::kEventCount) return kernel::alarm_action(id - hw::kEventCount);
    return hw::event_action(id, at);
}

std::atomic<std::uint32_t> g_vu_fence{0};

void sync_vu_thread() {
    if (!gs::queue::vu_active()) return;
    const std::uint32_t seen = g_vu_fence.load();
    gs::queue::vu().post(gs::queue::kVuFence, 0, 0, nullptr, 0);
    while (g_vu_fence.load() == seen) gs::queue::wait(g_vu_fence, seen, gs::queue::Why::VuFence);
}

void machine_state(state::Stream &s) {
    char magic[8];
    std::memcpy(magic, kStateMagic, sizeof magic);
    s.bytes(magic, sizeof magic);
    std::uint32_t version = kStateVersion;
    s.pod(version);
    if (std::memcmp(magic, kStateMagic, sizeof magic) != 0) throw std::runtime_error("not a state file");
    if (version != kStateVersion && !(s.loading() && version >= 2 && version < kStateVersion)) throw std::runtime_error("state file from another version");
    s.set_version(version);
    s.tag("ee");
    s.pod(g_cpu);
    s.bytes(g_ram, kRamSize);
    s.bytes(g_spr, kScratchpadSize);
    s.pod(g_base);
    s.pod(g_given);
    s.pod(g_frames);
    s.pod(g_iop_synced);
    s.pod(g_options.pal);
    s.vec(g_events, [&s](Event &e) {
        s.pod(e.id);
        s.pod(e.at);
        if (s.loading()) e.action = event_action(e.id, e.at);
    });
    kernel::state(s);
    hw::state(s);
    dmac::state(s);
    sync_vu_thread();
    vif::state(s);
    vu::state(s);
    ipu::state(s);
    gs::state(s);
    gif::state(s);
    iop::state(s);
    sif::state(s);
    s.tag("end");
}

}

bool save_state(const std::string &path) {
    try {
        state::Writer w;
        machine_state(w);
        std::ofstream out(path, std::ios::binary);
        out.write(reinterpret_cast<const char *>(w.out.data()), static_cast<std::streamsize>(w.out.size()));
        if (!out) throw std::runtime_error("cannot write " + path);
        std::fprintf(stderr, "[state] saved frame %llu to %s (%zu KB)\n", static_cast<unsigned long long>(g_frames), path.c_str(), w.out.size() >> 10);
        return true;
    } catch (const std::exception &e) {
        std::fprintf(stderr, "[state] cannot save: %s\n", e.what());
        return false;
    }
}

namespace {
constexpr std::uint64_t kRaceFrames = 30;  // the race HUD pauses about 23 frames at a race start (#136)
std::atomic<std::uint64_t> g_race_until{0};
}

bool load_state(const std::uint8_t *data, std::size_t size) {
    try {
        state::Reader r(data, size);
        machine_state(r);
        g_resumed = true;
        // The frame count is the state's now: a race that showed later than it would show until the count got there again.
        g_race_until.store(0, std::memory_order_relaxed);
        std::fprintf(stderr, "[state] loaded frame %llu\n", static_cast<unsigned long long>(g_frames));
        if (const auto loaded = g_state_loaded.load()) loaded();
        return true;
    } catch (const std::exception &e) {
        std::fprintf(stderr, "[state] cannot load: %s\n", e.what());
        return false;
    }
}

bool load_state(const std::string &path) {
    std::ifstream in(path, std::ios::binary);
    if (!in) {
        std::fprintf(stderr, "[state] cannot open %s\n", path.c_str());
        return false;
    }
    const std::vector<std::uint8_t> data{std::istreambuf_iterator<char>(in), {}};
    return load_state(data.data(), data.size());
}

std::uint64_t frame_count() { return g_frames; }

void note_race() { g_race_until.store(g_frames + kRaceFrames, std::memory_order_relaxed); }
bool race_shows() {
    const std::uint64_t until = g_race_until.load(std::memory_order_relaxed);
    return until != 0 && frame_count() <= until;
}
void set_frame_count(std::uint64_t frame) { g_frames = frame; }

bool load_elf(const std::string &path, std::uint32_t &entry) {
    std::ifstream file(path, std::ios::binary);
    if (!file) return false;
    const std::vector<std::uint8_t> data{std::istreambuf_iterator<char>(file), {}};
    if (data.size() < 52 || std::memcmp(data.data(),
                                        "\x7f"
                                        "ELF",
                                        4) != 0)
        return false;
    const auto u32 = [&](std::size_t o) {
        std::uint32_t v;
        std::memcpy(&v, data.data() + o, 4);
        return v;
    };
    const auto u16 = [&](std::size_t o) {
        std::uint16_t v;
        std::memcpy(&v, data.data() + o, 2);
        return v;
    };
    entry = u32(24);
    const std::uint32_t phoff = u32(28);
    for (std::uint32_t i = 0; i < u16(44); ++i) {
        const std::size_t ph = phoff + i * u16(42);
        if (u32(ph) != 1) continue;
        const std::uint32_t offset = u32(ph + 4), filesz = u32(ph + 16), memsz = u32(ph + 20);
        if (offset + filesz > data.size() || filesz > memsz) return false;
        if (const std::uint32_t at = u32(ph + 8); (at >> 14) == (kScratchpadBase >> 14)) {
            const std::uint32_t start = at & (kScratchpadSize - 1);
            if (start + memsz > kScratchpadSize) return false;
            std::memcpy(g_spr + start, data.data() + offset, filesz);
            std::memset(g_spr + start + filesz, 0, memsz - filesz);
            continue;
        }
        const std::uint32_t vaddr = physical(u32(ph + 8));
        if (vaddr + memsz > kRamSize) return false;
        std::memcpy(g_ram + vaddr, data.data() + offset, filesz);
        watch_span(vaddr, filesz, "boot:load_exec");
        std::memset(g_ram + vaddr + filesz, 0, memsz - filesz);
    }
    return true;
}

void sync_iop() {
    const std::uint64_t t = now();
    if (t > g_iop_synced) {
        iop::run(t - g_iop_synced);
        g_iop_synced = t;
    }
    sif::pump();
}

void request_iop_sync() {
    if (g_cpu.budget > 64) set_budget(g_cpu, 64);
}

void boot(std::uint32_t entry, const std::vector<std::string> &args) {
    init_watch();
    hw::reset();
    kernel::reset();
    if (!g_options.disc_path.empty() && !disc::open(g_options.disc_path)) std::fprintf(stderr, "[ee] cannot open disc image %s\n", g_options.disc_path.c_str());
    iop::set_trace(g_options.trace_iop_modules, g_options.trace_iop_hle);
    iop::reset();
    std::vector<std::string> guest_args = args;
    if (!guest_args.empty() && guest_args[0].find(':') == std::string::npos) {
        std::string name = guest_args[0].substr(guest_args[0].find_last_of("/\\") + 1);
        for (char &ch : name) ch = static_cast<char>(std::toupper(static_cast<unsigned char>(ch)));
        guest_args[0] = "cdrom0:\\" + name + ";1";
    }
    std::uint32_t argv = 0x00000800u, payload = argv + 4u * static_cast<std::uint32_t>(guest_args.size() + 1);
    for (std::size_t i = 0; i < guest_args.size(); ++i) {
        store<std::uint32_t>(g_ram + argv + 4 * i, payload);
        std::memcpy(g_ram + payload, guest_args[i].c_str(), guest_args[i].size() + 1);
        payload += static_cast<std::uint32_t>(guest_args[i].size() + 1);
    }
    store<std::uint32_t>(g_ram + argv + 4 * guest_args.size(), 0);
    kernel::start_main_thread(entry, 0, static_cast<std::uint32_t>(guest_args.size()), argv);
    apply_patches(true);
    schedule(hw::kEventVblank, frame_cycles(), vblank);
}

int run() {
    Cpu &c = g_cpu;
    if (!g_resumed) set_budget(c, kMaxSlice);
    while (!g_halted) {
        if (const int operation = g_state_operation.load(std::memory_order_acquire)) {
            // Request fields stay immutable until completion; never serialize
            // from the window thread while the emulated CPUs are running.
            const bool loading = operation == 2;
            const bool success = loading ? load_state(g_state_path) : save_state(g_state_path);
            const auto complete = g_state_complete;
            g_state_operation.store(0, std::memory_order_release);
            if (complete) complete(loading, success);
            // A malformed state may have partially replaced machine memory.
            if (loading && !success) halt("Quick load failed. Reload the player to continue safely.");
            if (g_halted) break;
        }
        if (g_state_request) {
            g_state_request = false;
            save_state(g_options.save_state_path);
        }
        c.pc &= ~kUnwind;
        run_due_events();
        kernel::service(c);
        if (g_halted) break;
        if (c.pc == kIdle) {
            idle(c);
            continue;
        }
        if (c.budget <= 0) refill(c);
        dispatch(c, 0, 0);
    }
    iop::sio2::flush_cards(true); // a save made just before quitting (within 50 vblanks) would be lost otherwise
    kernel::dump();
    iop::dump();
    sif::dump();
    if (const char *peek = std::getenv("PS2_PEEK")) {
        std::uint32_t at = 0, len = 0;
        if (std::sscanf(peek, "%x,%x", &at, &len) == 2)
            for (std::uint32_t i = 0; i < len; i += 16) {
                std::fprintf(stderr, "[peek] %08X:", at + i);
                for (std::uint32_t j = 0; j < 16 && i + j < len; j += 4) std::fprintf(stderr, " %08X", ld32(at + i + j));
                std::fprintf(stderr, "\n");
            }
    }
    if (const char *path = std::getenv("PS2_DUMP")) {
        if (std::FILE *f = std::fopen(path, "wb")) {
            std::fwrite(g_ram, 1, kRamSize, f);
            std::fwrite(iop::ram_ptr(0), 1, iop::kRamSize, f);
            std::fwrite(iop::spu2::ram(), 2, 1u << 20, f);
            std::fclose(f);
        }
    }
    gs::stats();
    ipu::stats();
    if (const char *path = std::getenv("PS2_DUMP_AUDIO")) iop::spu2::dump_audio(path);
    if (std::getenv("PS2_TRACE_SPU2")) iop::spu2::dump_voices();
    dmac::stats();
    gif::stats();
    vif::stats();
    std::fprintf(stderr, "[ee] stopped after %llu frames, %llu cycles: %s\n", static_cast<unsigned long long>(g_frames), static_cast<unsigned long long>(now()),
                 g_halt_reason.c_str());
    return 0;
}

bool display_frame(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) { return gs::display(rgba, width, height); }
bool attach_window(const WindowTarget &t) {
    note_window_size(t.width, t.height);
    return gs::attach_window(t.layer, t.width, t.height);
}
void resize_window(std::uint32_t width, std::uint32_t height) {
    note_window_size(width, height);
    gs::resize_window(width, height);
}
bool present_frame() { return gs::present(); }
void set_overlay(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height) { gs::set_overlay(rgba, width, height); }
bool graphics_cached() { return gs::graphics_cached(); }
void start_graphics() { gs::start_graphics(); }
void init_graphics() { gs::init(); }
void start_render_thread() { gs::start_thread(); }
void start_vu_thread() { gs::queue::vu().start(32u << 20); }

std::atomic<double> g_vu_idle_ms{0.0};

double vu_thread_idle_ms() { return g_vu_idle_ms.load(); }
double thread_waited_ms(int role) { return gs::queue::waited_ms(static_cast<gs::queue::Role>(role)); }

EmulationWaits emulation_waits() {
    using gs::queue::Why;
    EmulationWaits w;
    w.ring_ms = gs::queue::emulation_waited_ms(Why::Ring);
    w.present_ms = gs::queue::emulation_waited_ms(Why::Present);
    w.vu_fence_ms = gs::queue::emulation_waited_ms(Why::VuFence);
    w.download_ms = gs::queue::emulation_waited_ms(Why::Download);
    w.state_ms = gs::queue::emulation_waited_ms(Why::State);
    gs::download_counts(w.download_misses, w.download_hits, w.readbacks);
    return w;
}
std::uint64_t vu1_interpreted_calls() { return vu::interpreted_calls(); }

void run_vu_thread() {
    gs::queue::role() = gs::queue::Role::Vu;
    gs::queue::Ring &in = gs::queue::vu();
    for (;;) {
        gs::queue::Header h;
        const std::uint8_t *payload = nullptr;
        while (in.peek(h, payload)) {
            switch (h.type) {
            case gs::queue::kVif1: vif::transfer(1, payload, h.arg0); break;
            case gs::queue::kVif1Write: vif::write(1, h.arg0, h.arg1); break;
            case gs::queue::kGif: gif::transfer(static_cast<int>(h.arg0), payload, h.arg1); break;
            case gs::queue::kPath3Idle: gif::vif1_idle(); break;
            case gs::queue::kGifReset:
                gif::drop_held();
                gs::queue::render().post(gs::queue::kGifReset, h.arg0, h.arg1, payload, h.bytes);
                break;
            case gs::queue::kVuReset:
                vif::reset_vu_side();
                vu::reset();
                break;
            case gs::queue::kVuFence:
                g_vu_fence.fetch_add(1);
                gs::queue::notify(g_vu_fence);
                break;
            default: gs::queue::render().post(static_cast<gs::queue::Type>(h.type), h.arg0, h.arg1, payload, h.bytes); break;
            }
            in.pop(h);
        }
        const auto start = std::chrono::steady_clock::now();
        in.wait_for_work(50);
        g_vu_idle_ms.store(g_vu_idle_ms.load() + std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count());
    }
}
void post_present() { gs::post_present(); }

Rendered render_pending(bool surface, const std::function<void(const std::uint32_t *, std::uint32_t, std::uint32_t)> &copy, const std::function<void()> &before_present,
                        double budget_ms) {
    static std::vector<std::uint32_t> frame;
    return gs::render_pending(
        [&](const gs::DisplayRegs &regs) {
            if (before_present) before_present();
            if (surface) {
                gs::present(regs);
                if (!copy) return;
            }
            std::uint32_t width = 0, height = 0;
            if (copy && gs::copy_frame(regs, frame, width, height)) copy(frame.data(), width, height);
        },
        budget_ms);
}

void wait_render_work(int timeout_ms) { gs::queue::render().wait_for_work(timeout_ms); }
void wake_render_thread() { gs::queue::render().wake(); }
void exit_report() { gs::exit_report(); }
bool copy_frame(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) { return gs::copy_frame(rgba, width, height); }

bool parse_press(const std::string &spec, Press &press) {
    static const char *const kNames[16] = {"select", "l3", "r3", "start", "up", "right", "down", "left", "l2", "r2", "l1", "r1", "triangle", "circle", "cross", "square"};
    const auto colon = spec.find(':');
    if (colon == std::string::npos) return false;
    press.frame = std::strtoull(spec.c_str(), nullptr, 10);
    std::string rest = spec.substr(colon + 1);
    press.frames = 6;
    const auto second = rest.find(':');
    if (second != std::string::npos) {
        press.frames = static_cast<std::uint32_t>(std::strtoul(rest.c_str() + second + 1, nullptr, 10));
        rest = rest.substr(0, second);
    }
    press.buttons = 0;
    press.stick = 0;
    static const char *const kStick[4] = {"lup", "ldown", "lleft", "lright"};
    std::size_t start = 0;
    while (start <= rest.size()) {
        const auto plus = rest.find('+', start);
        const std::string name = rest.substr(start, plus == std::string::npos ? std::string::npos : plus - start);
        int bit = -1;
        for (int i = 0; i < 16; ++i)
            if (name == kNames[i]) bit = i;
        int axis = -1;
        for (int i = 0; i < 4; ++i)
            if (name == kStick[i]) axis = i;
        if (bit < 0 && axis < 0) return false;
        if (bit >= 0) press.buttons |= static_cast<std::uint16_t>(1u << bit);
        else press.stick |= static_cast<std::uint8_t>(1u << axis);
        if (plus == std::string::npos) break;
        start = plus + 1;
    }
    return true;
}

bool load_patches(const std::string &path) {
    std::FILE *f = std::fopen(path.c_str(), "r");
    if (!f) return false;
    unsigned place = 0, bytes = 0;
    unsigned long address = 0;
    unsigned long long value = 0;
    while (std::fscanf(f, "%u %lx %u %llx", &place, &address, &bytes, &value) == 4)
        g_options.patches.push_back({static_cast<std::uint8_t>(place), static_cast<std::uint8_t>(bytes), static_cast<std::uint32_t>(address), value});
    std::fclose(f);
    return true;
}

bool parse_axis(const std::string &spec, AxisPress &press) {
    static const char *const kNames[4] = {"rx", "ry", "lx", "ly"};
    std::size_t at = 0;
    const auto field = [&](std::string &out) {
        const auto colon = spec.find(':', at);
        if (colon == std::string::npos) return false;
        out = spec.substr(at, colon - at);
        at = colon + 1;
        return true;
    };
    std::string frame, axis, value;
    if (!field(frame) || !field(axis)) return false;
    const auto tail = spec.find(':', at);
    value = spec.substr(at, tail == std::string::npos ? std::string::npos : tail - at);
    press.frame = std::strtoull(frame.c_str(), nullptr, 10);
    press.axis = -1;
    for (int i = 0; i < 4; ++i)
        if (axis == kNames[i]) press.axis = i;
    if (press.axis < 0) return false;
    press.value = static_cast<std::uint8_t>(std::strtoul(value.c_str(), nullptr, 0));
    press.frames = 6;
    if (tail != std::string::npos) press.frames = static_cast<std::uint32_t>(std::strtoul(spec.c_str() + tail + 1, nullptr, 10));
    return press.frame || press.frames;
}

double gpu_busy_ms() { return gs::gpu_busy_ms(); }

RenderProfile render_profile() {
    const gs::RenderProfile p = gs::render_profile();
    RenderProfile r{p.on,       p.gif,    p.vblank,      p.present,      p.download,        p.before,   p.after,   p.transfer, p.clut,       p.cb_n,   p.cb_queue,
                    p.cb_sched, p.cb_run, p.cb_callback, p.cb_queue_max, p.cb_callback_max, p.alloc_mb, p.targets, p.textures, p.texture_mb, p.gpu_gs, p.gpu_window};
    std::copy(std::begin(p.wait_ms), std::end(p.wait_ms), r.wait_ms);
    std::copy(std::begin(p.wait_n), std::end(p.wait_n), r.wait_n);
    r.long_msg_ms = p.long_msg_ms, r.long_msg = p.long_msg;
    return r;
}

DisplayClock display_clock() {
    const gs::DisplayClock c = gs::display_clock();
    return {c.ticks, c.hz};
}

bool wait_display_tick(std::uint64_t after, int timeout_ms) { return gs::wait_display_tick(after, timeout_ms); }

PresentPacing present_pacing() {
    const gs::PresentPacing p = gs::present_pacing();
    PresentPacing out;
    out.ticks = p.ticks, out.repeats = p.repeats, out.dropped = p.dropped, out.skipped = p.skipped, out.system_dropped = p.system_dropped;
    static_assert(sizeof out.histogram == sizeof p.histogram, "pacing histogram sizes differ");
    std::memcpy(out.histogram, p.histogram, sizeof out.histogram);
    return out;
}


std::uint64_t frames_run() { return g_frames; }
std::uint64_t primitives_drawn() { return gs::primitives_drawn(); }
// The host's pad writes, from any thread (#146). While held, the first port's go to g_host_pad: a recording puts them on
// the pad at the next vblank, a replay keeps them for when it ends. During a replay the second port's are dropped.
void set_pad_buttons(std::uint16_t pressed, int pad) {
    std::lock_guard<std::mutex> lock(g_host_mutex);
    if (g_host_held && pad == 0) g_host_pad.in.buttons = pressed;
    else if (!g_host_ignored) iop::sio2::set_buttons(pad, pressed);
}
std::uint16_t pad_buttons(int pad) { return iop::sio2::buttons(pad); }
void set_pad_axis(int axis, std::uint8_t value, int pad) {
    std::lock_guard<std::mutex> lock(g_host_mutex);
    if (g_host_held && pad == 0) {
        if (axis >= 0 && axis < 4) g_host_pad.in.axes[axis] = value;
    } else if (!g_host_ignored) {
        iop::sio2::set_axis(pad, axis, value);
    }
}
void set_pad_tilt(int axis, float tilt, int pad) {
    if (pad < 0 || pad >= 2 || axis < 0 || axis >= 4) return;
    std::lock_guard<std::mutex> lock(g_host_mutex);
    if (g_host_held && pad == 0) g_host_pad.tilt[axis] = tilt;
    else if (!g_host_ignored) g_pad_tilt[pad][axis].store(tilt, std::memory_order_relaxed);
}
float pad_tilt(int axis, int pad) { return pad >= 0 && pad < 2 && axis >= 0 && axis < 4 ? g_pad_tilt[pad][axis].load(std::memory_order_relaxed) : 0.0f; }
void set_pad_pressure(int button, std::uint8_t value, int pad) {
    std::lock_guard<std::mutex> lock(g_host_mutex);
    if (g_host_held && pad == 0) {
        if (button >= 0 && button < 16) g_host_pad.in.pressure[button] = value;
    } else if (!g_host_ignored) {
        iop::sio2::set_pressure(pad, button, value);
    }
}

bool record_input(const std::string &path) {
    if (g_record) return false;
    g_record = std::fopen(path.c_str(), "w");
    if (!g_record) {
        std::fprintf(stderr, "[input] cannot write %s\n", path.c_str());
        return false;
    }
    std::fprintf(g_record, "# gt4-input 1: frame buttons rx.ry.lx.ly pressure[16] tilt-rx tilt-ry tilt-lx tilt-ly (#146)\n");
    g_record_last = 0;
    std::lock_guard<std::mutex> lock(g_host_mutex);
    if (!g_host_held) {
        g_host_pad = PadFrame{};
        std::fill(std::begin(g_host_pad.in.pressure), std::end(g_host_pad.in.pressure), std::uint8_t{0xFF});
    }
    g_host_held = true;
    return true;
}

bool play_input(const std::string &path) {
    std::FILE *f = std::fopen(path.c_str(), "r");
    if (!f) {
        std::fprintf(stderr, "[input] cannot read %s\n", path.c_str());
        return false;
    }
    g_replay.clear();
    char line[256];
    std::uint64_t expect = 0;
    bool ok = true;
    while (ok && std::fgets(line, sizeof line, f)) {
        if (line[0] == '#' || line[0] == '\n') continue;
        unsigned long long frame = 0;
        unsigned buttons = 0, axes = 0;
        char pressure[33] = {};
        float tilt[4] = {};
        if (std::sscanf(line, "%llu %x %x %32s %g %g %g %g", &frame, &buttons, &axes, pressure, &tilt[0], &tilt[1], &tilt[2], &tilt[3]) != 8 || std::strlen(pressure) != 32 ||
            (expect && frame != expect)) {
            std::fprintf(stderr, "[input] %s: bad or out-of-sequence line at frame %llu\n", path.c_str(), frame);
            ok = false;
            break;
        }
        if (!expect) g_replay_first = frame;
        expect = frame + 1;
        PadFrame p;
        p.in.buttons = static_cast<std::uint16_t>(buttons);
        for (int a = 0; a < 4; ++a) p.in.axes[a] = static_cast<std::uint8_t>(axes >> (24 - 8 * a));
        for (int b = 0; b < 16; ++b) {
            const char byte[3] = {pressure[2 * b], pressure[2 * b + 1], 0};
            p.in.pressure[b] = static_cast<std::uint8_t>(std::strtoul(byte, nullptr, 16));
        }
        std::copy(std::begin(tilt), std::end(tilt), p.tilt);
        g_replay.push_back(p);
    }
    std::fclose(f);
    if (!ok || g_replay.empty()) {
        if (ok) std::fprintf(stderr, "[input] %s holds no frames\n", path.c_str());
        g_replay.clear();
        return false;
    }
    std::fprintf(stderr, "[input] replaying %zu frames from frame %llu\n", g_replay.size(), static_cast<unsigned long long>(g_replay_first));
    g_replay_on = true;
    g_replay_started = false;
    std::lock_guard<std::mutex> lock(g_host_mutex);
    if (!g_host_held) {
        g_host_pad = PadFrame{};
        std::fill(std::begin(g_host_pad.in.pressure), std::end(g_host_pad.in.pressure), std::uint8_t{0xFF});
    }
    g_host_held = g_host_ignored = true;
    return true;
}

void set_pad_connected(int pad, bool connected) { iop::sio2::set_connected(pad, connected); }
std::uint16_t pad_rumble(int pad) { return iop::sio2::rumble(pad); }
void set_audio_sink(std::function<void(const std::int16_t *, std::size_t)> sink) { iop::spu2::set_sink(std::move(sink)); }

}
