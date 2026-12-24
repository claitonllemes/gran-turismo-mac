#include "chime.hpp"

#include <algorithm>
#include <atomic>
#include <cmath>
#include <numbers>
#include <vector>

namespace runner {

namespace {

constexpr double kRate = 48000.0, kSeconds = 1.1;

// E6, then B6 a moment later: each a sine with two faint overtones that fade sooner, as a small bell. The peak is about -18 dB of full scale.
std::vector<float> build() {
    constexpr struct {
        double start, hertz, level;
    } kNotes[] = {{0.0, 1318.51, 0.8}, {0.11, 1975.53, 1.0}};
    constexpr struct {
        double times, level, fade;
    } kPartials[] = {{1.0, 1.0, 0.24}, {2.0, 0.16, 0.12}, {3.01, 0.05, 0.06}};
    std::vector<float> out(static_cast<std::size_t>(kRate * kSeconds));
    double peak = 0;
    for (std::size_t i = 0; i < out.size(); ++i) {
        double v = 0;
        for (const auto &note : kNotes) {
            const double t = static_cast<double>(i) / kRate - note.start;
            if (t < 0) continue;
            for (const auto &p : kPartials)
                v += note.level * p.level * std::exp(-t / p.fade) * std::sin(2 * std::numbers::pi * note.hertz * p.times * t) * std::min(1.0, t / 0.006);
        }
        v *= std::min(1.0, (static_cast<double>(out.size() - i)) / (0.05 * kRate));  // no click at the end
        out[i] = static_cast<float>(v);
        peak = std::max(peak, std::abs(v));
    }
    for (float &v : out) v *= static_cast<float>(0.125 * 32767.0 / peak);
    return out;
}

const std::vector<float> &samples() {
    static const std::vector<float> s = build();
    return s;
}

std::atomic<bool> g_asked{false};
std::size_t g_at = SIZE_MAX;  // the sink's thread

}

void play_chime() {
    samples();  // built here, not on the audio path
    g_asked.store(true);
}

bool chiming() {
    if (g_asked.load(std::memory_order_relaxed) && g_asked.exchange(false)) g_at = 0;
    return g_at != SIZE_MAX;
}

void mix_chime(std::int16_t *stereo, std::size_t frames, int volume) {
    const std::vector<float> &s = samples();
    for (std::size_t i = 0; i < frames && g_at < s.size(); ++i, ++g_at)
        for (int ch = 0; ch < 2; ++ch) stereo[2 * i + ch] = static_cast<std::int16_t>(std::clamp(stereo[2 * i + ch] + std::lround(s[g_at] * volume / 100.0f), -32768L, 32767L));
    if (g_at >= s.size()) g_at = SIZE_MAX;
}

}
