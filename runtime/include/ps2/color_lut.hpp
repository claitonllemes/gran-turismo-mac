#pragma once

// Interface for display-only colour grading: ColorLut (a parsed .cube 3D LUT), parse_cube / load_cube, the LUT, amount and saturation setters,
// DisplayEffects, and window_pass. Implemented in src/color_lut.cpp, which forwards to the Metal window pass.

#include <cstdint>
#include <string>
#include <vector>

// Colour grading (#246): a 3D LUT the window pass shows the picture through, before the menu overlay. Display-only: frame dumps
// (--frames-dir), the frame gate and save states never see it, and with no LUT set the window pass is the one it was before.
namespace ps2 {

struct ColorLut {
    // Lattice points per axis (the .cube's LUT_3D_SIZE): 17, 33 and 65 are the usual ones.
    std::uint32_t size = 0;
    // The input range the lattice spans (DOMAIN_MIN / DOMAIN_MAX, or LUT_3D_INPUT_RANGE); a colour outside it is clamped to it.
    float domain_min[3] = {0.0f, 0.0f, 0.0f}, domain_max[3] = {1.0f, 1.0f, 1.0f};
    // size^3 RGB triples, red changing fastest, then green, then blue: the order of a .cube's table.
    std::vector<float> rgb;
};

// The lattice sizes a .cube may have here: past 129 points the table would take more memory than it can add.
constexpr std::uint32_t kColorLutMinSize = 2, kColorLutMaxSize = 129;

// Reads an Adobe/Resolve .cube 3D LUT. False, with a reason in `error`, for anything else: a 1D LUT, a missing or out-of-range
// LUT_3D_SIZE, a table of the wrong length, a value that does not read, an empty domain.
bool parse_cube(const std::string &text, ColorLut &out, std::string &error);
bool load_cube(const std::string &path, ColorLut &out, std::string &error);

// The LUT the window shows the picture through; null removes it. The lattice is uploaded to the GPU here, on the caller's thread,
// never in the window pass. Any thread; before the renderer is up the LUT waits for it.
void set_color_lut(const ColorLut *lut);
// How much of the LUT's colour is shown, 0 to 1: a mix between the picture and the LUT's output. 0 shows the picture as it is.
void set_color_lut_amount(float amount);
// Saturation (#253), applied after the LUT and before the overlay, with or without a LUT: 0.5 to 1.5, 1 leaves the colour (and with
// no LUT either the window pass is the plain one). Above 1 it works as vibrance: colours that are already saturated rise less.
void set_color_saturation(float saturation);
// Contrast (#333), an S-curve on the luma after the saturation, hue kept and highlights not clipped: 0.5 (flatter) to 1.5 (deeper), 1 leaves the
// colour. Any thread.
void set_color_contrast(float contrast);

// Post-processing effects of the window pass (#252), after the colour grade and before the menu overlay, display-only like the LUT:
// each 0 to 1, 0 off; with all at 0, no LUT and the saturation at 1 the window pass is the plain one. Any thread.
struct DisplayEffects {
    float sharpen = 0.0f;   // contrast-adaptive sharpening of the picture
    float vignette = 0.0f;  // darker corners
    float grain = 0.0f;     // film grain, new at every display tick
    float crt = 0.0f;       // scanlines on the game's output lines and an aperture-grille mask
    float bloom = 0.0f;     // a soft glow around the bright parts (#332), added before the colour grade
};
void set_display_effects(const DisplayEffects &effects);
// HDR window output (#330): 0 to 1, 0 off; above 0 the window is extended-linear RGBA16Float and highlights are expanded into the display's EDR headroom.
// With no headroom (the display has none) it does nothing. `hdr_headroom` is the most the main screen can reach as a multiple of SDR white, 1 for none.
void set_hdr(float strength);
float hdr_headroom();

// The window pass on a picture, for checks (tools/lut-check, #246, #252): `rgba` (width x height) fitted to out_w x out_h with the
// pipelines the display link draws with, through the LUT, saturation and effects set above when `graded`, read back as RGBA. No
// overlay. `lines` is the display's height in GS lines (the CRT's scanlines) and `frame` the grain's seed. With `passes` above 1 the
// pass runs that many times and `gpu_ms`, when given, gets the GPU time of one (their span over their number). Needs PS2_GS_RENDERER=hw; waits for the
// pipelines and the GPU.
bool window_pass(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height, std::uint32_t out_w, std::uint32_t out_h, bool graded, std::vector<std::uint32_t> &out,
                 std::uint32_t lines = 448, std::uint32_t frame = 0, int passes = 1, double *gpu_ms = nullptr);
}
