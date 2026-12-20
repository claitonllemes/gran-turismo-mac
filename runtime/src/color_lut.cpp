// Implementation of include/ps2/color_lut.hpp: the .cube parser (parse_cube, load_cube), and the setters and window_pass, which
// forward to the Metal window pass in gs/hw/metal.hpp.

#include "ps2/color_lut.hpp"

#include "gs/hw/metal.hpp"

#include <algorithm>
#include <cctype>
#include <cerrno>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <sstream>

namespace ps2 {

namespace {

// Up to `n` numbers from `p` (the rest of a line); how many read. `p` ends past the last one.
int numbers(const char *&p, float *out, int n) {
    int got = 0;
    while (got < n) {
        while (*p == ' ' || *p == '\t') ++p;
        if (*p == '\n' || *p == '\r' || *p == '\0' || *p == '#') break;
        char *end = nullptr;
        errno = 0;
        const float v = std::strtof(p, &end);
        if (end == p || !std::isfinite(v)) return -1;
        out[got++] = v;
        p = end;
    }
    return got;
}

bool rest_is_blank(const char *p) {
    while (*p == ' ' || *p == '\t' || *p == '\r') ++p;
    return *p == '\n' || *p == '\0' || *p == '#';
}

}

bool parse_cube(const std::string &text, ColorLut &out, std::string &error) {
    out = ColorLut{};
    std::uint64_t expected = 0;
    std::size_t line_no = 0;
    const char *p = text.c_str();
    const char *const end = p + text.size();
    const auto fail = [&](const std::string &why) {
        error = "line " + std::to_string(line_no) + ": " + why;
        out = ColorLut{};
        return false;
    };
    while (p < end) {
        ++line_no;
        const char *next = static_cast<const char *>(std::memchr(p, '\n', static_cast<std::size_t>(end - p)));
        next = next ? next + 1 : end;
        while (*p == ' ' || *p == '\t') ++p;
        if (p >= end || *p == '#' || *p == '\n' || *p == '\r' || *p == '\0') {
            p = next;
            continue;
        }
        if (std::isalpha(static_cast<unsigned char>(*p))) {
            const char *word = p;
            while (p < next && (std::isalnum(static_cast<unsigned char>(*p)) || *p == '_')) ++p;
            const std::string key(word, p);
            float v[3];
            if (key == "TITLE") {
            } else if (key == "LUT_1D_SIZE" || key == "LUT_1D_INPUT_RANGE") {
                error = "a 1D LUT: only 3D LUTs (LUT_3D_SIZE) grade the picture";
                out = ColorLut{};
                return false;
            } else if (key == "LUT_3D_SIZE") {
                if (numbers(p, v, 1) != 1 || !rest_is_blank(p) || v[0] != std::floor(v[0])) return fail("LUT_3D_SIZE needs one whole number");
                if (v[0] < kColorLutMinSize || v[0] > kColorLutMaxSize)
                    return fail("LUT_3D_SIZE " + std::to_string(static_cast<long>(v[0])) + " is outside " + std::to_string(kColorLutMinSize) + " to " +
                                std::to_string(kColorLutMaxSize));
                if (!out.rgb.empty()) return fail("LUT_3D_SIZE after the table");
                out.size = static_cast<std::uint32_t>(v[0]);
                expected = static_cast<std::uint64_t>(out.size) * out.size * out.size;
                out.rgb.reserve(expected * 3);
            } else if (key == "DOMAIN_MIN" || key == "DOMAIN_MAX") {
                if (numbers(p, v, 3) != 3 || !rest_is_blank(p)) return fail(key + " needs three numbers");
                std::copy(v, v + 3, key == "DOMAIN_MIN" ? out.domain_min : out.domain_max);
            } else if (key == "LUT_3D_INPUT_RANGE") {
                if (numbers(p, v, 2) != 2 || !rest_is_blank(p)) return fail(key + " needs two numbers");
                std::fill(out.domain_min, out.domain_min + 3, v[0]);
                std::fill(out.domain_max, out.domain_max + 3, v[1]);
            }
            // Any other keyword (LUT_IN_VIDEO_RANGE and the like, written by some tools) says nothing the table needs.
            p = next;
            continue;
        }
        float v[3];
        if (numbers(p, v, 3) != 3 || !rest_is_blank(p)) return fail("a table line needs three numbers");
        if (!out.size) return fail("the table starts before LUT_3D_SIZE");
        if (out.rgb.size() / 3 >= expected) return fail("more than " + std::to_string(expected) + " table lines");
        out.rgb.insert(out.rgb.end(), v, v + 3);
        p = next;
    }
    if (!out.size) {
        error = "no LUT_3D_SIZE";
        out = ColorLut{};
        return false;
    }
    if (out.rgb.size() / 3 != expected) {
        error = std::to_string(out.rgb.size() / 3) + " table lines, LUT_3D_SIZE " + std::to_string(out.size) + " needs " + std::to_string(expected);
        out = ColorLut{};
        return false;
    }
    for (int c = 0; c < 3; ++c)
        if (!(out.domain_max[c] > out.domain_min[c])) {
            error = "DOMAIN_MAX is not above DOMAIN_MIN";
            out = ColorLut{};
            return false;
        }
    return true;
}

bool load_cube(const std::string &path, ColorLut &out, std::string &error) {
    std::ifstream in(path, std::ios::binary);
    if (!in) {
        error = std::string("cannot open: ") + std::strerror(errno);
        out = ColorLut{};
        return false;
    }
    std::ostringstream text;
    text << in.rdbuf();
    return parse_cube(text.str(), out, error);
}

void set_color_lut(const ColorLut *lut) { gs::hwmetal::set_color_lut(lut && lut->size ? lut : nullptr); }

void set_color_lut_amount(float amount) { gs::hwmetal::set_color_lut_amount(std::clamp(amount, 0.0f, 1.0f)); }

void set_color_saturation(float saturation) { gs::hwmetal::set_color_saturation(std::clamp(saturation, 0.5f, 1.5f)); }

void set_color_contrast(float contrast) { gs::hwmetal::set_color_contrast(std::clamp(contrast, 0.5f, 1.5f)); }

void set_hdr(float strength) { gs::hwmetal::set_hdr(std::clamp(strength, 0.0f, 1.0f)); }

float hdr_headroom() { return gs::hwmetal::hdr_headroom(); }

void set_display_effects(const DisplayEffects &effects) { gs::hwmetal::set_display_effects(effects.sharpen, effects.vignette, effects.grain, effects.crt, effects.bloom); }

bool window_pass(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height, std::uint32_t out_w, std::uint32_t out_h, bool graded, std::vector<std::uint32_t> &out,
                 std::uint32_t lines, std::uint32_t frame, int passes, double *gpu_ms) {
    if (!gs::hwmetal::init()) return false;
    return gs::hwmetal::window_pass(rgba, width, height, out_w, out_h, graded, lines, frame, out, passes, gpu_ms);
}

}
