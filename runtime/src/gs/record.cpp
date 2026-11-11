#include "record.hpp"

#include "census.hpp"
#include "gif.hpp"
#include "gpu/gpu.hpp"
#include "hw/draw.hpp"
#include "hw/metal.hpp"
#include "hw/proto.hpp"

#include "../hw.hpp"

#include "ps2/gs_replay.hpp"
#include "ps2/state.hpp"
#include "ps2/system.hpp"

#include <chrono>
#include <map>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <string>
#include <vector>

namespace ps2::gs::record {

namespace {

// A capture file: the magic, the frame it starts at with what the display shows (Video), the GS
// state (gs::render_state, then gif::render_state), then messages, each a Header and its payload.
constexpr char kMagic[8] = {'G', 'S', 'C', 'A', 'P', '0', '0', '1'};
// The save-state version the GS section is written with (system.cpp's kStateVersion).
constexpr std::uint32_t kStateVersion = 6;

struct Header {
    std::uint32_t type, bytes, arg0, arg1;
};

// What the display shows: the GS display registers, and the video mode of the last SetGsCrt,
// which sets how many lines a frame has (480p doubles them).
struct Video {
    DisplayRegs regs;
    std::uint32_t crt_mode, pal;
};

struct VblankPayload {
    std::uint64_t frame;
    Video video;
};

Video video_of(const DisplayRegs &regs) { return Video{regs, hw::gs_crt_mode(), ps2::g_options.pal ? 1u : 0u}; }

void show(const Video &v) {
    if (hw::gs_crt_mode() != v.crt_mode) hw::gs_set_crt(v.crt_mode == 0x50u ? 0u : 1u, v.crt_mode, 1u);
    ps2::g_options.pal = v.pal != 0;
}

std::uint64_t g_from = 0, g_frames = 1;
std::string g_path;
bool g_parsed = false, g_done = false;

bool armed() {
    if (!g_parsed) {
        g_parsed = true;
        const char *spec = std::getenv("PS2_GS_RECORD");
        const char *comma = spec ? std::strchr(spec, ',') : nullptr;
        if (!comma) {
            g_done = true;
            return false;
        }
        g_from = std::strtoull(spec, nullptr, 10);
        const char *second = std::strchr(comma + 1, ',');
        g_path.assign(comma + 1, second ? static_cast<std::size_t>(second - comma - 1) : std::strlen(comma + 1));
        if (second) g_frames = std::max<std::uint64_t>(1, std::strtoull(second + 1, nullptr, 10));
    }
    return !g_done;
}

void start(std::uint64_t frame, const DisplayRegs &regs) {
    ps2::state::Writer state;
    state.set_version(kStateVersion);
    render_state(state);
    gif::render_state(state);
    render_extra_state(state);
    std::FILE *f = std::fopen(g_path.c_str(), "wb");
    if (!f) {
        std::fprintf(stderr, "[record] cannot write %s\n", g_path.c_str());
        g_done = true;
        return;
    }
    const std::uint64_t size = state.out.size();
    const Video video = video_of(regs);
    std::fwrite(kMagic, 1, sizeof kMagic, f);
    std::fwrite(&frame, sizeof frame, 1, f);
    std::fwrite(&video, sizeof video, 1, f);
    std::fwrite(&size, sizeof size, 1, f);
    std::fwrite(state.out.data(), 1, state.out.size(), f);
    g_out = f;
}

// Sums PS2_GPU_PROFILE's lines (frame, index, pipeline, ns, ...) per frame and per pipeline.
void summarize_profile(const std::string &path, std::uint64_t from, std::uint64_t to) {
    std::fflush(nullptr);
    std::FILE *f = std::fopen(path.c_str(), "r");
    if (!f) {
        std::fprintf(stderr, "[profile] no profile in %s (the CPU renderer has none)\n", path.c_str());
        return;
    }
    struct Sum {
        double ns = 0;
        std::uint64_t passes = 0;
    };
    std::map<std::uint64_t, Sum> frames;
    std::map<std::string, Sum> kinds;
    char line[1024];
    while (std::fgets(line, sizeof line, f)) {
        unsigned long long frame = 0, ns = 0;
        unsigned index = 0;
        char kind[32];
        if (std::sscanf(line, "%llu %u %31s %llu", &frame, &index, kind, &ns) != 4 || frame < from || frame > to) continue;
        frames[frame].ns += static_cast<double>(ns);
        ++frames[frame].passes;
        kinds[kind].ns += static_cast<double>(ns);
        ++kinds[kind].passes;
    }
    std::fclose(f);
    if (frames.empty()) {
        std::fprintf(stderr, "[profile] no passes timed (the adapter may lack timestamp queries)\n");
        return;
    }
    double total = 0, lo = 1e30, hi = 0;
    std::uint64_t passes = 0;
    for (const auto &[n, s] : frames) {
        total += s.ns;
        passes += s.passes;
        lo = std::min(lo, s.ns);
        hi = std::max(hi, s.ns);
    }
    const double count = static_cast<double>(frames.size());
    std::fprintf(stderr, "[profile] frames %llu-%llu (%zu): GPU %.2f ms per frame (%.2f-%.2f), %.0f passes per frame, profile mode\n",
                 static_cast<unsigned long long>(frames.begin()->first), static_cast<unsigned long long>(frames.rbegin()->first), frames.size(), total / count / 1e6,
                 lo / 1e6, hi / 1e6, static_cast<double>(passes) / count);
    std::vector<std::pair<std::string, Sum>> sorted(kinds.begin(), kinds.end());
    std::sort(sorted.begin(), sorted.end(), [](const auto &a, const auto &b) { return a.second.ns > b.second.ns; });
    for (const auto &[kind, s] : sorted)
        std::fprintf(stderr, "[profile]   %-10s %7.2f ms %5.1f%%  %6.0f passes per frame\n", kind.c_str(), s.ns / count / 1e6, 100.0 * s.ns / total,
                     static_cast<double>(s.passes) / count);
}

void write_ppm(const std::string &dir, std::uint64_t frame, const Video &video) {
    std::vector<std::uint32_t> rgba;
    std::uint32_t w = 0, h = 0;
    show(video);
    if (!display(video.regs, rgba, w, h)) return;
    char name[512];
    std::snprintf(name, sizeof name, "%s/frame_%05llu.ppm", dir.c_str(), static_cast<unsigned long long>(frame));
    std::FILE *f = std::fopen(name, "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%u %u\n255\n", w, h);
    std::vector<std::uint8_t> row(static_cast<std::size_t>(w) * 3);
    for (std::uint32_t y = 0; y < h; ++y) {
        for (std::uint32_t x = 0; x < w; ++x) {
            const std::uint32_t p = rgba[static_cast<std::size_t>(y) * w + x];
            row[x * 3] = static_cast<std::uint8_t>(p);
            row[x * 3 + 1] = static_cast<std::uint8_t>(p >> 8);
            row[x * 3 + 2] = static_cast<std::uint8_t>(p >> 16);
        }
        std::fwrite(row.data(), 1, row.size(), f);
    }
    std::fclose(f);
}

}

std::FILE *g_out = nullptr;
bool g_counting = false;

namespace {

constexpr char kSnapshotMagic[8] = {'G', 'S', 'S', 'N', 'A', 'P', '0', '2'};

std::uint64_t g_steps = 0, g_stop_at = 0;
std::string g_snapshot;
bool g_stopped = false;

Snapshot take_snapshot(Step kind) {
    Snapshot s;
    s.step = s.steps = g_steps;
    s.frame = frame_count();
    s.primitives = primitives_drawn();
    s.kind = kind;
    s.state = g_state;
    s.memory.resize(kMemorySize);
    if (gpu::mode() == gpu::Mode::primary) gpu::download(s.memory.data());
    else std::memcpy(s.memory.data(), memory(), kMemorySize);
    if (gpu::mode() != gpu::Mode::off) {
        std::vector<std::uint32_t> clut;
        gpu::read_state(s.vram, s.scale, clut);
    }
    return s;
}

}

void count(Step kind) {
    if (++g_steps != g_stop_at) return;
    if (!write_snapshot(g_snapshot, take_snapshot(kind))) std::fprintf(stderr, "gs-replay: cannot write %s\n", g_snapshot.c_str());
    g_stopped = true;
    g_counting = false;
}

bool write_snapshot(const std::string &path, const Snapshot &s) {
    std::FILE *f = std::fopen(path.c_str(), "wb");
    if (!f) return false;
    const std::uint64_t memory_bytes = s.memory.size(), vram_words = s.vram.size();
    std::fwrite(kSnapshotMagic, 1, sizeof kSnapshotMagic, f);
    std::fwrite(&s.step, sizeof s.step, 1, f);
    std::fwrite(&s.steps, sizeof s.steps, 1, f);
    std::fwrite(&s.frame, sizeof s.frame, 1, f);
    std::fwrite(&s.primitives, sizeof s.primitives, 1, f);
    std::fwrite(&s.kind, sizeof s.kind, 1, f);
    std::fwrite(&s.state, sizeof s.state, 1, f);
    std::fwrite(&s.scale, sizeof s.scale, 1, f);
    std::fwrite(&memory_bytes, sizeof memory_bytes, 1, f);
    std::fwrite(s.memory.data(), 1, s.memory.size(), f);
    std::fwrite(&vram_words, sizeof vram_words, 1, f);
    std::fwrite(s.vram.data(), 4, s.vram.size(), f);
    return std::fclose(f) == 0;
}

bool read_snapshot(const std::string &path, Snapshot &s) {
    std::FILE *f = std::fopen(path.c_str(), "rb");
    if (!f) return false;
    char magic[8];
    std::uint64_t memory_bytes = 0, vram_words = 0;
    bool ok = std::fread(magic, 1, sizeof magic, f) == sizeof magic && std::memcmp(magic, kSnapshotMagic, sizeof magic) == 0 &&
              std::fread(&s.step, sizeof s.step, 1, f) == 1 && std::fread(&s.steps, sizeof s.steps, 1, f) == 1 &&
              std::fread(&s.frame, sizeof s.frame, 1, f) == 1 && std::fread(&s.primitives, sizeof s.primitives, 1, f) == 1 &&
              std::fread(&s.kind, sizeof s.kind, 1, f) == 1 &&
              std::fread(&s.state, sizeof s.state, 1, f) == 1 && std::fread(&s.scale, sizeof s.scale, 1, f) == 1 &&
              std::fread(&memory_bytes, sizeof memory_bytes, 1, f) == 1 && memory_bytes == kMemorySize;
    if (ok) {
        s.memory.resize(memory_bytes);
        ok = std::fread(s.memory.data(), 1, s.memory.size(), f) == s.memory.size() && std::fread(&vram_words, sizeof vram_words, 1, f) == 1 &&
             vram_words <= (64ull << 20);
    }
    if (ok) {
        s.vram.resize(vram_words);
        ok = std::fread(s.vram.data(), 4, s.vram.size(), f) == s.vram.size();
    }
    std::fclose(f);
    return ok;
}

void write(std::uint32_t type, std::uint32_t arg0, std::uint32_t arg1, const void *data, std::uint32_t bytes) {
    const Header h{type, bytes, arg0, arg1};
    std::fwrite(&h, sizeof h, 1, g_out);
    if (bytes) std::fwrite(data, 1, bytes, g_out);
}

void vblank(std::uint64_t frame, const DisplayRegs &regs) {
    if (!g_out) {
        if (armed() && frame == g_from) start(frame, regs);
        return;
    }
    const VblankPayload v{frame, video_of(regs)};
    write(kVblank, 0, 0, &v, sizeof v);
    if (frame < g_from + g_frames) return;
    std::fclose(g_out);
    g_out = nullptr;
    g_done = true;
    std::fprintf(stderr, "[record] frames %llu-%llu written to %s\n", static_cast<unsigned long long>(g_from),
                 static_cast<unsigned long long>(g_from + g_frames), g_path.c_str());
}

}

namespace ps2 {

namespace {

bool apply_pipelines(const GsReplay &options, gs::hwdraw::Options &o) {
    o.keys_out = options.hw_keys;
    o.check_targets = options.hw_check_targets;
    if (options.hw_pipelines.empty() || options.hw_pipelines == "async") o.pipelines = gs::hwdraw::Options::Pipelines::Async;
    else if (options.hw_pipelines == "uber") o.pipelines = gs::hwdraw::Options::Pipelines::Uber;
    else if (options.hw_pipelines == "sync") o.pipelines = gs::hwdraw::Options::Pipelines::Sync;
    else if (options.hw_pipelines == "compare") o.pipelines = gs::hwdraw::Options::Pipelines::Compare;
    else {
        std::fprintf(stderr, "gs-replay: --hw-pipelines is async, uber, sync or compare\n");
        return false;
    }
    return true;
}

}

namespace {

// gs-replay --renderer hw (#87): at each vblank the picture is read out of the hardware renderer's targets, as the window shows it, and at 1x compared with the
// CPU renderer's read-out of GS memory. With --frames-dir the dumped frames are that read-out.
struct DisplayCheck {
    std::uint64_t frames = 0, compared = 0, pixels = 0, over = 0, size_differs = 0;
    int worst = 0;
};

void check_display(DisplayCheck &k, const gs::record::Video &video, const std::string &dir, std::uint64_t frame) {
    using namespace ps2::gs;
    record::show(video);
    DisplaySource src;
    std::vector<std::uint32_t> hw, cpu;
    std::uint32_t w = 0, h = 0, cw = 0, ch = 0;
    if (!display_source(video.regs, src) || !hwmetal::display(src, hw, w, h)) return;
    ++k.frames;
    // Without the CPU rasteriser (--hw-game, #117) GS memory is not the picture: nothing to compare with.
    if (!hwdraw::cpu_left_out() && display(video.regs, cpu, cw, ch)) {
        if (cw == w && ch == h) {
            ++k.compared;
            for (std::size_t i = 0; i < hw.size(); ++i) {
                int d = 0;
                for (int c = 0; c < 24; c += 8) d = std::max(d, std::abs(static_cast<int>((hw[i] >> c) & 0xFFu) - static_cast<int>((cpu[i] >> c) & 0xFFu)));
                k.over += d > 2;
                k.worst = std::max(k.worst, d);
            }
            k.pixels += hw.size();
        } else if (w == cw) {
            ++k.size_differs;
        }
    }
    if (dir.empty()) return;
    char name[512];
    std::snprintf(name, sizeof name, "%s/frame_%05llu.ppm", dir.c_str(), static_cast<unsigned long long>(frame));
    std::FILE *f = std::fopen(name, "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%u %u\n255\n", w, h);
    std::vector<std::uint8_t> row(static_cast<std::size_t>(w) * 3);
    for (std::uint32_t y = 0; y < h; ++y) {
        for (std::uint32_t x = 0; x < w; ++x) {
            const std::uint32_t p = hw[static_cast<std::size_t>(y) * w + x];
            row[x * 3] = static_cast<std::uint8_t>(p), row[x * 3 + 1] = static_cast<std::uint8_t>(p >> 8), row[x * 3 + 2] = static_cast<std::uint8_t>(p >> 16);
        }
        std::fwrite(row.data(), 1, row.size(), f);
    }
    std::fclose(f);
}

void report_display(const DisplayCheck &k) {
    const gs::hwmetal::ReadoutStats r = gs::hwmetal::readout_stats();
    std::fprintf(stderr, "[hw] display: %llu frames read out of the targets (pages from targets %llu, from GS memory %llu, owned by a target the read-out cannot use %llu)\n",
                 static_cast<unsigned long long>(k.frames), static_cast<unsigned long long>(r.from_targets), static_cast<unsigned long long>(r.from_memory),
                 static_cast<unsigned long long>(r.unusable));
    if (k.compared)
        std::fprintf(stderr, "[hw] display: %llu frames against the CPU renderer's read-out at 1x: %llu pixels, %llu beyond 2 per channel, worst %d\n",
                     static_cast<unsigned long long>(k.compared), static_cast<unsigned long long>(k.pixels), static_cast<unsigned long long>(k.over), k.worst);
}

}

int replay_gs(const GsReplay &options) {
    using namespace ps2::gs;
    if (options.hw_selftest) {
        hwdraw::Options o;
        o.scale_x = options.hw_scale_x;
        o.scale_y = options.hw_scale_y;
        o.out = options.hw_out;
        if (!apply_pipelines(options, o)) return 64;
        return hwdraw::selftest(options.hw_selftest, options.hw_seed, o);
    }
    std::FILE *f = std::fopen(options.capture.c_str(), "rb");
    if (!f) {
        std::fprintf(stderr, "gs-replay: cannot open %s\n", options.capture.c_str());
        return 1;
    }
    std::vector<std::uint8_t> file;
    {
        std::uint8_t chunk[1 << 16];
        for (std::size_t n; (n = std::fread(chunk, 1, sizeof chunk, f)) > 0;) file.insert(file.end(), chunk, chunk + n);
        std::fclose(f);
    }
    std::size_t at = 0;
    auto take = [&](void *out, std::size_t bytes) {
        if (file.size() - at < bytes) return false;
        std::memcpy(out, file.data() + at, bytes);
        at += bytes;
        return true;
    };
    char magic[8];
    std::uint64_t frame = 0, state_size = 0;
    record::Video video{};
    if (!take(magic, sizeof magic) || std::memcmp(magic, record::kMagic, sizeof magic) != 0 || !take(&frame, sizeof frame) || !take(&video, sizeof video) ||
        !take(&state_size, sizeof state_size) || file.size() - at < state_size) {
        std::fprintf(stderr, "gs-replay: %s is not a GS capture\n", options.capture.c_str());
        return 1;
    }
    if (!options.profile.empty()) setenv("PS2_GPU_PROFILE", ("0,18446744073709551615," + options.profile).c_str(), 1);
    const bool metal = !options.metal.empty();
    if (metal) setenv("PS2_GS", "cpu", 1);
    if (options.hw) setenv("PS2_GS_RENDERER", "hw", 1);
    init();
    if (options.hw) {
        hwdraw::Options o;
        o.scale_x = options.hw_scale_x;
        o.scale_y = options.hw_scale_y;
        o.out = options.hw_out;
        o.check = !options.hw_game;
        // --hw-game draws as a game run does (#117): the CPU rasteriser leaves out what the Metal path drew, unless PS2_HW_CPU=1 as in gt4-run. With the CPU renderer
        // drawing every primitive the replay took ~190 ms of CPU per frame in the grid, the GPU idled between the small early-commit buffers (#99) and each pass cost ~3x the
        // game's, so the replay's GPU time was not the game's.
        o.cpu_off = options.hw_game && std::getenv("PS2_HW_CPU") == nullptr;
        if (!apply_pipelines(options, o)) return 64;
        if (!hwdraw::start(o)) {
            std::fprintf(stderr, "gs-replay: the Metal draw path did not start\n");
            return 1;
        }
    }
    const std::size_t state_at = at, messages_at = at + static_cast<std::size_t>(state_size);
    const std::uint64_t first = frame;
    const bool dump = !options.frames_dir.empty(), snapshot = !options.snapshot.empty();
    const std::uint32_t every = std::max<std::uint32_t>(1, options.every);
    std::uint64_t frames = 0, messages = 0;
    std::vector<std::uint8_t> scratch;
    double dump_ms = 0;
    bool failed = false;
    DisplayCheck display_check;

    // One pass over the capture from its state; `warm` only fills the renderer's caches.
    auto play = [&](bool warm) {
        try {
            ps2::state::Reader state(file.data() + state_at, static_cast<std::size_t>(state_size));
            state.set_version(record::kStateVersion);
            render_state(state);
            gif::render_state(state);
            render_extra_state(state);
        } catch (const std::exception &e) {
            std::fprintf(stderr, "gs-replay: bad state in %s: %s\n", options.capture.c_str(), e.what());
            failed = true;
            return;
        }
        at = messages_at;
        frame = first;
        set_frame_count(frame);
        if (dump && !warm && !options.hw) record::write_ppm(options.frames_dir, frame, video);
        record::Header h;
        while (!record::g_stopped && take(&h, sizeof h)) {
            if (file.size() - at < h.bytes) {
                std::fprintf(stderr, "gs-replay: %s is truncated\n", options.capture.c_str());
                break;
            }
            const std::uint8_t *payload = file.data() + at;
            at += h.bytes;
            if (!warm) ++messages;
            switch (h.type) {
            case record::kGif: gif::render(static_cast<int>(h.arg0), payload, h.arg1); break;
            case record::kGifReset: gif::render_reset(); break;
            case record::kReset: render_reset(); break;
            case record::kSoftReset: soft_reset(); break;
            case record::kDownload:
                scratch.resize(static_cast<std::size_t>(h.arg0) * 16);
                render_read_image(scratch.data(), h.arg0);
                break;
            case record::kVblank: {
                record::VblankPayload v;
                std::memcpy(&v, payload, sizeof v);
                frame = v.frame;
                set_frame_count(frame);
                // In this order, as the game dumps a frame (gt4-run --frames-dir) before the GS vblank.
                if (dump && !warm && (frame - first) % every == 0 && !options.hw) {
                    const auto t = std::chrono::steady_clock::now();
                    record::write_ppm(options.frames_dir, frame, v.video);
                    dump_ms += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t).count();
                }
                if (options.hw && !warm) check_display(display_check, v.video, dump && (frame - first) % every == 0 ? options.frames_dir : std::string(), frame);
                if (census::g_on && !warm) census::vblank(frame);
                if (hwproto::g_on && !warm) hwproto::vblank(frame);
                hwdraw::vblank(frame);
                if (options.hw && options.hw_states && !warm && (frame - first) % options.hw_states == 0) {
                    // A state round trip (#88): what a save writes back from the targets is first compared with the CPU renderer's memory, then saved and loaded.
                    hwdraw::compare_memory();
                    ps2::state::Writer out;
                    out.set_version(record::kStateVersion);
                    render_state(out);
                    ps2::state::Reader in(out.out.data(), out.out.size());
                    in.set_version(record::kStateVersion);
                    render_state(in);
                }
                if (gpu::mode() != gpu::Mode::off) gpu::flush();
                if (!warm) ++frames;
                break;
            }
            default:
                std::fprintf(stderr, "gs-replay: unknown message %u\n", h.type);
                failed = true;
                return;
            }
        }
    };

    // The GPU renderer keeps uploads in a cache keyed by content, which the game has warm and a
    // fresh replay does not: the first ~10 frames would time cache misses the game never has. For
    // timing, a first pass fills it, and the state is loaded again for the timed one.
    if (!options.profile.empty() && gpu::mode() != gpu::Mode::off) {
        gpu::set_profile_window(~0ull, ~0ull);
        play(true);
        flush_and_wait();
        gpu::set_profile_window(0, ~0ull);
        if (failed) return 1;
    }
    if (snapshot) {
        record::g_counting = true;
        record::g_steps = 0;
        record::g_stop_at = options.stop_after;
        record::g_snapshot = options.snapshot;
    }
    if (metal) hwproto::start(first);
    const auto start = std::chrono::steady_clock::now();
    play(false);
    if (failed) return 1;
    flush_and_wait();
    if (snapshot && !record::g_stopped) {
        record::g_counting = false;
        if (options.stop_after) {
            std::fprintf(stderr, "gs-replay: the capture has only %llu steps\n", static_cast<unsigned long long>(record::g_steps));
            return 1;
        }
        if (!record::write_snapshot(options.snapshot, record::take_snapshot(record::Step::primitive))) {
            std::fprintf(stderr, "gs-replay: cannot write %s\n", options.snapshot.c_str());
            return 1;
        }
    }
    if (snapshot) return 0;
    if (options.hw) {
        report_display(display_check);
        return hwdraw::finish();
    }
    if (metal) {
        hwproto::Options o;
        o.out = options.metal;
        o.scales = options.metal_scales;
        o.repeats = options.metal_repeats;
        o.dump_dir = options.metal_dump;
        return hwproto::run(o);
    }
    if (!options.profile.empty()) record::summarize_profile(options.profile, first + 1, frame);
    const double ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count() - dump_ms;
    std::fprintf(stderr, "[replay] frames %llu-%llu, %llu messages: %.1f ms, %.2f ms per frame (frame dumps not counted)\n",
                 static_cast<unsigned long long>(first), static_cast<unsigned long long>(frame), static_cast<unsigned long long>(messages), ms,
                 frames ? ms / static_cast<double>(frames) : 0.0);
    stats();
    return 0;
}

}
