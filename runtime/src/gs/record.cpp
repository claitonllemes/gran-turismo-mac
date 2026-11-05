#include "record.hpp"

#include "census.hpp"
#include "gif.hpp"
#include "gpu/gpu.hpp"

#include "../hw.hpp"

#include "ps2/gs_replay.hpp"
#include "ps2/state.hpp"
#include "ps2/system.hpp"

#include <chrono>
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

int replay_gs(const GsReplay &options) {
    using namespace ps2::gs;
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
    init();
    try {
        ps2::state::Reader state(file.data() + at, static_cast<std::size_t>(state_size));
        state.set_version(record::kStateVersion);
        render_state(state);
        gif::render_state(state);
        render_extra_state(state);
    } catch (const std::exception &e) {
        std::fprintf(stderr, "gs-replay: bad state in %s: %s\n", options.capture.c_str(), e.what());
        return 1;
    }
    at += static_cast<std::size_t>(state_size);

    const std::uint64_t first = frame;
    const bool dump = !options.frames_dir.empty();
    const std::uint32_t every = std::max<std::uint32_t>(1, options.every);
    set_frame_count(frame);
    if (dump) record::write_ppm(options.frames_dir, frame, video);
    const bool snapshot = !options.snapshot.empty();
    if (snapshot) {
        record::g_counting = true;
        record::g_steps = 0;
        record::g_stop_at = options.stop_after;
        record::g_snapshot = options.snapshot;
    }
    std::uint64_t frames = 0, messages = 0;
    std::vector<std::uint8_t> scratch;
    double dump_ms = 0;
    const auto start = std::chrono::steady_clock::now();
    record::Header h;
    while (!record::g_stopped && take(&h, sizeof h)) {
        if (file.size() - at < h.bytes) {
            std::fprintf(stderr, "gs-replay: %s is truncated\n", options.capture.c_str());
            break;
        }
        const std::uint8_t *payload = file.data() + at;
        at += h.bytes;
        ++messages;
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
            if (dump && (frame - first) % every == 0) {
                const auto t = std::chrono::steady_clock::now();
                record::write_ppm(options.frames_dir, frame, v.video);
                dump_ms += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t).count();
            }
            if (census::g_on) census::vblank(frame);
            if (gpu::mode() != gpu::Mode::off) gpu::flush();
            ++frames;
            break;
        }
        default:
            std::fprintf(stderr, "gs-replay: unknown message %u\n", h.type);
            return 1;
        }
    }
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
    const double ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count() - dump_ms;
    std::fprintf(stderr, "[replay] frames %llu-%llu, %llu messages: %.1f ms, %.2f ms per frame (frame dumps not counted)\n",
                 static_cast<unsigned long long>(first), static_cast<unsigned long long>(frame), static_cast<unsigned long long>(messages), ms,
                 frames ? ms / static_cast<double>(frames) : 0.0);
    stats();
    return 0;
}

}
