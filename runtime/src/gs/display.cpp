// GS display read-out: the window surface, which part of GS memory the CRT shows (display_source, shown_lines),
// presenting it (present, display, copy_frame), and the display clock and pacing figures for the speed line.
// Part of the GS (gs.hpp); what the GS files share is in gs_state.hpp (#293).

#include "gs_state.hpp"

#include "hw/draw.hpp"
#include "hw/meters.hpp"
#include "hw/metal.hpp"
#include "queue.hpp"
#include "../hw.hpp"

#include "ps2/video.hpp"

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <iterator>
#include <mutex>
#include <vector>

namespace ps2::gs {

bool interlaced_odd_field() { return g_odd_field; }

bool attach_window(void *layer, std::uint32_t width, std::uint32_t height) { return hwmetal::active() && hwmetal::attach_surface(layer, width, height); }

void resize_window(std::uint32_t width, std::uint32_t height) {
    if (hwmetal::active()) hwmetal::resize_surface(width, height);
}

RenderProfile render_profile() {
    RenderProfile p;
    if (hwdraw::g_on) {
        const hwdraw::CbTotals c = hwdraw::cb_totals();
        p.cb_n = c.n, p.cb_queue = c.queue_ms, p.cb_sched = c.sched_ms, p.cb_run = c.run_ms, p.cb_callback = c.callback_ms;
        p.cb_queue_max = c.queue_max_ms, p.cb_callback_max = c.callback_max_ms, p.targets = c.targets, p.alloc_mb = c.alloc_mb;
        p.textures = c.textures, p.texture_mb = c.texture_mb;
        const hwmetal::GpuTotals t = hwmetal::gpu_totals();
        p.gpu_gs = t.gs, p.gpu_window = t.window;
        static_assert(std::size(p.wait_ms) == meters::kWaits);
        for (int i = 0; i < meters::kWaits; ++i) {
            p.wait_n[i] = meters::g_wait_n[i].load(std::memory_order_relaxed);
            p.wait_ms[i] = static_cast<double>(meters::g_wait_ns[i].load(std::memory_order_relaxed)) / 1e6;
        }
        p.long_msg = longest_message(p.long_msg_ms);
    }
    if (!g_trace_msgs) return p;
    const auto ms = [](int slot) { return static_cast<double>(g_msg_time[slot].ns.load(std::memory_order_relaxed)) / 1e6; };
    p.on = true;
    p.gif = ms(1), p.vblank = ms(5), p.present = ms(6), p.download = ms(7) + ms(13);
    p.before = ms(16), p.after = ms(18), p.transfer = ms(19), p.clut = ms(20);
    return p;
}

double gpu_busy_ms() { return hwmetal::active() ? hwmetal::gpu_totals().busy : 0.0; }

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
    // 1080i (SetGsCrt mode 0x51, the "HDTV (1080i)" video output) counts frame lines too, out of 1080 visible ones: GT4 shows a 960-line
    // picture there, which the 480-line span below would cut at its first 394 lines.
    if (hw::gs_crt_mode() == 0x51u) {
        constexpr std::uint32_t top = 40u, span = 1080u;
        const std::uint32_t below = dy > top ? std::min(dy - top, span) : 0u;
        return std::min(dh, span - below);
    }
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
}

bool graphics_cached() { return cpu_only() || hwdraw::pipelines_cached(); }

void start_graphics() {
    if (hwmetal::active()) start_hw_draws();
}

bool present(const DisplayRegs &r) {
    if (hwmetal::active()) {
        // From the hardware renderer's targets (#87); the CPU rasteriser's picture is not used.
        if (!hwmetal::has_surface()) return false;
        DisplaySource src;
        if (!display_source(r, src)) return true;
        return hwmetal::present(src, ps2::picture_aspect(), (ps2::video_options() & ps2::kVideoMetalFx) != 0);
    }
    return false;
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
    const std::uint32_t dw = (static_cast<std::uint32_t>(disp >> 32) & 0xFFFu) + 1,
                        dh = shown_lines((static_cast<std::uint32_t>(disp >> 44) & 0x7FFu) + 1, static_cast<std::uint32_t>(disp >> 12) & 0x7FFu, r.smode2);
    width = dw / magh;
    height = dh / magv;
    if (!width || !height || width > 2048 || height > 2048) return false;
    const bool halved = (r.smode2 & 3u) == 3u;
    rgba.resize(static_cast<std::size_t>(width) * height);
    for (std::uint32_t y = 0; y < height; ++y)
        for (std::uint32_t x = 0; x < width; ++x) {
            std::uint32_t c = read_pixel(psm, fbp * 32, fbw, dbx + x, dby + (halved ? y / 2 : y));
            if (psm == PSMCT16 || psm == PSMCT16S) c = ((c & 0x1Fu) << 3) | ((c & 0x3E0u) << 6) | ((c & 0x7C00u) << 9) | 0xFF000000u;
            rgba[static_cast<std::size_t>(y) * width + x] = c | 0xFF000000u;
        }
    return true;
}

bool copy_frame(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) { return copy_frame(display_regs(), rgba, width, height); }

bool copy_frame(const DisplayRegs &r, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height) {
    static std::vector<std::uint32_t> previous;
    if (!display(r, rgba, width, height)) return false;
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

}  // namespace ps2::gs
