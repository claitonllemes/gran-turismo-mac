// Implementation of the Metal backend (interface in metal.hpp): the MSL source for the presenter (read-out of the targets, interlace weave,
// movie deinterlace, scaling, fit to the window), its pipelines and binary archive, the MetalFX path, and present / display link timing.
// The renderer's own draw pipelines are in the draw_*.mm files, not here.

#include "metal.hpp"

#include "draw.hpp"
#include "meters.hpp"
#include "pages.hpp"
#include "../movie.hpp"

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <MetalFX/MetalFX.h>
#import <QuartzCore/CAMetalLayer.h>
#import <QuartzCore/CAMetalDisplayLink.h>

#include <algorithm>
#include <cmath>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <condition_variable>
#include <mutex>
#include <string>
#include <vector>

namespace ps2::gs::hwmetal {
void display_tick(CAMetalDisplayLinkUpdate *update);
}

// The display link's delegate (#61): every tick of the display hands over a drawable, and the frame shown is the newest the render thread published.
@interface GT4DisplayDelegate : NSObject <CAMetalDisplayLinkDelegate>
@end

@implementation GT4DisplayDelegate
- (void)metalDisplayLink:(CAMetalDisplayLink *)link needsUpdate:(CAMetalDisplayLinkUpdate *)update {
    ps2::gs::hwmetal::display_tick(update);
}
@end

namespace ps2::gs::hwmetal {

namespace {

constexpr std::size_t kGsMemoryBytes = 4u << 20;
constexpr std::size_t kVertexRingBytes = 8u << 20;
constexpr int kFramesInFlight = 3;

// The presentation pipelines (#87). `readout` is the PCRTC: every picture pixel reads one texel of a target (at the scale) or of the GS memory
// staging texture (1x), floor(origin + position * k); `scene` is the interlace weave (the previous read-out blended in, as the CPU path's
// copy_frame does: the per-channel average rounded down) and the MetalFX input; `fit` samples with a linear filter to fill the fitted rectangle
// of the window, with the menu overlay over it; `fit_fx` also runs the player's colour grade and effects first (#246, #253, #252); `down` takes a
// picture larger than its area in the window down to it by area (#329).
NSString *const kSource = @R"MSL(
#include <metal_stdlib>
using namespace metal;

struct VOut { float4 position [[position]]; float2 uv; };

// HDR output (#330): the picture is sRGB-encoded SDR; an extended-linear drawable (RGBA16Float, values above 1 reach the panel's headroom) gets it decoded.
static float3 srgb_to_linear(float3 c) {
    c = max(c, 0.0);
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

vertex VOut picture_vs(uint vid [[vertex_id]]) {
    const float2 p = float2((vid << 1) & 2, vid & 2);
    VOut o;
    o.position = float4(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = float2(p.x, 1.0 - p.y);
    return o;
}

struct Readout { float2 origin; float2 k; };

fragment float4 readout_fs(VOut in [[stage_in]], texture2d<float, access::read> t [[texture(0)]], constant Readout &r [[buffer(0)]]) {
    const float2 p = clamp(floor(r.origin + in.position.xy * r.k), float2(0.0), float2(t.get_width() - 1, t.get_height() - 1));
    return float4(t.read(uint2(p)).rgb, 1.0);
}

fragment float4 scene_fs(VOut in [[stage_in]], texture2d<float, access::read> cur [[texture(0)]], texture2d<float, access::read> prev [[texture(1)]],
                         constant uint &blend [[buffer(0)]]) {
    const uint2 p = uint2(in.position.xy);
    float3 c = cur.read(p).rgb;
    if (blend != 0) {
        const uint3 a = uint3(rint(c * 255.0)), b = uint3(rint(prev.read(p).rgb * 255.0));
        c = float3((a + b) >> 1) / 255.0;
    }
    return float4(c, 1.0);
}

// Movies uploaded one field per vsync (#154): `movie_deint_fs` builds the full picture from the newest field C and the ones before it (B, then A
// and D), yadif's rule with past fields only: the missing line is the other field's (B) where the fields agree, else the current field's 4-tap
// spatial interpolation (bwdif's coefficients), limited to B's value plus or minus the motion seen around it (C against A on the lines above and
// below, B against D on the line itself) and the interlacing check on B's lines two above and below. With C and B only, the motion terms are
// zero and the interlacing check alone decides; with C alone it is the spatial interpolation. `movie_scale_fs` is Lanczos-3, one axis per pass.
struct Deint { uint parity; uint n; };

static float3 field_row(texture2d<float, access::read> t, int x, int r) {
    return t.read(uint2(x, clamp(r, 0, int(t.get_height()) - 1))).rgb;
}

fragment float4 movie_deint_fs(VOut in [[stage_in]], texture2d<float, access::read> C [[texture(0)]], texture2d<float, access::read> B [[texture(1)]],
                               texture2d<float, access::read> A [[texture(2)]], texture2d<float, access::read> D [[texture(3)]], constant Deint &k [[buffer(0)]]) {
    const int x = int(in.position.x), y = int(in.position.y), p = int(k.parity);
    if ((y & 1) == p) return float4(field_row(C, x, (y - p) >> 1), 1.0);
    const int ru = (y - 1 - p) >> 1;  // C's row on the line above
    const float3 c = field_row(C, x, ru), e = field_row(C, x, ru + 1), c3 = field_row(C, x, ru - 1), e3 = field_row(C, x, ru + 2);
    const float3 sp = (c + e) * (5077.0 / 8192.0) - (c3 + e3) * (981.0 / 8192.0);
    if (k.n < 2) return float4(saturate(sp), 1.0);
    const int rb = (y - 1 + p) >> 1;  // B's row on this line
    const float3 d = field_row(B, x, rb);
    float3 diff = float3(0.0);
    if (k.n >= 3) diff = max(diff, (abs(field_row(A, x, ru) - c) + abs(field_row(A, x, ru + 1) - e)) * 0.5);
    if (k.n >= 4) diff = max(diff, abs(d - field_row(D, x, rb)) * 0.5);
    const float3 b = field_row(B, x, rb - 1), f = field_row(B, x, rb + 1);
    const float3 mx = max(max(d - e, d - c), min(b - c, f - e));
    const float3 mn = min(min(d - e, d - c), max(b - c, f - e));
    diff = max(max(diff, mn), -mx);
    return float4(saturate(clamp(sp, d - diff, d + diff)), 1.0);
}

struct Scale { float k; uint vertical; };

static float lanczos3(float x) {
    x = abs(x);
    if (x < 1e-4) return 1.0;
    if (x >= 3.0) return 0.0;
    const float px = M_PI_F * x;
    return 3.0 * sin(px) * sin(px / 3.0) / (px * px);
}

fragment float4 movie_scale_fs(VOut in [[stage_in]], texture2d<float, access::read> t [[texture(0)]], constant Scale &k [[buffer(0)]]) {
    const bool v = k.vertical != 0;
    const float s = (v ? in.position.y : in.position.x) * k.k - 0.5;  // source pixel centres at whole coordinates
    const float base = floor(s), f = s - base;
    const int last = int(v ? t.get_height() : t.get_width()) - 1;
    const int2 at = int2(in.position.xy);
    float3 acc = float3(0.0);
    float wsum = 0.0;
    for (int i = -2; i <= 3; ++i) {
        const float w = lanczos3(f - float(i));
        const int q = clamp(int(base) + i, 0, last);
        acc += w * t.read(uint2(v ? int2(at.x, q) : int2(q, at.y))).rgb;
        wsum += w;
    }
    return float4(saturate(acc / wsum), 1.0);
}

// The picture taken down to its area in the window (#329), one pass: every output pixel is the mean of the source over its footprint
// [o * k, (o + 1) * k), k source texels per output pixel on each axis, each texel weighted by how much of it the footprint covers (a box filter
// that skips no sample, which the linear fit does once the ratio passes 2:1, and does not ring as Lanczos does on the hard edges of the HUD and
// the banners; measured on race frames in #329). Only for a ratio above 1 on both axes (`present`), so the loops run 2-3 times at 3.25x to 1080p.
fragment float4 down_fs(VOut in [[stage_in]], texture2d<float, access::read> t [[texture(0)]], constant float2 &k [[buffer(0)]]) {
    const float2 a = floor(in.position.xy) * k, b = a + k;
    const int2 last = int2(t.get_width(), t.get_height()) - 1;
    float3 acc = float3(0.0);
    for (int y = int(floor(a.y)); float(y) < b.y; ++y) {
        const float wy = min(float(y + 1), b.y) - max(float(y), a.y);
        float3 row = float3(0.0);
        for (int x = int(floor(a.x)); float(x) < b.x; ++x) {
            const float wx = min(float(x + 1), b.x) - max(float(x), a.x);
            row += wx * t.read(uint2(min(x, last.x), min(y, last.y))).rgb;
        }
        acc += wy * row;
    }
    return float4(saturate(acc / (k.x * k.y)), 1.0);
}

// Bloom (#332), three small passes once per game frame on the picture the window pass will show, into half-float targets at 1/4, 1/8 and 1/16 of it
// (the glow's linear light). `bloom_pre_fs` takes the picture down by area to 1/4 (k source texels per output pixel, as down_fs does) keeping only what is
// above a threshold: per texel in linear light (square of the colour), the part of the luma above `kBloomThreshold` with a soft knee, the colour scaled to
// it, so only near-white texels (lamps, headlights, the sun, bright reflections, white paint in full light) feed the glow, and the daylit sky and
// everything below it stay out (a threshold of 0.5 lifted the sky into a haze on Tokyo, #332); a dark scene feeds nothing. `kBloomGain` is the
// glow's weight at the top strength, picked on the Tokyo and New York race frames.
// `bloom_down_fs` is the 13-tap dual-filter downsample (a wide, flicker-free low-pass: a single bright texel moving by a pixel moves the glow smoothly).
// `bloom_up_fs` mixes a level with the tent-filtered (3x3) next level down: 1/4 = 1/2 + 1/4 + 1/4 of the three levels, a glow with a tight core and a
// wide skirt. The window pass samples the 1/4 result with the linear filter and adds it in linear light (`fit_fx_fs`).
constant float kBloomThreshold = 0.82, kBloomKnee = 0.18, kBloomGain = 3.5;

fragment float4 bloom_pre_fs(VOut in [[stage_in]], texture2d<float, access::read> t [[texture(0)]], constant float2 &k [[buffer(0)]]) {
    const float2 a = floor(in.position.xy) * k, b = a + k;
    const int2 last = int2(t.get_width(), t.get_height()) - 1;
    float3 acc = float3(0.0);
    for (int y = int(floor(a.y)); float(y) < b.y; ++y) {
        const float wy = min(float(y + 1), b.y) - max(float(y), a.y);
        for (int x = int(floor(a.x)); float(x) < b.x; ++x) {
            const float wx = min(float(x + 1), b.x) - max(float(x), a.x);
            const float3 c = t.read(uint2(min(x, last.x), min(y, last.y))).rgb;
            const float3 lin = c * c;
            const float l = dot(lin, float3(0.2126, 0.7152, 0.0722));
            const float q = clamp(l - kBloomThreshold + kBloomKnee, 0.0, 2.0 * kBloomKnee);
            const float over = max(q * q / (4.0 * kBloomKnee), l - kBloomThreshold);
            acc += (wx * wy) * lin * (over / max(l, 1e-4));
        }
    }
    return float4(acc / (k.x * k.y), 1.0);
}

fragment float4 bloom_down_fs(VOut in [[stage_in]], texture2d<float> t [[texture(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    const float2 d = 1.0 / float2(t.get_width(), t.get_height()), u = in.uv;
    const float3 e = t.sample(s, u).rgb;
    const float3 corners = t.sample(s, u + d * float2(-2.0, -2.0)).rgb + t.sample(s, u + d * float2(2.0, -2.0)).rgb +
                           t.sample(s, u + d * float2(-2.0, 2.0)).rgb + t.sample(s, u + d * float2(2.0, 2.0)).rgb;
    const float3 edges = t.sample(s, u + d * float2(0.0, -2.0)).rgb + t.sample(s, u + d * float2(-2.0, 0.0)).rgb +
                         t.sample(s, u + d * float2(2.0, 0.0)).rgb + t.sample(s, u + d * float2(0.0, 2.0)).rgb;
    const float3 inner = t.sample(s, u + d * float2(-1.0, -1.0)).rgb + t.sample(s, u + d * float2(1.0, -1.0)).rgb +
                         t.sample(s, u + d * float2(-1.0, 1.0)).rgb + t.sample(s, u + d * float2(1.0, 1.0)).rgb;
    return float4(e * 0.125 + corners * 0.03125 + edges * 0.0625 + inner * 0.125, 1.0);
}

fragment float4 bloom_up_fs(VOut in [[stage_in]], texture2d<float> low [[texture(0)]], texture2d<float> base [[texture(1)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    const float2 d = 1.0 / float2(low.get_width(), low.get_height()), u = in.uv;
    const float3 tent = (4.0 * low.sample(s, u).rgb + 2.0 * (low.sample(s, u + float2(d.x, 0.0)).rgb + low.sample(s, u - float2(d.x, 0.0)).rgb +
                                                            low.sample(s, u + float2(0.0, d.y)).rgb + low.sample(s, u - float2(0.0, d.y)).rgb) +
                         (low.sample(s, u + d).rgb + low.sample(s, u - d).rgb + low.sample(s, u + float2(d.x, -d.y)).rgb + low.sample(s, u + float2(-d.x, d.y)).rgb)) / 16.0;
    return float4(0.5 * base.sample(s, u).rgb + 0.5 * tent, 1.0);
}

fragment float4 fit_fs(VOut in [[stage_in]], texture2d<float> t [[texture(0)]], texture2d<float, access::read> overlay [[texture(1)]], constant uint2 &osize [[buffer(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float3 c = t.sample(s, in.uv).rgb;
    if (osize.x != 0) {
        const float4 o = overlay.read(min(uint2(in.uv * float2(osize)), osize - 1));
        c = mix(c, o.rgb, o.a);
    }
    return float4(clamp(c, 0.0, 1.0), 1.0);
}

// The plain fit for an extended-linear drawable (#330): the picture and the overlay decoded to linear, no highlight expansion.
fragment float4 fit_lin_fs(VOut in [[stage_in]], texture2d<float> t [[texture(0)]], texture2d<float, access::read> overlay [[texture(1)]], constant uint2 &osize [[buffer(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float3 c = srgb_to_linear(saturate(t.sample(s, in.uv).rgb));
    if (osize.x != 0) {
        const float4 o = overlay.read(min(uint2(in.uv * float2(osize)), osize - 1));
        c = mix(c, srgb_to_linear(saturate(o.rgb)), o.a);
    }
    return float4(c, 1.0);
}

// The window pass with anything on (#246, #253, #252): one pipeline for every combination, with uniform branches on each setting, so the binary
// archive holds one pipeline and not one per combination. In order:
// - Sharpen (#252): contrast-adaptive on the picture as it is sampled, from the four neighbours one picture texel away. The method is AMD
//   FidelityFX CAS's (no code taken): the weight of the neighbours shrinks with the room the local minimum and maximum leave before
//   black and white, relative to the maximum, so a hard edge (minimum near 0 or maximum near 1) and a flat area are pushed less than
//   texture detail, and the result never leaves the local range by much. At 100 % the neighbours weigh -0.2 each, CAS's strongest.
// - Bloom (#332): the glow of the bright parts, made once per game frame by `bloom_pre_fs` / `bloom_down_fs` / `bloom_up_fs` above, added in linear
//   light before the grade; `bloom` is its strength, 0 off (no texture is read).
// - Colour grade (#246): the colour through a 3D LUT (RGBA16Float, red along x), mixed with the colour by `amount`. The eight lattice points
//   around the colour are read and blended in fp32 rather than sampled with the texture filter, whose fixed-point weights could move pixels
//   by a step: an identity LUT then gives the picture back exactly (its points are k / (N - 1), exact in half, and every step below is exact
//   for them), as the check of the issue asks. `has_lut` 0 (a 1x1x1 texture bound) when only something else is on.
// - Saturation (#253), around the colour's Rec.709 luma: below 1 plain, above 1 as vibrance, raised less where the colour is already
//   saturated (by 1 - (max - min)), so that red bodywork and the HUD's pure colours do not clip; at 1 the colour is not touched.
// - Vignette (#252): darkens towards the corners of the picture, round on the screen (aspect-correct), 65 % darker in the corners at 100 %.
// - Film grain (#252): luminance noise from a hash of the window pixel and the frame counter (no texture), triangular between -1 and 1,
//   +-0.09 at 100 % and weaker in highlights.
// - CRT (#252): scanlines that follow the game's output lines (`lines`, 448 or 224), the beam's profile (bright at a line's centre, dark
//   between lines) averaged over the window pixel's height; then an aperture grille, each window column favouring red, green or blue.
//   Three quarters of the light both take is given back. Below 3 window pixels per game line the scanlines fade out, gone at 2.5, and the
//   mask stays: at 1080p (448 lines, 2.4 pixels each) the lines beat with the pixel grid every ~5 lines however they are filtered
//   (measured on a flat grey frame: line peaks 122-145, troughs 81-105; at 1440p 135-149 and 77-92, at 4K 145-153 and 73-81).
// - Contrast (#333): an S-curve on the colour's luma, the last stage before the overlay (after every other effect). The curve is f(l) = l + a (smoothstep(l) - l), with a = (contrast - 1) * 1.4
//   (-0.7 to 0.7; a full smoothstep, a = 1, crushes the dark HUD gauges): above 1 it deepens shadows and lifts highlights around mid grey, below 1 the same curve mirrored (2 l - smoothstep(l)) flattens
//   them; both keep 0 and 1 where they are and stay monotonic. The colour is scaled by f(l) / l, which keeps its hue and its ratios, and the
//   scale is held where the brightest channel would pass 1, so a highlight never clips into another hue. At 1 the colour is not touched.
// - HDR (#330), when the drawable is extended linear (`linear` 1): the colour is decoded from sRGB to linear light, and highlights are
//   expanded: pixels whose luma is near white are scaled by up to `headroom` (the display's current EDR headroom, 1 = none) times `hdr`
//   (0 to 1), by the square of smoothstep(0.7, 1, luma), so bright whites (headlights, sun, flares) rise above paper white and saturated
//   colours (red bodywork, luma 0.2) stay where they are. With `hdr` 0 or no headroom the picture is the SDR one, decoded.
// The menu overlay comes last and keeps its own colours.
struct Fx {
    float4 domain_min; float4 domain_scale; float last; float amount; float saturation; uint has_lut;
    float sharpen; float vignette; float grain; float crt; float2 view; float lines; uint frame;
    float bloom; float contrast; float headroom; float hdr; uint linear; uint pad0; uint pad1; uint pad2;
};

static float3 lerp_exact(float3 a, float3 b, float t) { return fma(b - a, float3(t), a); }

// The bloom's stage of the window pass (#332), a function of its own so that a stage after it (a tone curve) is written beside it, not inside it: the glow
// (made by the `bloom_*_fs` passes) added to the colour in linear light, the square of the colour as those passes used. `strength` is 0 to 1.
static float3 bloom_stage(float3 c, texture2d<float> glow, float2 uv, float strength) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    return sqrt(c * c + (kBloomGain * strength) * glow.sample(s, uv).rgb);
}

static uint pcg(uint v) {
    const uint s = v * 747796405u + 2891336453u;
    const uint w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

// The contrast curve (#333), its own function so that it stays one block apart from the other effects.
static float3 contrast_curve(float3 c, float contrast) {
    const float l = saturate(dot(c, float3(0.2126, 0.7152, 0.0722)));
    const float a = clamp((contrast - 1.0) * 1.4, -0.7, 0.7);
    const float f = l + a * (l * l * (3.0 - 2.0 * l) - l);
    const float peak = max(c.r, max(c.g, c.b));
    return c * min(f / max(l, 1.0 / 1024.0), 1.0 / max(peak, 1.0 / 1024.0));
}

fragment float4 fit_fx_fs(VOut in [[stage_in]], texture2d<float> t [[texture(0)]], texture2d<float, access::read> overlay [[texture(1)]],
                          texture3d<float, access::read> lut [[texture(2)]], texture2d<float> bloom [[texture(3)]], constant uint2 &osize [[buffer(0)]],
                          constant Fx &k [[buffer(1)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float3 c = t.sample(s, in.uv).rgb;
    if (k.sharpen > 0.0) {
        const float2 d = 1.0 / float2(t.get_width(), t.get_height());
        const float3 up = t.sample(s, in.uv - float2(0.0, d.y)).rgb, down = t.sample(s, in.uv + float2(0.0, d.y)).rgb;
        const float3 left = t.sample(s, in.uv - float2(d.x, 0.0)).rgb, right = t.sample(s, in.uv + float2(d.x, 0.0)).rgb;
        const float3 mn = min(c, min(min(up, down), min(left, right))), mx = max(c, max(max(up, down), max(left, right)));
        const float3 room = sqrt(saturate(min(mn, 1.0 - mx) / max(mx, float3(1.0 / 1024.0))));
        const float3 w = room * (-0.2 * k.sharpen);
        c = (c + w * (up + down + left + right)) / (1.0 + 4.0 * w);
    }
    if (k.bloom > 0.0) c = bloom_stage(c, bloom, in.uv, k.bloom);
    if (k.has_lut != 0) {
        const float3 p = clamp((c - k.domain_min.rgb) * k.domain_scale.rgb, 0.0, k.last);
        const float3 base = min(floor(p), k.last - 1.0), f = p - base;
        const uint3 i = uint3(base);
        const float3 c000 = lut.read(i).rgb, c100 = lut.read(i + uint3(1, 0, 0)).rgb;
        const float3 c010 = lut.read(i + uint3(0, 1, 0)).rgb, c110 = lut.read(i + uint3(1, 1, 0)).rgb;
        const float3 c001 = lut.read(i + uint3(0, 0, 1)).rgb, c101 = lut.read(i + uint3(1, 0, 1)).rgb;
        const float3 c011 = lut.read(i + uint3(0, 1, 1)).rgb, c111 = lut.read(i + uint3(1, 1, 1)).rgb;
        const float3 y0 = lerp_exact(lerp_exact(c000, c100, f.x), lerp_exact(c010, c110, f.x), f.y);
        const float3 y1 = lerp_exact(lerp_exact(c001, c101, f.x), lerp_exact(c011, c111, f.x), f.y);
        const float3 graded = lerp_exact(y0, y1, f.z);
        c = k.amount >= 1.0 ? graded : lerp_exact(c, graded, k.amount);
    }
    if (k.saturation != 1.0) {
        const float l = dot(c, float3(0.2126, 0.7152, 0.0722));
        const float spread = max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
        const float sat = k.saturation < 1.0 ? k.saturation : 1.0 + (k.saturation - 1.0) * saturate(1.0 - spread);
        c = l + (c - l) * sat;
    }
    if (k.vignette > 0.0) {
        const float2 shape = float2(k.view.x / k.view.y, 1.0);
        const float r = length((in.uv - 0.5) * shape) / length(0.5 * shape);  // 1 in the corners
        const float f = smoothstep(0.3, 1.0, r);
        c *= 1.0 - 0.65 * k.vignette * f * f;
    }
    if (k.grain > 0.0) {
        const uint2 p = uint2(in.position.xy);
        const uint h = pcg(p.x + pcg(p.y + pcg(k.frame)));
        const float n = float((h >> 16) + (h & 0xFFFFu)) / 65535.0 - 1.0;
        const float l = saturate(dot(c, float3(0.2126, 0.7152, 0.0722)));
        c += n * (0.09 * k.grain * (1.0 - 0.7 * l));
    }
    if (k.crt > 0.0) {
        // The profile 0.5 - 0.5 cos(2 pi y) (1 at a line's centre, 0 between lines), averaged over the window pixel's span [a, b] of game lines.
        const float fp = k.lines / k.view.y, y = in.uv.y * k.lines;
        const float a = y - 0.5 * fp, b = y + 0.5 * fp;
        const float beam = 0.5 - (sin(2.0 * M_PI_F * b) - sin(2.0 * M_PI_F * a)) / (4.0 * M_PI_F * fp);
        const float depth = 0.55 * k.crt * smoothstep(2.5, 3.0, 1.0 / fp), m = 0.25 * k.crt;
        float3 mask = float3(1.0 - m);
        mask[uint(in.position.x) % 3u] = 1.0;
        const float kept = (1.0 - 0.5 * depth) * (1.0 - 2.0 * m / 3.0);  // the mean light left
        c *= (1.0 - depth * (1.0 - beam)) * mask / (0.25 + 0.75 * kept);
    }
    if (k.contrast != 1.0) c = contrast_curve(c, k.contrast);
    if (k.linear != 0) {
        const float luma = saturate(dot(saturate(c), float3(0.2126, 0.7152, 0.0722)));
        float3 lin = srgb_to_linear(saturate(c));
        if (k.hdr > 0.0 && k.headroom > 1.0) {
            const float e = smoothstep(0.7, 1.0, luma);
            lin *= 1.0 + (k.headroom - 1.0) * k.hdr * e * e;
        }
        if (osize.x != 0) {
            const float4 o = overlay.read(min(uint2(in.uv * float2(osize)), osize - 1));
            lin = mix(lin, srgb_to_linear(saturate(o.rgb)), o.a);
        }
        return float4(min(lin, max(k.headroom, 1.0)), 1.0);
    }
    if (osize.x != 0) {
        const float4 o = overlay.read(min(uint2(in.uv * float2(osize)), osize - 1));
        c = mix(c, o.rgb, o.a);
    }
    return float4(clamp(c, 0.0, 1.0), 1.0);
}
)MSL";

// The bloom's targets (#332): 1/4, 1/8 and 1/16 of the picture, then the two levels mixed back up; `out()` is the glow the window pass adds.
struct BloomTex {
    id<MTLTexture> t[5] = {};  // down 1/4, 1/8, 1/16; up 1/8, 1/4
    id<MTLTexture> out() const { return t[4]; }
};

// One frame in flight: its read-out, the GS memory staging texture behind it, the woven picture (window without MetalFX) and MetalFX's output.
// The CPU writes `stage` only after the frame that used it last has completed (the in-flight semaphore). The picture a slot publishes (read-out,
// weave or MetalFX output) stays untouched until the slot comes round again, three presents later; the display link's queue holds at most two
// pictures (#115), so a queued picture is never the one being drawn.
struct Slot {
    id<MTLTexture> picture = nil, stage = nil, scene = nil, fx_out = nil;
    id<MTLTexture> down_out = nil;  // the picture taken down to the window's area (#329)
    id<MTLTexture> movie_mid = nil, movie_out = nil;  // a movie's picture scaled across, then down (#154)
    BloomTex bloom;                                   // the glow of the picture, when the bloom is on (#332)
};

// One window pass in flight (#61): its copy of the menu overlay. The CPU writes it only after the pass that used it last has completed.
struct DispSlot {
    id<MTLTexture> overlay = nil;
    std::uint64_t overlay_gen = 0;
};

// What the render thread hands to the display link: the picture of a frame (read-out, weave and MetalFX done), with the aspect it is shown at
// (width over height: 4:3, 16:9, or a race at the screen's shape, #136) and the display's height in GS lines (the CRT effect's scanlines, #252).
struct Shown {
    id<MTLTexture> texture = nil;
    float aspect = 4.0f / 3.0f;
    std::uint64_t seq = 0;
    std::uint32_t lines = 448;
    id<MTLTexture> bloom = nil;  // the picture's glow (#332), made with it when the bloom was on, else nil
};

constexpr int kPacingBuckets = 64;

struct Backend {
    id<MTLDevice> device = nil;
    id<MTLCommandQueue> queue = nil;
    id<MTLBuffer> gs_memory = nil;
    id<MTLBuffer> vertex_ring = nil;
    CAMetalLayer *layer = nil;
    std::uint32_t surface_w = 0, surface_h = 0;

    // Built on a worker thread; `ready` is the group the work belongs to.
    dispatch_group_t ready = nullptr;
    id<MTLRenderPipelineState> readout_rgba = nil;  // -> the read-out
    id<MTLRenderPipelineState> scene_rgba = nil;    // -> the woven picture, MetalFX's input
    id<MTLRenderPipelineState> fit_bgra = nil;      // -> the drawable
    id<MTLRenderPipelineState> fit_fx_bgra = nil;   // -> the drawable, through the colour grade and effects (#246, #252)
    id<MTLRenderPipelineState> bloom_pre = nil, bloom_down = nil, bloom_up = nil;  // the bloom's passes, into RGBA16Float (#332)
    id<MTLRenderPipelineState> fit_lin_f16 = nil, fit_fx_f16 = nil;  // the same into an extended-linear RGBA16Float drawable (#330)
    id<MTLRenderPipelineState> down_bgra = nil;     // a picture larger than its area in the window -> that area (#329)
    id<MTLRenderPipelineState> movie_deint = nil, movie_scale = nil;  // a movie's fields -> its picture -> the window's size (#154)
    std::atomic<bool> built{false};
    bool ok = false;

    // The ring `present` publishes from, plus one slot of its own for `display` (frame dumps), which must not touch a picture still queued.
    Slot slots[kFramesInFlight + 1];
    int next_slot = 0;
    dispatch_semaphore_t in_flight = nullptr;

    // The display link (#61). The render thread never asks for a drawable: it publishes each finished picture in `mail`, and the display link's
    // thread draws the waiting one into the drawable it is handed at every tick of the display. One picture waits and the next replaces it, so a tick shows the
    // newest: one late for its tick is repeated once and replaced by the next. (A queue of two, which shows the late picture at the next tick instead, kept a frame of
    // latency for the rest of the run and was removed, #115, #260.) The tick holds `mail_mutex` from taking a picture to committing its pass, and
    // `present` takes it before drawing into a slot, so a picture is never overwritten before its pass is on the queue. `last_tick_ns` says the
    // window is being displayed (an occluded or minimised window gets no ticks), and then the render thread skips the read-out altogether.
    GT4DisplayDelegate *delegate = nil;
    CAMetalDisplayLink *link = nil;
    bool link_started = false;
    DispSlot dslots[kFramesInFlight];
    int next_dslot = 0;
    dispatch_semaphore_t disp_inflight = nullptr;
    std::mutex mail_mutex;
    Shown mail;
    bool mail_full = false;
    std::uint64_t mail_seq = 0;
    Shown shown;  // the picture the last tick drew; the display link's thread only
    std::atomic<std::int64_t> last_tick_ns{0};
    // The display ticks as a clock for the game (#61): `tick_ns` is the smoothed interval between ticks, and the emulation thread waits on `tick_cv` for the next one.
    std::atomic<double> tick_ns{0.0};
    std::mutex tick_mutex;
    std::condition_variable tick_cv;
    std::atomic<std::uint64_t> ticks{0}, repeats{0}, dropped{0}, skipped{0}, system_dropped{0};
    std::atomic<std::uint32_t> hist[kPacingBuckets] = {};
    std::mutex presented_mutex;
    double last_presented = 0.0;

    // MetalFX, rebuilt when a size changes.
    id<MTLFXSpatialScaler> scaler = nil;
    id<MTLTexture> fx_in = nil;  // a woven field's picture, MetalFX's input then (#349; else it reads the read-out); the output is per slot (`Slot::fx_out`)
    std::uint32_t fx_in_w = 0, fx_in_h = 0, fx_out_w = 0, fx_out_h = 0;
    bool fx_refused = false;

    // HDR output (#330): the display's EDR headroom now (changes with brightness and ambient light; refreshed every 30 ticks) and at most, and whether
    // the layer is extended linear.
    std::atomic<float> headroom{1.0f}, headroom_max{1.0f};
    bool layer_linear = false;

    // Movie fields (#154), written by the CPU as they join the history: eight, so a field a command buffer still in flight reads (at most the
    // four newest of three presents) is never the one overwritten. `movie_frame` is the deinterlaced picture, drawn and read in one command buffer.
    id<MTLTexture> movie_fields[8] = {};
    std::uint64_t movie_serial[8] = {};
    std::uint64_t movie_uploads = 0;
    id<MTLTexture> movie_frame = nil;

    // The read-out last presented, for the weave and for dumps taken while the window runs.
    id<MTLTexture> previous = nil;
    bool previous_halved = false;
    std::vector<std::uint32_t> stage_px;
    std::vector<id<MTLTexture>> read_tex;  // the targets a read-out shows (#372), cleared after each
    hwmetal::ReadoutStats readouts;

    // The menu overlay as the runner last set it; `overlay_gen` counts the changes, each slot copies it when it differs.
    std::mutex overlay_mutex;
    std::vector<std::uint32_t> overlay_px;
    std::uint32_t overlay_w = 0, overlay_h = 0;
    std::uint64_t overlay_gen = 1;
    // A black pixel the overlay is drawn over while no game picture was published yet (#225: the renderer's first start, with the window showing why it waits).
    id<MTLTexture> blank = nil;

    std::mutex mutex;
    std::atomic<double> gpu_ms{0.0};  // the presentation command buffers only, for the run's summary line
    std::atomic<std::uint64_t> frames{0};
    // gpu_totals(), in seconds; the completion handlers of two queues add to them.
    std::mutex busy_mutex;
    meters::BusyIntervals busy;
    double busy_total = 0.0, gs_total = 0.0, window_total = 0.0;
};

Backend *g = nullptr;

// The colour LUT (#246), apart from the Backend so that a LUT set before init() waits for it. `texture` is made and filled on the
// thread that sets the LUT (never in the window pass); the pass takes a reference under the mutex, and a command buffer keeps the
// texture it used alive, so a change never waits for the GPU. `pending` holds the lattice (RGBA half floats) until there is a device.
struct GradeState {
    std::mutex mutex;
    id<MTLTexture> texture = nil;
    std::vector<std::uint16_t> pending;
    std::uint32_t size = 0;
    float domain_min[3] = {0.0f, 0.0f, 0.0f}, domain_scale[3] = {1.0f, 1.0f, 1.0f};
    std::atomic<float> amount{1.0f};
    std::atomic<float> saturation{1.0f};  // #253
    std::atomic<float> contrast{1.0f};    // #333
    // The effects (#252), 0 to 1 each; 0 is off.
    std::atomic<float> sharpen{0.0f}, vignette{0.0f}, grain{0.0f}, crt{0.0f}, bloom{0.0f};  // bloom: #332
    std::atomic<float> hdr{0.0f};  // #330: the strength of the highlight expansion; above 0 the layer is extended linear when the display has headroom
    id<MTLTexture> none = nil;  // bound at the LUT's slot when no LUT is on (never read)
};
GradeState grade;

// The fragment bytes of `fit_fx_fs` (MSL `Fx`).
struct FxArgs {
    float domain_min[4], domain_scale[4];
    float last, amount, saturation;
    std::uint32_t has_lut;
    float sharpen, vignette, grain, crt;
    float view[2];
    float lines;
    std::uint32_t frame;
    float bloom, contrast, headroom, hdr;
    std::uint32_t linear, pad[3];
};
static_assert(sizeof(FxArgs) == 112, "FxArgs must match the MSL Fx");

id<MTLTexture> lut_texture(id<MTLDevice> device, const std::vector<std::uint16_t> &half, std::uint32_t n) {
    MTLTextureDescriptor *d = [[MTLTextureDescriptor alloc] init];
    d.textureType = MTLTextureType3D;
    d.pixelFormat = MTLPixelFormatRGBA16Float;
    d.width = d.height = d.depth = n;
    d.usage = MTLTextureUsageShaderRead;
    d.storageMode = MTLStorageModeShared;
    id<MTLTexture> t = [device newTextureWithDescriptor:d];
    if (!t) return nil;
    t.label = @"Colour LUT";
    [t replaceRegion:MTLRegionMake3D(0, 0, 0, n, n, n) mipmapLevel:0 slice:0 withBytes:half.data() bytesPerRow:static_cast<NSUInteger>(n) * 8
        bytesPerImage:static_cast<NSUInteger>(n) * n * 8];
    return t;
}

bool wanted() {
    const char *r = std::getenv("PS2_GS_RENDERER");
    return r && std::strcmp(r, "hw") == 0;
}

NSURL *archive_url() {
    NSArray<NSURL *> *dirs = [[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask];
    if (!dirs.count) return nil;
    NSURL *dir = [dirs.firstObject URLByAppendingPathComponent:@"GT4" isDirectory:true];
    [[NSFileManager defaultManager] createDirectoryAtURL:dir withIntermediateDirectories:true attributes:nil error:nil];
    // The source's hash is in the name: a changed shader never meets an archive built from the old one.
    return [dir URLByAppendingPathComponent:[NSString stringWithFormat:@"hw-metal-%016lx.archive", static_cast<unsigned long>(kSource.hash)]];
}

id<MTLRenderPipelineState> make_pipeline(id<MTLLibrary> lib, NSString *fragment, MTLPixelFormat format, id<MTLBinaryArchive> archive, bool fresh) {
    MTLRenderPipelineDescriptor *d = [[MTLRenderPipelineDescriptor alloc] init];
    d.label = fragment;
    d.vertexFunction = [lib newFunctionWithName:@"picture_vs"];
    d.fragmentFunction = [lib newFunctionWithName:fragment];
    d.colorAttachments[0].pixelFormat = format;
    if (archive) d.binaryArchives = @[ archive ];
    NSError *error = nil;
    id<MTLRenderPipelineState> pso = [g->device newRenderPipelineStateWithDescriptor:d error:&error];
    if (!pso) {
        std::fprintf(stderr, "[hw] pipeline %s: %s\n", fragment.UTF8String, error.localizedDescription.UTF8String);
        return nil;
    }
    if (archive && fresh && ![archive addRenderPipelineFunctionsWithDescriptor:d error:&error])
        std::fprintf(stderr, "[hw] archive %s: %s\n", fragment.UTF8String, error.localizedDescription.UTF8String);
    return pso;
}

// On a worker thread: the library from source, then the pipelines, through the binary archive.
void build_pipelines() {
    @autoreleasepool {
        NSError *error = nil;
        MTLCompileOptions *options = [[MTLCompileOptions alloc] init];
        id<MTLLibrary> lib = [g->device newLibraryWithSource:kSource options:options error:&error];
        if (!lib) {
            std::fprintf(stderr, "[hw] MSL: %s\n", error.localizedDescription.UTF8String);
            return;
        }
        NSURL *url = archive_url();
        const bool existed = url && [[NSFileManager defaultManager] fileExistsAtPath:url.path];
        MTLBinaryArchiveDescriptor *ad = [[MTLBinaryArchiveDescriptor alloc] init];
        if (existed) ad.url = url;
        id<MTLBinaryArchive> archive = [g->device newBinaryArchiveWithDescriptor:ad error:&error];
        if (!archive && existed) {
            // A file that does not load: start another.
            ad.url = nil;
            archive = [g->device newBinaryArchiveWithDescriptor:ad error:&error];
        }
        const bool fresh = archive && !(existed && ad.url);
        g->readout_rgba = make_pipeline(lib, @"readout_fs", MTLPixelFormatRGBA8Unorm, archive, fresh);
        g->scene_rgba = make_pipeline(lib, @"scene_fs", MTLPixelFormatRGBA8Unorm, archive, fresh);
        g->fit_bgra = make_pipeline(lib, @"fit_fs", MTLPixelFormatBGRA8Unorm, archive, fresh);
        g->fit_fx_bgra = make_pipeline(lib, @"fit_fx_fs", MTLPixelFormatBGRA8Unorm, archive, fresh);
        g->fit_lin_f16 = make_pipeline(lib, @"fit_lin_fs", MTLPixelFormatRGBA16Float, archive, fresh);
        g->fit_fx_f16 = make_pipeline(lib, @"fit_fx_fs", MTLPixelFormatRGBA16Float, archive, fresh);
        g->down_bgra = make_pipeline(lib, @"down_fs", MTLPixelFormatBGRA8Unorm, archive, fresh);
        g->bloom_pre = make_pipeline(lib, @"bloom_pre_fs", MTLPixelFormatRGBA16Float, archive, fresh);
        g->bloom_down = make_pipeline(lib, @"bloom_down_fs", MTLPixelFormatRGBA16Float, archive, fresh);
        g->bloom_up = make_pipeline(lib, @"bloom_up_fs", MTLPixelFormatRGBA16Float, archive, fresh);
        g->movie_deint = make_pipeline(lib, @"movie_deint_fs", MTLPixelFormatRGBA8Unorm, archive, fresh);
        g->movie_scale = make_pipeline(lib, @"movie_scale_fs", MTLPixelFormatRGBA8Unorm, archive, fresh);
        const bool all = g->readout_rgba && g->scene_rgba && g->fit_bgra && g->fit_fx_bgra && g->fit_lin_f16 && g->fit_fx_f16 && g->down_bgra && g->bloom_pre && g->bloom_down &&
                         g->bloom_up && g->movie_deint && g->movie_scale;
        if (fresh && archive && url && all) {
            if (![archive serializeToURL:url error:&error]) std::fprintf(stderr, "[hw] archive save: %s\n", error.localizedDescription.UTF8String);
        }
        g->built = all;
    }
}

bool pipelines_ready(bool wait) {
    if (!g || !g->ready) return false;
    if (dispatch_group_wait(g->ready, wait ? DISPATCH_TIME_FOREVER : DISPATCH_TIME_NOW) != 0) return false;
    return g->built;
}

id<MTLTexture> texture(MTLPixelFormat format, std::uint32_t w, std::uint32_t h, MTLTextureUsage usage, MTLStorageMode storage) {
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:w height:h mipmapped:false];
    d.usage = usage;
    d.storageMode = storage;
    return [g->device newTextureWithDescriptor:d];
}

MTLRenderPassDescriptor *pass_to(id<MTLTexture> target, MTLLoadAction load) {
    MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
    p.colorAttachments[0].texture = target;
    p.colorAttachments[0].loadAction = load;
    p.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
    p.colorAttachments[0].storeAction = MTLStoreActionStore;
    return p;
}

// A pass of one full-screen triangle over `to` (the viewport), reading `a` (and `b`), with the fragment bytes.
void draw_picture(id<MTLCommandBuffer> cb, id<MTLRenderPipelineState> pso, id<MTLTexture> a, id<MTLTexture> b, id<MTLTexture> to, MTLLoadAction load, MTLViewport view,
                  const void *bytes, NSUInteger length, NSString *label) {
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(to, load)];
    enc.label = label;
    [enc setViewport:view];
    [enc setRenderPipelineState:pso];
    [enc setFragmentTexture:a atIndex:0];
    [enc setFragmentTexture:b ? b : a atIndex:1];
    [enc setFragmentBytes:bytes length:length atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
}

// The bloom's passes (#332) on `src`, into `b` (made or remade when the size changes): threshold and take down by area to 1/4 of a picture of
// `for_w` x `for_h` (`src`'s own size when 0; MetalFX's output size when `src` is its input, #349), two dual-filter downsamples to 1/8 and 1/16,
// then up again, mixing each level with the one below. Five passes of at most a quarter of the picture's pixels (0.17-0.20 ms at 1080p with the
// window pass, measured in #332), once per game frame and only while the bloom is on.
void bloom_encode(id<MTLCommandBuffer> cb, id<MTLTexture> src, BloomTex &b, std::uint32_t for_w = 0, std::uint32_t for_h = 0) {
    if (!for_w || !for_h) for_w = static_cast<std::uint32_t>(src.width), for_h = static_cast<std::uint32_t>(src.height);
    const std::uint32_t w1 = std::max(1u, (for_w + 3) / 4), h1 = std::max(1u, (for_h + 3) / 4);
    const std::uint32_t w2 = std::max(1u, (w1 + 1) / 2), h2 = std::max(1u, (h1 + 1) / 2), w3 = std::max(1u, (w2 + 1) / 2), h3 = std::max(1u, (h2 + 1) / 2);
    const std::uint32_t ws[5] = {w1, w2, w3, w2, w1}, hs[5] = {h1, h2, h3, h2, h1};
    for (int i = 0; i < 5; ++i)
        if (!b.t[i] || b.t[i].width != ws[i] || b.t[i].height != hs[i])
            b.t[i] = texture(MTLPixelFormatRGBA16Float, ws[i], hs[i], MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);
    auto view = [&](int i) { return MTLViewport{0, 0, double(ws[i]), double(hs[i]), 0, 1}; };
    const float k[2] = {static_cast<float>(double(src.width) / w1), static_cast<float>(double(src.height) / h1)};
    draw_picture(cb, g->bloom_pre, src, nil, b.t[0], MTLLoadActionDontCare, view(0), k, sizeof k, @"Bloom threshold");
    draw_picture(cb, g->bloom_down, b.t[0], nil, b.t[1], MTLLoadActionDontCare, view(1), k, sizeof k, @"Bloom down 1/8");
    draw_picture(cb, g->bloom_down, b.t[1], nil, b.t[2], MTLLoadActionDontCare, view(2), k, sizeof k, @"Bloom down 1/16");
    draw_picture(cb, g->bloom_up, b.t[2], b.t[1], b.t[3], MTLLoadActionDontCare, view(3), k, sizeof k, @"Bloom up 1/8");
    draw_picture(cb, g->bloom_up, b.t[3], b.t[0], b.t[4], MTLLoadActionDontCare, view(4), k, sizeof k, @"Bloom up 1/4");
}

// The window pass: `picture` fitted into `view` of `to` with the overlay over it. When `graded`, through the colour LUT when one is set with an
// amount above 0 (#246), the saturation and the contrast when they are not 100 % (#253, #333) and the effects above 0 (#252), with `lines` the display's height in GS
// lines and `frame` the grain's seed, and `bloom` the glow of the picture (#332, nil when it was made with the bloom off); with none of them on it is the plain `fit_fs` pass, bound as before any of them existed.
void fit_pass(id<MTLCommandBuffer> cb, id<MTLTexture> picture, id<MTLTexture> overlay, const std::uint32_t osize[2], id<MTLTexture> to, MTLViewport view, NSString *label,
              bool graded, std::uint32_t lines, std::uint32_t frame, id<MTLTexture> bloom = nil) {
    id<MTLTexture> lut = nil;
    FxArgs args{};
    bool on = false;
    if (graded) {
        std::lock_guard<std::mutex> lock(grade.mutex);
        const float amount = grade.amount.load(std::memory_order_relaxed);
        args.saturation = grade.saturation.load(std::memory_order_relaxed);
        args.contrast = grade.contrast.load(std::memory_order_relaxed);
        args.sharpen = grade.sharpen.load(std::memory_order_relaxed);
        args.vignette = grade.vignette.load(std::memory_order_relaxed);
        args.grain = grade.grain.load(std::memory_order_relaxed);
        args.crt = grade.crt.load(std::memory_order_relaxed);
        if (bloom) args.bloom = grade.bloom.load(std::memory_order_relaxed);  // a picture shown without its glow (the bloom was off when it was made) shows none
        if (grade.texture && amount > 0.0f) {
            lut = grade.texture;
            args.has_lut = 1;
            for (int c = 0; c < 3; ++c) args.domain_min[c] = grade.domain_min[c], args.domain_scale[c] = grade.domain_scale[c];
            args.last = static_cast<float>(grade.texture.width - 1);
            args.amount = amount;
        }
        on = args.has_lut || args.saturation != 1.0f || args.contrast != 1.0f || args.sharpen > 0.0f || args.vignette > 0.0f || args.grain > 0.0f || args.crt > 0.0f ||
             args.bloom > 0.0f;
        if (on && !lut) {
            if (!grade.none) grade.none = lut_texture(g->device, std::vector<std::uint16_t>(4, 0), 1);
            lut = grade.none;
        }
    }
    const bool linear = to.pixelFormat == MTLPixelFormatRGBA16Float;  // #330
    if (linear) {
        on = true;
        args.linear = 1;
        args.headroom = g->headroom.load(std::memory_order_relaxed);
        args.hdr = graded ? grade.hdr.load(std::memory_order_relaxed) : 0.0f;
        if (!lut) {
            std::lock_guard<std::mutex> lock(grade.mutex);
            if (!grade.none) grade.none = lut_texture(g->device, std::vector<std::uint16_t>(4, 0), 1);
            lut = grade.none;
        }
    }
    if (!on) {
        draw_picture(cb, g->fit_bgra, picture, overlay, to, MTLLoadActionClear, view, osize, sizeof(std::uint32_t) * 2, label);
        return;
    }
    args.view[0] = static_cast<float>(view.width), args.view[1] = static_cast<float>(view.height);
    args.lines = static_cast<float>(std::max(1u, lines));
    args.frame = frame;
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(to, MTLLoadActionClear)];
    enc.label = label;
    [enc setViewport:view];
    [enc setRenderPipelineState:linear ? g->fit_fx_f16 : g->fit_fx_bgra];
    [enc setFragmentTexture:picture atIndex:0];
    [enc setFragmentTexture:overlay ? overlay : picture atIndex:1];
    [enc setFragmentTexture:lut atIndex:2];
    [enc setFragmentTexture:bloom ? bloom : picture atIndex:3];  // never read at bloom 0
    [enc setFragmentBytes:osize length:sizeof(std::uint32_t) * 2 atIndex:0];
    [enc setFragmentBytes:&args length:sizeof args atIndex:1];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
}

// The first picture pixel (on one axis) whose centre falls at or after GS coordinate v, with `s` picture pixels per GS pixel: the same rule as
// the targets, where target pixel X belongs to GS pixel floor((X + 0.5) / scale).
std::uint32_t edge(double v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); }

// The size of the read-out of `d` at the targets' scale. A field at the field mode's vertical scale (#126, hwdraw::field_rows) has a picture row per target row; otherwise
// a field's rows are shown twice, so a field and a progressive frame have the same picture size.
void picture_size(const DisplaySource &d, std::uint32_t &W, std::uint32_t &H) {
    double sx = 1.0, sy = 1.0;
    hwdraw::scale(sx, sy);
    W = std::max(1u, edge(d.width, sx));
    H = std::max(1u, d.halved && hwdraw::field_rows() ? edge((d.height + 1) / 2, sy) : edge(d.height, sy));
}

// The PCRTC read-out into the slot's picture at the internal scale (#87). Each page of the read rectangle comes from the colour target that
// owns it (#80), sampled at the scale, or from GS memory (decoded at 1x into the staging texture) when GS memory has its newest contents. A
// page owned by a target whose layout does not match the read-out (another page size, a base inside a page, past the texture) is shown from
// GS memory and counted: a game run keeps GS memory current there while the CPU rasteriser still draws (#59).
id<MTLTexture> read_out(id<MTLCommandBuffer> cb, Slot &slot, const DisplaySource &d, std::uint32_t &W, std::uint32_t &H) {
    using namespace hwpages;
    double sx = 1.0, sy = 1.0;
    hwdraw::scale(sx, sy);
    const std::uint32_t fy = d.halved ? 2u : 1u;
    const std::uint32_t w = d.width, hs = (d.height + fy - 1) / fy;  // the buffer rows the read-out shows
    // A field at the field mode's vertical scale (#126): one picture row per target row, no line doubling.
    const bool rows = d.halved && hwdraw::field_rows();
    picture_size(d, W, H);
    if (!slot.picture || slot.picture.width != W || slot.picture.height != H)
        slot.picture = texture(MTLPixelFormatRGBA8Unorm, W, H, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);

    struct Piece {
        std::uint32_t x0, y0, x1, y1;  // GS pixels of the buffer, inclusive
        id<MTLTexture> tex;            // a target, or nil for GS memory
        double ox, oy;                 // where the buffer's pixel (0, 0) is in the target, in its GS pixels
    };
    std::vector<Piece> pieces;
    std::uint32_t pw, ph;
    page_dims(d.psm, pw, ph);
    const std::uint32_t pr = per_row(d.bw, pw);
    const std::uint32_t gx1 = d.dbx + w - 1, gy1 = d.dby + hs - 1;
    bool memory_pages = false;
    bool bottom = false;  // a target of the read-out was last drawn as the bottom field
    std::uint64_t written = 0;  // the newest frame command buffer that wrote a target of the read-out
    ReadoutStats &st = g->readouts;
    ++st.readouts;
    for (std::uint32_t r = d.dby / ph; r <= gy1 / ph; ++r)
        for (std::uint32_t col = d.dbx / pw; col <= gx1 / pw; ++col) {
            Piece pc{std::max(col * pw, d.dbx), std::max(r * ph, d.dby), std::min(col * pw + pw - 1, gx1), std::min(r * ph + ph - 1, gy1), nil, 0.0, 0.0};
            const std::uint32_t page = static_cast<std::uint32_t>((static_cast<std::uint64_t>(d.bp) / 32 + col + static_cast<std::uint64_t>(r) * pr) % kPages);
            hwdraw::PageTarget t;
            if (d.bp % 32 == 0 && hwdraw::page_target(page, t)) {
                std::uint32_t tpw, tph;
                page_dims(t.psm, tpw, tph);
                bool usable = t.bp % 32 == 0 && tpw == pw && tph == ph;
                if (usable) {
                    // The page's place in the target: its logical page there, from the target's own base.
                    const std::uint32_t logical = (page + kPages - (t.bp / 32) % kPages) % kPages, tpr = per_row(t.bw, pw);
                    const std::uint32_t tx = (logical % tpr) * pw, ty = (logical / tpr) * ph;
                    usable = tx + pw <= t.w1 && ty + ph <= t.h1;
                    if (usable) {
                        pc.tex = t.tex;
                        bottom = bottom || t.bottom;
                        written = std::max(written, t.written);
                        pc.ox = static_cast<double>(tx) - static_cast<double>(col * pw);
                        pc.oy = static_cast<double>(ty) - static_cast<double>(r * ph);
                    }
                }
                if (usable) ++st.from_targets;
                else ++st.unusable;
            } else {
                ++st.from_memory;
            }
            memory_pages = memory_pages || !pc.tex;
            pieces.push_back(pc);
        }

    if (memory_pages) {
        // GS memory at 1x, as the CPU path reads it out, for the pieces no target has.
        if (!slot.stage || slot.stage.width != w || slot.stage.height != hs) slot.stage = texture(MTLPixelFormatRGBA8Unorm, w, hs, MTLTextureUsageShaderRead, MTLStorageModeShared);
        g->stage_px.resize(static_cast<std::size_t>(w) * hs);
        for (const Piece &pc : pieces) {
            if (pc.tex) continue;
            for (std::uint32_t y = pc.y0; y <= pc.y1; ++y)
                for (std::uint32_t x = pc.x0; x <= pc.x1; ++x) {
                    std::uint32_t c = read_pixel(d.psm, d.bp, d.bw, x, y);
                    if (d.psm == PSMCT16 || d.psm == PSMCT16S) c = ((c & 0x1Fu) << 3) | ((c & 0x3E0u) << 6) | ((c & 0x7C00u) << 9);
                    g->stage_px[static_cast<std::size_t>(y - d.dby) * w + (x - d.dbx)] = c | 0xFF000000u;
                }
        }
        [slot.stage replaceRegion:MTLRegionMake2D(0, 0, w, hs) mipmapLevel:0 withBytes:g->stage_px.data() bytesPerRow:static_cast<NSUInteger>(w) * 4];
    }

    // The draws are on another queue, and Metal does not order the two (#371).
    st.waited += hwdraw::wait_written(cb, written);
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(slot.picture, MTLLoadActionClear)];
    enc.label = @"Read-out";
    [enc setViewport:MTLViewport{0.0, 0.0, double(W), double(H), 0.0, 1.0}];
    [enc setRenderPipelineState:g->readout_rgba];
    const double ys = rows ? sy : sy * fy;  // picture rows per buffer row
    // The bottom field of a field at the field mode's scale is shown half a field row lower, where a CRT shows it (#126): the game draws it with its scene half a row
    // higher (XYOFFSET's OFY a half row on), so the two fields then show one picture at the same place and no weave is needed.
    const double shift = rows && bottom ? 0.5 : 0.0;
    for (const Piece &pc : pieces) {
        const double rx0 = pc.x0 - d.dbx, ry0 = pc.y0 - d.dby;
        const std::uint32_t X0 = std::min(edge(rx0, sx), W), X1 = std::min(edge(pc.x1 - d.dbx + 1.0, sx), W);
        const std::uint32_t Y0 = std::min(edge(ry0, ys), H), Y1 = std::min(edge(pc.y1 - d.dby + 1.0, ys), H);
        if (X1 <= X0 || Y1 <= Y0) continue;
        struct {
            float origin[2], k[2];
        } args;
        if (pc.tex) {
            // Picture pixel X shows buffer x = dbx + (X + 0.5) / sx, which is target texel floor((x + ox) * sx).
            args = {{static_cast<float>((d.dbx + pc.ox) * sx), static_cast<float>((d.dby + pc.oy - shift) * sy)}, {1.0f, rows ? 1.0f : 1.0f / static_cast<float>(fy)}};
            [enc setFragmentTexture:pc.tex atIndex:0];
        } else {
            args = {{0.0f, static_cast<float>(-shift)}, {static_cast<float>(1.0 / sx), static_cast<float>(1.0 / ys)}};
            [enc setFragmentTexture:slot.stage atIndex:0];
        }
        [enc setFragmentBytes:&args length:sizeof args atIndex:0];
        [enc setScissorRect:MTLScissorRect{X0, Y0, X1 - X0, Y1 - Y0}];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    }
    [enc endEncoding];
    // The other direction (#372): the next draws into these targets, on their own queue, wait for the pass above.
    g->read_tex.clear();
    for (const Piece &pc : pieces)
        if (pc.tex && (g->read_tex.empty() || g->read_tex.back() != pc.tex)) g->read_tex.push_back(pc.tex);
    hwdraw::note_read(cb, g->read_tex.data(), g->read_tex.size());
    g->read_tex.clear();
    return slot.picture;
}

// The fields of a movie the read-out of `src` shows (#154), 0 when it is not one; PS2_NO_MOVIE=1 reads such fields out as before.
int movie_fields(const DisplaySource &src, movie::Field (&f)[4]) {
    static const bool off = std::getenv("PS2_NO_MOVIE") != nullptr;
    return off ? 0 : movie::fields(src, f);
}

// A movie shown field by field (#154): the fields `movie::fields` returned (newest first) as textures, uploading the ones not there yet, then the
// deinterlaced picture (field width x twice its height) scaled to out_w x out_h with Lanczos-3, into `slot`'s textures. Runs where the read-out
// would: the slot is not in flight.
id<MTLTexture> movie_picture(id<MTLCommandBuffer> cb, Slot &slot, const movie::Field *f, int n, std::uint32_t out_w, std::uint32_t out_h) {
    id<MTLTexture> tex[4] = {};
    for (int i = 0; i < n; ++i) {
        int at = -1;
        for (int j = 0; j < 8; ++j)
            if (g->movie_fields[j] && g->movie_serial[j] == f[i].serial && g->movie_fields[j].width == f[i].width && g->movie_fields[j].height == f[i].height) at = j;
        if (at < 0) {
            at = static_cast<int>(g->movie_uploads++ % 8);
            if (!g->movie_fields[at] || g->movie_fields[at].width != f[i].width || g->movie_fields[at].height != f[i].height)
                g->movie_fields[at] = texture(MTLPixelFormatRGBA8Unorm, f[i].width, f[i].height, MTLTextureUsageShaderRead, MTLStorageModeShared);
            [g->movie_fields[at] replaceRegion:MTLRegionMake2D(0, 0, f[i].width, f[i].height) mipmapLevel:0 withBytes:f[i].rgba bytesPerRow:f[i].width * 4u];
            g->movie_serial[at] = f[i].serial;
        }
        tex[i] = g->movie_fields[at];
    }
    const std::uint32_t fw = f[0].width, fh = f[0].height * 2;
    if (!g->movie_frame || g->movie_frame.width != fw || g->movie_frame.height != fh)
        g->movie_frame = texture(MTLPixelFormatRGBA8Unorm, fw, fh, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);
    if (!slot.movie_mid || slot.movie_mid.width != out_w || slot.movie_mid.height != fh)
        slot.movie_mid = texture(MTLPixelFormatRGBA8Unorm, out_w, fh, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);
    if (!slot.movie_out || slot.movie_out.width != out_w || slot.movie_out.height != out_h)
        slot.movie_out = texture(MTLPixelFormatRGBA8Unorm, out_w, out_h, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);

    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(g->movie_frame, MTLLoadActionDontCare)];
    enc.label = @"Movie deinterlace";
    [enc setViewport:MTLViewport{0, 0, double(fw), double(fh), 0, 1}];
    [enc setRenderPipelineState:g->movie_deint];
    for (int i = 0; i < 4; ++i) [enc setFragmentTexture:tex[i] ? tex[i] : tex[0] atIndex:static_cast<NSUInteger>(i)];
    const struct {
        std::uint32_t parity, n;
    } deint{static_cast<std::uint32_t>(f[0].parity), static_cast<std::uint32_t>(n)};
    [enc setFragmentBytes:&deint length:sizeof deint atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];

    struct {
        float k;
        std::uint32_t vertical;
    } across{static_cast<float>(double(fw) / out_w), 0u}, down{static_cast<float>(double(fh) / out_h), 1u};
    draw_picture(cb, g->movie_scale, g->movie_frame, nil, slot.movie_mid, MTLLoadActionDontCare, MTLViewport{0, 0, double(out_w), double(fh), 0, 1}, &across, sizeof across,
                 @"Movie scale across");
    draw_picture(cb, g->movie_scale, slot.movie_mid, nil, slot.movie_out, MTLLoadActionDontCare, MTLViewport{0, 0, double(out_w), double(out_h), 0, 1}, &down, sizeof down,
                 @"Movie scale down");
    return slot.movie_out;
}

// The window pass's copy of the menu overlay, refreshed when the runner changed it; nil and a zero size when there is none.
id<MTLTexture> overlay_for(DispSlot &slot, std::uint32_t size[2]) {
    std::lock_guard<std::mutex> lock(g->overlay_mutex);
    size[0] = g->overlay_w, size[1] = g->overlay_h;
    if (!g->overlay_w) return nil;
    if (slot.overlay_gen != g->overlay_gen) {
        if (!slot.overlay || slot.overlay.width != g->overlay_w || slot.overlay.height != g->overlay_h)
            slot.overlay = texture(MTLPixelFormatRGBA8Unorm, g->overlay_w, g->overlay_h, MTLTextureUsageShaderRead, MTLStorageModeShared);
        [slot.overlay replaceRegion:MTLRegionMake2D(0, 0, g->overlay_w, g->overlay_h) mipmapLevel:0 withBytes:g->overlay_px.data()
                        bytesPerRow:static_cast<NSUInteger>(g->overlay_w) * 4];
        slot.overlay_gen = g->overlay_gen;
    }
    return slot.overlay;
}

void finish(id<MTLCommandBuffer> cb) {
    Backend *b = g;
    [cb addCompletedHandler:^(id<MTLCommandBuffer> done) {
        if (done.status == MTLCommandBufferStatusError) std::fprintf(stderr, "[hw] command buffer: %s\n", done.error.localizedDescription.UTF8String);
        gpu_span(done, GpuWork::Window);
        const double ms = (done.GPUEndTime - done.GPUStartTime) * 1000.0;
        if (ms > 0) {
            double old = b->gpu_ms.load();
            while (!b->gpu_ms.compare_exchange_weak(old, old + ms)) {}
        }
        b->frames.fetch_add(1);
        dispatch_semaphore_signal(b->in_flight);
    }];
}

// MetalFX on this device's own queue, so the command buffer that draws the picture also scales it.
bool prepare_fx(std::uint32_t in_w, std::uint32_t in_h, std::uint32_t out_w, std::uint32_t out_h) {
    if (g->fx_refused || ![MTLFXSpatialScalerDescriptor supportsDevice:g->device]) return false;
    if (g->scaler && g->fx_in_w == in_w && g->fx_in_h == in_h && g->fx_out_w == out_w && g->fx_out_h == out_h) return true;
    g->scaler = nil;
    g->fx_in = nil;
    MTLFXSpatialScalerDescriptor *d = [[MTLFXSpatialScalerDescriptor alloc] init];
    d.inputWidth = in_w;
    d.inputHeight = in_h;
    d.outputWidth = out_w;
    d.outputHeight = out_h;
    d.colorTextureFormat = MTLPixelFormatRGBA8Unorm;
    d.outputTextureFormat = MTLPixelFormatBGRA8Unorm;
    // The GS writes display-referred values straight to a non-sRGB drawable.
    d.colorProcessingMode = MTLFXSpatialScalerColorProcessingModePerceptual;
    id<MTLFXSpatialScaler> scaler = [d newSpatialScalerWithDevice:g->device];
    if (!scaler) {
        std::fprintf(stderr, "[hw] MetalFX refused %ux%u -> %ux%u\n", in_w, in_h, out_w, out_h);
        // Sizes that fail once fail every frame: stop asking until the window changes.
        return false;
    }
    g->scaler = scaler;
    g->fx_in_w = in_w;
    g->fx_in_h = in_h;
    g->fx_out_w = out_w;
    g->fx_out_h = out_h;
    std::fprintf(stderr, "[hw] MetalFX %ux%u -> %ux%u\n", in_w, in_h, out_w, out_h);
    return true;
}

// The display link runs on a thread of its own with its run loop (#61): the render thread, the emulation and the main thread never wait for the
// display. 60 Hz is asked for whatever the panel does (a ProMotion display ticks at 60), the game's own rate.
void start_display_link(CAMetalLayer *layer) {
    if (g->link_started) return;
    g->link_started = true;
    GT4DisplayDelegate *delegate = [[GT4DisplayDelegate alloc] init];
    g->delegate = delegate;
    NSThread *thread = [[NSThread alloc] initWithBlock:^{
        @autoreleasepool {
            CAMetalDisplayLink *link = [[CAMetalDisplayLink alloc] initWithMetalLayer:layer];
            link.delegate = delegate;
            link.preferredFrameLatency = 2;
            link.preferredFrameRateRange = CAFrameRateRangeMake(60, 60, 60);
            [link addToRunLoop:[NSRunLoop currentRunLoop] forMode:NSRunLoopCommonModes];
            g->link = link;
        }
        [[NSRunLoop currentRunLoop] run];
    }];
    thread.name = @"GT4 display link";
    thread.qualityOfService = NSQualityOfServiceUserInteractive;
    [thread start];
}

std::int64_t now_ns() { return std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now().time_since_epoch()).count(); }

// Ticks are arriving: the window is on screen. A window that is hidden, minimised or covered gets none.
bool display_alive() {
    const std::int64_t last = g->last_tick_ns.load(std::memory_order_relaxed);
    return last && now_ns() - last < 250 * 1000000;
}

// One presented frame: the time since the previous one, in whole milliseconds, is the pacing histogram (a steady 60 fps is all in 16-17, a
// repeated frame lands at 33).
void record_presented(Backend *b, double presented) {
    if (presented <= 0.0) {
        b->system_dropped.fetch_add(1);
        return;
    }
    std::lock_guard<std::mutex> lock(b->presented_mutex);
    if (b->last_presented > 0.0) {
        const int ms = std::clamp(static_cast<int>((presented - b->last_presented) * 1000.0), 0, kPacingBuckets - 1);
        b->hist[ms].fetch_add(1);
    }
    b->last_presented = presented;
}

// The headroom of the main screen (#330): above SDR white as a multiple of it. Both values are 1 on a display without EDR.
void screen_headroom(float &now, float &most) {
    NSScreen *screen = NSScreen.mainScreen ?: NSScreen.screens.firstObject;
    now = screen ? static_cast<float>(screen.maximumExtendedDynamicRangeColorComponentValue) : 1.0f;
    most = screen ? static_cast<float>(screen.maximumPotentialExtendedDynamicRangeColorComponentValue) : 1.0f;
}

void refresh_headroom(Backend *b) {
    float now = 1.0f, most = 1.0f;
    screen_headroom(now, most);
    b->headroom.store(std::max(now, 1.0f), std::memory_order_relaxed);
    b->headroom_max.store(std::max(most, 1.0f), std::memory_order_relaxed);
}

// The layer as the HDR option wants it (#330): RGBA16Float in the extended linear sRGB space with EDR content when the option is on and the display has
// headroom, else the SDR BGRA8 as before. Called with `g->mutex` held.
void apply_layer_mode() {
    if (!g->layer) return;
    refresh_headroom(g);
    const bool want = grade.hdr.load(std::memory_order_relaxed) > 0.0f && g->headroom_max.load(std::memory_order_relaxed) > 1.0f;
    if (want == g->layer_linear) return;
    CAMetalLayer *l = g->layer;
    if (want) {
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceExtendedLinearSRGB);
        l.pixelFormat = MTLPixelFormatRGBA16Float;
        l.wantsExtendedDynamicRangeContent = YES;
        l.colorspace = space;
        CGColorSpaceRelease(space);
    } else {
        l.wantsExtendedDynamicRangeContent = NO;
        l.colorspace = nil;
        l.pixelFormat = MTLPixelFormatBGRA8Unorm;
        g->headroom.store(1.0f, std::memory_order_relaxed);
    }
    g->layer_linear = want;
    std::fprintf(stderr, "[hw] window output: %s\n", want ? "HDR (RGBA16Float, extended linear)" : "SDR (BGRA8)");
}

}

bool init() {
    if (!wanted()) return false;
    if (g) return true;
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) {
            std::fprintf(stderr, "[hw] no Metal device\n");
            return false;
        }
        auto *b = new Backend;
        b->device = device;
        b->queue = [device newCommandQueue];
        b->queue.label = @"GS hardware renderer";
        // Shared storage: the arena writes in place, the GPU reads the same pages.
        b->gs_memory = [device newBufferWithLength:kGsMemoryBytes options:MTLResourceStorageModeShared];
        b->vertex_ring = [device newBufferWithLength:kVertexRingBytes options:MTLResourceStorageModeShared];
        b->gs_memory.label = @"GS local memory";
        b->vertex_ring.label = @"Vertex ring";
        b->in_flight = dispatch_semaphore_create(kFramesInFlight);
        b->disp_inflight = dispatch_semaphore_create(kFramesInFlight);
        b->ready = dispatch_group_create();
        g = b;
        {
            std::lock_guard<std::mutex> lock(grade.mutex);
            if (!grade.pending.empty()) {
                grade.texture = lut_texture(device, grade.pending, grade.size);
                grade.pending.clear();
                grade.pending.shrink_to_fit();
            }
        }
        dispatch_group_async(b->ready, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ build_pipelines(); });
        std::fprintf(stderr, "[hw] Metal renderer on %s\n", device.name.UTF8String);
    }
    return true;
}

bool active() { return g != nullptr; }

bool attach_surface(void *layer, std::uint32_t width, std::uint32_t height) {
    if (!g || !layer) return false;
    std::lock_guard<std::mutex> lock(g->mutex);
    CAMetalLayer *l = (__bridge CAMetalLayer *)layer;
    l.device = g->device;
    l.pixelFormat = MTLPixelFormatBGRA8Unorm;
    l.framebufferOnly = YES;
    l.drawableSize = CGSizeMake(width, height);
    l.maximumDrawableCount = 3;
    g->layer = l;
    g->surface_w = width;
    g->surface_h = height;
    g->layer_linear = false;
    apply_layer_mode();
    start_display_link(l);
    return true;
}

void resize_surface(std::uint32_t width, std::uint32_t height) {
    if (!g) return;
    std::lock_guard<std::mutex> lock(g->mutex);
    g->surface_w = width;
    g->surface_h = height;
    if (g->layer) g->layer.drawableSize = CGSizeMake(width, height);
    g->fx_refused = false;
}

bool has_surface() { return g && g->layer && g->surface_w && g->surface_h; }

id<MTLDevice> device() { return g ? g->device : nil; }
id<MTLCommandQueue> queue() { return g ? g->queue : nil; }
id<MTLBuffer> vertex_ring_buffer() { return g ? g->vertex_ring : nil; }

std::uint8_t *gs_memory() { return g ? static_cast<std::uint8_t *>(g->gs_memory.contents) : nullptr; }
std::size_t gs_memory_bytes() { return kGsMemoryBytes; }
std::uint8_t *vertex_ring() { return g ? static_cast<std::uint8_t *>(g->vertex_ring.contents) : nullptr; }
std::size_t vertex_ring_bytes() { return kVertexRingBytes; }

// PS2_WIN_BENCH=n (#349): at the n-th present, each window-side stage timed alone on this frame's picture at the window's sizes, 200 times
// back to back in command buffers of ten (the GPU saturated, its clock up), as `window_pass` times the window pass; ms per run on stderr. Stage
// costs from windowed runs are not comparable between runs (the clock moves, and the game's, the frame's and the window's command buffers
// overlap on the GPU). The game stalls for the bench's second. PS2_WIN_BENCH_DUMP=<file> also writes the window pass of that frame as the tick
// draws it (raw BGRA at the window area's size, no overlay, grain seed 7): the frame gate never sees the window side, so two builds' dumps are
// compared with `cmp` (sync pipelines; the same present of the same state is the same picture).
void win_bench(Slot &slot, id<MTLTexture> picture, id<MTLTexture> presented, std::uint32_t vw, std::uint32_t vh, std::uint32_t lines, bool fx) {
    const auto time = [](const char *what, void (^encode)(id<MTLCommandBuffer>)) {
        constexpr int kGroup = 10, kGroups = 20;
        id<MTLCommandBuffer> warm = [g->queue commandBuffer];
        encode(warm);
        [warm commit];
        [warm waitUntilCompleted];
        id<MTLCommandBuffer> first = nil, last = nil;
        for (int i = 0; i < kGroups; ++i) {
            id<MTLCommandBuffer> cb = [g->queue commandBuffer];
            for (int j = 0; j < kGroup; ++j) encode(cb);
            [cb commit];
            if (!first) first = cb;
            last = cb;
        }
        [last waitUntilCompleted];
        std::fprintf(stderr, "[hw] PS2_WIN_BENCH %-44s %.3f ms\n", what, (last.GPUEndTime - first.GPUStartTime) * 1000.0 / (kGroup * kGroups));
    };
    const std::uint32_t W = static_cast<std::uint32_t>(picture.width), H = static_cast<std::uint32_t>(picture.height);
    std::fprintf(stderr, "[hw] PS2_WIN_BENCH picture %ux%u, window area %ux%u, MetalFX %s\n", W, H, vw, vh, fx ? "on" : "off");
    const MTLViewport full{0, 0, double(W), double(H), 0, 1}, view{0, 0, double(vw), double(vh), 0, 1};
    static const std::uint32_t zero = 0, no_overlay[2] = {0, 0};
    const std::uint32_t *osize = no_overlay;
    id<MTLTexture> copy = texture(MTLPixelFormatRGBA8Unorm, W, H, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);
    id<MTLTexture> to = texture(MTLPixelFormatBGRA8Unorm, vw, vh, MTLTextureUsageRenderTarget, MTLStorageModePrivate);
    time("weave (a copy without the previous field)",
         ^(id<MTLCommandBuffer> cb) { draw_picture(cb, g->scene_rgba, picture, nil, copy, MTLLoadActionDontCare, full, &zero, sizeof zero, @"Bench weave"); });
    if (const char *path = std::getenv("PS2_WIN_BENCH_DUMP")) {
        // The window pass as this frame's tick draws it (MetalFX's output and the glow `present` made), with the grain's seed 7, as raw BGRA.
        id<MTLTexture> out = texture(MTLPixelFormatBGRA8Unorm, vw, vh, MTLTextureUsageRenderTarget, MTLStorageModeShared);
        id<MTLCommandBuffer> cb = [g->queue commandBuffer];
        id<MTLTexture> bloom = grade.bloom.load() > 0.0f ? slot.bloom.out() : nil;
        fit_pass(cb, presented, nil, osize, out, view, @"Bench dump", true, lines, 7, bloom);
        [cb commit];
        [cb waitUntilCompleted];
        std::vector<std::uint8_t> px(static_cast<std::size_t>(vw) * vh * 4);
        [out getBytes:px.data() bytesPerRow:vw * 4 fromRegion:MTLRegionMake2D(0, 0, vw, vh) mipmapLevel:0];
        if (FILE *fp = std::fopen(path, "wb")) std::fwrite(px.data(), 1, px.size(), fp), std::fclose(fp);
    }
    id<MTLTexture> shown = picture;
    if (fx && g->scaler && slot.fx_out) {
        time("MetalFX", ^(id<MTLCommandBuffer> cb) {
            g->scaler.colorTexture = picture;
            g->scaler.outputTexture = slot.fx_out;
            g->scaler.inputContentWidth = W;
            g->scaler.inputContentHeight = H;
            [g->scaler encodeToCommandBuffer:cb];
        });
        shown = slot.fx_out;
    }
    static BloomTex glow, glow_output;  // the bench runs once
    if (shown != picture) {
        time("bloom from MetalFX's input (as made)", ^(id<MTLCommandBuffer> cb) { bloom_encode(cb, picture, glow, vw, vh); });
        time("bloom from MetalFX's output (before #349)", ^(id<MTLCommandBuffer> cb) { bloom_encode(cb, shown, glow_output); });
    } else {
        time("bloom", ^(id<MTLCommandBuffer> cb) { bloom_encode(cb, shown, glow); });
    }
    const auto fit = [&](const char *what) { time(what, ^(id<MTLCommandBuffer> cb) { fit_pass(cb, shown, nil, osize, to, view, @"Bench fit", true, lines, 7, glow.out()); }); };
    fit("window pass, effects as set");
    std::atomic<float> *knobs[] = {&grade.sharpen, &grade.bloom, &grade.amount, &grade.grain, &grade.crt, &grade.vignette, &grade.saturation, &grade.contrast};
    const char *names[] = {"window pass without sharpen", "window pass without bloom",    "window pass without the LUT",    "window pass without grain",
                           "window pass without CRT",     "window pass without vignette", "window pass without saturation", "window pass without contrast"};
    const float off[] = {0, 0, 0, 0, 0, 0, 1, 1};
    float was[8];
    for (int i = 0; i < 8; ++i) was[i] = knobs[i]->load();
    for (int i = 0; i < 8; ++i) {
        if (was[i] == off[i]) continue;
        knobs[i]->store(off[i]);
        fit(names[i]);
        knobs[i]->store(was[i]);
    }
    time("window pass, plain (no effects)", ^(id<MTLCommandBuffer> cb) { fit_pass(cb, shown, nil, osize, to, view, @"Bench fit", false, lines, 7, nil); });
}

bool present(const DisplaySource &src, float aspect, bool metalfx) {
    if (!has_surface() || !src.width || !src.height) return false;
    // A window nobody sees (no display ticks) costs nothing: no read-out, no wait for the GPU (#61).
    if (g->link_started && !display_alive()) return true;
    hwdraw::flush();
    @autoreleasepool {
        std::lock_guard<std::mutex> lock(g->mutex);
        // Waits for a frame of ours to finish on the GPU, never for the display.
        if (dispatch_semaphore_wait(g->in_flight, DISPATCH_TIME_NOW) != 0) {
            const std::uint64_t t0 = meters::now_ns();
            const bool late = dispatch_semaphore_wait(g->in_flight, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC)) != 0;
            meters::note_wait(meters::Wait::Semaphore, t0, "presents in flight");
            if (late) return false;
        }
        if (!pipelines_ready(false)) {
            // Still compiling: the display link shows black.
            dispatch_semaphore_signal(g->in_flight);
            return true;
        }
        id<MTLCommandBuffer> cb = [g->queue commandBuffer];
        cb.label = @"Frame";
        const std::uint32_t vw = std::max(1u, static_cast<std::uint32_t>(std::min(static_cast<float>(g->surface_w), static_cast<float>(g->surface_h) * aspect)));
        const std::uint32_t vh = std::max(1u, static_cast<std::uint32_t>(static_cast<float>(vw) / aspect));
        Slot &slot = g->slots[g->next_slot];
        g->next_slot = (g->next_slot + 1) % kFramesInFlight;
        // A tick that took this slot's picture three presents ago has committed its pass once it lets go of the mailbox (#115).
        { std::lock_guard<std::mutex> mail(g->mail_mutex); }
        std::uint32_t W = 0, H = 0;
        id<MTLTexture> shown = nil;
        // A movie shown field by field (#154): its deinterlaced picture, scaled to the window's picture area, instead of the read-out and the weave.
        movie::Field mf[4];
        const int mn = movie_fields(src, mf);
        if (mn) {
            shown = movie_picture(cb, slot, mf, mn, vw, vh);
            g->previous = shown;
            g->previous_halved = false;
        }
        id<MTLTexture> picture = shown ? nil : read_out(cb, slot, src, W, H);
        // The interlace weave: in field mode the previous read-out (the other field) is blended in, as the CPU path's copy_frame does.
        static const bool weave_off = std::getenv("PS2_NO_DEINTERLACE") != nullptr;
        // A field at the field mode's scale (#126) is a whole picture: no weave.
        const bool blend = !shown && src.halved && !hwdraw::field_rows() && g->previous_halved && g->previous && g->previous.width == W && g->previous.height == H && !weave_off;
        const std::uint32_t blend_arg = blend ? 1u : 0u;
        const MTLViewport full{0, 0, double(W), double(H), 0, 1};
        id<MTLTexture> fx_src = nil;  // MetalFX's input, when it scaled the picture
        if (!shown) {
            shown = picture;
            // MetalFX only upscales: a picture at the internal scale that already fills the window (or more) goes to the linear fit (#61's rule).
            if (metalfx && vw >= W && vh >= H && (vw > W || vh > H) && prepare_fx(W, H, vw, vh)) {
                // The picture at the internal size, scaled by MetalFX, all on this command buffer. MetalFX reads the read-out itself (#349): a weave
                // without the other field was a copy of it (the read-out's alpha is already 1). Only a field woven with the previous one goes
                // through `fx_in`, made the first time one is.
                fx_src = picture;
                if (blend || (picture.usage & g->scaler.colorTextureUsage) != g->scaler.colorTextureUsage) {
                    if (!g->fx_in)
                        g->fx_in =
                            texture(MTLPixelFormatRGBA8Unorm, W, H, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | g->scaler.colorTextureUsage, MTLStorageModePrivate);
                    draw_picture(cb, g->scene_rgba, picture, blend ? g->previous : nil, g->fx_in, MTLLoadActionDontCare, full, &blend_arg, sizeof blend_arg, @"Weave");
                    fx_src = g->fx_in;
                }
                if (!slot.fx_out || slot.fx_out.width != vw || slot.fx_out.height != vh)
                    slot.fx_out =
                        texture(MTLPixelFormatBGRA8Unorm, vw, vh, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | g->scaler.outputTextureUsage, MTLStorageModePrivate);
                g->scaler.colorTexture = fx_src;
                g->scaler.outputTexture = slot.fx_out;
                g->scaler.inputContentWidth = W;
                g->scaler.inputContentHeight = H;
                [g->scaler encodeToCommandBuffer:cb];
                shown = slot.fx_out;
            } else {
                if (blend) {
                    if (!slot.scene || slot.scene.width != W || slot.scene.height != H)
                        slot.scene = texture(MTLPixelFormatRGBA8Unorm, W, H, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);
                    draw_picture(cb, g->scene_rgba, picture, g->previous, slot.scene, MTLLoadActionDontCare, full, &blend_arg, sizeof blend_arg, @"Weave");
                    shown = slot.scene;
                }
                // Larger than its area in the window on both axes (and not MetalFX's case, which only upscales): taken down by area, after the read-out
                // and before the window pass (#329). Any other picture goes to the window pass as it is.
                if (W > vw && H > vh) {
                    if (!slot.down_out || slot.down_out.width != vw || slot.down_out.height != vh)
                        slot.down_out = texture(MTLPixelFormatBGRA8Unorm, vw, vh, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);
                    const float k[2] = {static_cast<float>(double(W) / vw), static_cast<float>(double(H) / vh)};
                    draw_picture(cb, g->down_bgra, shown, nil, slot.down_out, MTLLoadActionDontCare, MTLViewport{0, 0, double(vw), double(vh), 0, 1}, k, sizeof k,
                                 @"Area downscale");
                    shown = slot.down_out;
                }
            }
            g->previous = picture;
            g->previous_halved = src.halved;
        }
        // The glow of what the window will show (#332), only while the bloom is on: the picture alone when it is off. With MetalFX it is made from
        // MetalFX's input at the size of its output (#349): the same glow levels (a quarter of the window's area, then 1/8 and 1/16) from 2-5x fewer
        // texels, and the glow does not wait for MetalFX.
        id<MTLTexture> glow = nil;
        if (shown && grade.bloom.load(std::memory_order_relaxed) > 0.0f) {
            if (fx_src) bloom_encode(cb, fx_src, slot.bloom, vw, vh);
            else bloom_encode(cb, shown, slot.bloom);
            glow = slot.bloom.out();
        }
        finish(cb);
        [cb commit];
        static const long bench_at = std::getenv("PS2_WIN_BENCH") ? std::atol(std::getenv("PS2_WIN_BENCH")) : -1;
        static long presents = 0;
        if (presents++ == bench_at && picture) {
            [cb waitUntilCompleted];
            win_bench(slot, picture, shown, vw, vh, src.height, shown == slot.fx_out);
        }
        // Published after the commit: the display link's pass, committed later, runs after this frame on the queue. A picture no tick took yet is dropped.
        std::lock_guard<std::mutex> mail(g->mail_mutex);
        if (g->mail_full) g->dropped.fetch_add(1);
        g->mail = Shown{shown, aspect, ++g->mail_seq, src.height, glow};
        g->mail_full = true;
    }
    return true;
}

// One tick of the display (#61): the next picture the render thread published (#115), or the last one again when none waits, fitted into the
// drawable with the menu overlay over it. Cheap (one pass), on the display link's thread, and it never waits: with no free pass in flight the
// tick is skipped and counted, and the queue is left as it is.
void display_tick(CAMetalDisplayLinkUpdate *update) {
    Backend *b = g;
    if (!b) return;
    const std::int64_t tick_now = now_ns();
    const std::int64_t tick_prev = b->last_tick_ns.exchange(tick_now, std::memory_order_relaxed);
    if (tick_prev && tick_now - tick_prev < 100 * 1000000) {
        const double iv = static_cast<double>(tick_now - tick_prev), old = b->tick_ns.load(std::memory_order_relaxed);
        b->tick_ns.store(old > 0.0 ? old * 0.95 + iv * 0.05 : iv, std::memory_order_relaxed);
    }
    if (b->ticks.fetch_add(1) % 30 == 0 && b->layer_linear) refresh_headroom(b);
    { std::lock_guard<std::mutex> lock(b->tick_mutex); }
    b->tick_cv.notify_all();
    @autoreleasepool {
        id<CAMetalDrawable> drawable = update.drawable;
        if (!drawable) return;
        if (dispatch_semaphore_wait(b->disp_inflight, DISPATCH_TIME_NOW) != 0) {
            b->skipped.fetch_add(1);
            return;
        }
        // Held until the pass is committed: `present` does not draw into a slot while a tick may still be reading it.
        std::lock_guard<std::mutex> lock(b->mail_mutex);
        if (b->mail_full) {
            b->shown = b->mail;
            b->mail_full = false;
        } else if (b->shown.texture) {
            b->repeats.fetch_add(1);
        }
        const Shown &f = b->shown;
        id<MTLCommandBuffer> cb = [b->queue commandBuffer];
        cb.label = @"Window";
        if (!f.texture || !b->built) {
            // No picture yet: black, with the runner's overlay on it when it set one (#225).
            std::uint32_t osize[2] = {0, 0};
            id<MTLTexture> overlay = nil;
            DispSlot &slot = b->dslots[b->next_dslot];
            if (b->built && !f.texture) overlay = overlay_for(slot, osize);
            if (overlay) {
                b->next_dslot = (b->next_dslot + 1) % kFramesInFlight;
                if (!b->blank) {
                    b->blank = texture(MTLPixelFormatBGRA8Unorm, 1, 1, MTLTextureUsageShaderRead, MTLStorageModeShared);
                    const std::uint32_t black = 0xFF000000u;
                    [b->blank replaceRegion:MTLRegionMake2D(0, 0, 1, 1) mipmapLevel:0 withBytes:&black bytesPerRow:4];
                }
                const std::uint32_t sw = static_cast<std::uint32_t>(drawable.texture.width), sh = static_cast<std::uint32_t>(drawable.texture.height);
                const float aspect = static_cast<float>(osize[0]) / static_cast<float>(osize[1]);
                const std::uint32_t vw = std::max(1u, static_cast<std::uint32_t>(std::min(static_cast<float>(sw), static_cast<float>(sh) * aspect)));
                const std::uint32_t vh = std::max(1u, static_cast<std::uint32_t>(static_cast<float>(vw) / aspect));
                const MTLViewport view{
                    static_cast<double>((sw - std::min(vw, sw)) / 2), static_cast<double>((sh - std::min(vh, sh)) / 2), static_cast<double>(vw), static_cast<double>(vh), 0.0, 1.0};
                draw_picture(cb, drawable.texture.pixelFormat == MTLPixelFormatRGBA16Float ? b->fit_lin_f16 : b->fit_bgra, b->blank, overlay, drawable.texture, MTLLoadActionClear,
                             view, osize, sizeof osize, @"Notice");
            } else {
                id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(drawable.texture, MTLLoadActionClear)];
                enc.label = @"Clear";
                [enc endEncoding];
            }
        } else {
            const std::uint32_t sw = static_cast<std::uint32_t>(drawable.texture.width), sh = static_cast<std::uint32_t>(drawable.texture.height);
            const float aspect = f.aspect;
            const std::uint32_t vw = std::max(1u, static_cast<std::uint32_t>(std::min(static_cast<float>(sw), static_cast<float>(sh) * aspect)));
            const std::uint32_t vh = std::max(1u, static_cast<std::uint32_t>(static_cast<float>(vw) / aspect));
            const MTLViewport view{
                static_cast<double>((sw - std::min(vw, sw)) / 2), static_cast<double>((sh - std::min(vh, sh)) / 2), static_cast<double>(vw), static_cast<double>(vh), 0.0, 1.0};
            DispSlot &slot = b->dslots[b->next_dslot];
            b->next_dslot = (b->next_dslot + 1) % kFramesInFlight;
            std::uint32_t osize[2] = {0, 0};
            id<MTLTexture> overlay = overlay_for(slot, osize);
            fit_pass(cb, f.texture, overlay, osize, drawable.texture, view, @"Fit", true, f.lines, static_cast<std::uint32_t>(b->ticks.load(std::memory_order_relaxed)), f.bloom);
        }
        [cb addCompletedHandler:^(id<MTLCommandBuffer> done) {
            if (done.status == MTLCommandBufferStatusError) std::fprintf(stderr, "[hw] window pass: %s\n", done.error.localizedDescription.UTF8String);
            gpu_span(done, GpuWork::Window);
            dispatch_semaphore_signal(b->disp_inflight);
        }];
        [drawable addPresentedHandler:^(id<MTLDrawable> d) { record_presented(b, d.presentedTime); }];
        [cb presentDrawable:drawable];
        [cb commit];
    }
}

DisplayClock display_clock() {
    DisplayClock c;
    if (!g) return c;
    c.ticks = g->ticks.load();
    const double iv = g->tick_ns.load(std::memory_order_relaxed);
    c.hz = g->link_started && display_alive() && iv > 0.0 ? 1e9 / iv : 0.0;
    return c;
}

bool wait_display_tick(std::uint64_t after, int timeout_ms) {
    if (!g) return false;
    std::unique_lock<std::mutex> lock(g->tick_mutex);
    return g->tick_cv.wait_for(lock, std::chrono::milliseconds(timeout_ms), [&] { return g->ticks.load() > after; });
}

PresentPacing present_pacing() {
    PresentPacing out;
    if (!g) return out;
    out.ticks = g->ticks.load();
    out.repeats = g->repeats.load();
    out.dropped = g->dropped.load();
    out.skipped = g->skipped.load();
    out.system_dropped = g->system_dropped.load();
    for (int i = 0; i < kPacingBuckets; ++i) out.histogram[i] = g->hist[i].load();
    return out;
}

bool display(const DisplaySource &src, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height, bool compose) {
    if (!g || !src.width || !src.height) return false;
    if (!pipelines_ready(true)) return false;
    bool done = false;
    @autoreleasepool {
        std::lock_guard<std::mutex> lock(g->mutex);
        dispatch_semaphore_wait(g->in_flight, DISPATCH_TIME_FOREVER);
        id<MTLCommandBuffer> cb = [g->queue commandBuffer];
        cb.label = @"Display copy";
        id<MTLTexture> picture = nil;
        std::uint32_t W = 0, H = 0;
        if (compose) {
            // A movie (#154): its picture at the size the read-out would have.
            movie::Field mf[4];
            if (const int mn = movie_fields(src, mf)) {
                picture_size(src, W, H);
                picture = movie_picture(cb, g->slots[kFramesInFlight], mf, mn, W, H);
            } else {
                picture = read_out(cb, g->slots[kFramesInFlight], src, W, H);
            }
        } else if (g->previous) {
            picture = g->previous;
            W = static_cast<std::uint32_t>(picture.width), H = static_cast<std::uint32_t>(picture.height);
        }
        if (!picture) {
            dispatch_semaphore_signal(g->in_flight);
            return false;
        }
        const NSUInteger bytes = static_cast<NSUInteger>(W) * H * 4;
        id<MTLBuffer> out = [g->device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromTexture:picture sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(W, H, 1) toBuffer:out destinationOffset:0
              destinationBytesPerRow:static_cast<NSUInteger>(W) * 4
            destinationBytesPerImage:bytes];
        [blit endEncoding];
        finish(cb);
        // A completion handler wakes this thread; the bytes are in a shared buffer.
        dispatch_semaphore_t read = dispatch_semaphore_create(0);
        [cb addCompletedHandler:^(id<MTLCommandBuffer>) { dispatch_semaphore_signal(read); }];
        [cb commit];
        dispatch_semaphore_wait(read, DISPATCH_TIME_FOREVER);
        if (cb.status == MTLCommandBufferStatusCompleted) {
            rgba.resize(static_cast<std::size_t>(W) * H);
            std::memcpy(rgba.data(), out.contents, bytes);
            width = W, height = H;
            done = true;
        }
    }
    return done;
}

void set_overlay(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height) {
    if (!g) return;
    std::lock_guard<std::mutex> lock(g->overlay_mutex);
    if (!rgba || !width || !height) {
        g->overlay_w = g->overlay_h = 0;
    } else {
        g->overlay_px.assign(rgba, rgba + static_cast<std::size_t>(width) * height);
        g->overlay_w = width;
        g->overlay_h = height;
    }
    ++g->overlay_gen;
}

void set_color_lut(const ColorLut *lut) {
    // The lattice as RGBA half floats, built before any lock: a 65-point LUT is 2.2 MB.
    std::vector<std::uint16_t> half;
    std::uint32_t n = 0;
    float dmin[3] = {0.0f, 0.0f, 0.0f}, dscale[3] = {1.0f, 1.0f, 1.0f};
    if (lut && lut->size >= 2 && lut->rgb.size() == static_cast<std::size_t>(lut->size) * lut->size * lut->size * 3) {
        n = lut->size;
        const std::size_t points = static_cast<std::size_t>(n) * n * n;
        half.resize(points * 4);
        for (std::size_t i = 0; i < points; ++i) {
            for (int c = 0; c < 4; ++c) {
                const _Float16 h = static_cast<_Float16>(c == 3 ? 1.0f : std::clamp(lut->rgb[i * 3 + c], -65504.0f, 65504.0f));
                std::memcpy(&half[i * 4 + c], &h, sizeof h);
            }
        }
        for (int c = 0; c < 3; ++c) {
            dmin[c] = lut->domain_min[c];
            dscale[c] = static_cast<float>(n - 1) / (lut->domain_max[c] - lut->domain_min[c]);
        }
    }
    Backend *b = g;
    id<MTLTexture> t = n && b ? lut_texture(b->device, half, n) : nil;
    std::lock_guard<std::mutex> lock(grade.mutex);
    // init() may have run since `b` was read: then it found nothing pending, and the texture is made here.
    if (n && !t && g) t = lut_texture(g->device, half, n);
    grade.texture = t;
    grade.pending = t ? std::vector<std::uint16_t>{} : std::move(half);
    grade.size = n;
    std::copy(dmin, dmin + 3, grade.domain_min);
    std::copy(dscale, dscale + 3, grade.domain_scale);
}

void set_color_lut_amount(float amount) { grade.amount.store(std::clamp(amount, 0.0f, 1.0f), std::memory_order_relaxed); }

void set_color_saturation(float saturation) { grade.saturation.store(std::clamp(saturation, 0.5f, 1.5f), std::memory_order_relaxed); }

void set_color_contrast(float contrast) { grade.contrast.store(std::clamp(contrast, 0.5f, 1.5f), std::memory_order_relaxed); }

void set_display_effects(float sharpen, float vignette, float grain, float crt, float bloom) {
    grade.sharpen.store(std::clamp(sharpen, 0.0f, 1.0f), std::memory_order_relaxed);
    grade.vignette.store(std::clamp(vignette, 0.0f, 1.0f), std::memory_order_relaxed);
    grade.grain.store(std::clamp(grain, 0.0f, 1.0f), std::memory_order_relaxed);
    grade.crt.store(std::clamp(crt, 0.0f, 1.0f), std::memory_order_relaxed);
    grade.bloom.store(std::clamp(bloom, 0.0f, 1.0f), std::memory_order_relaxed);
}

void set_hdr(float strength) {
    grade.hdr.store(std::clamp(strength, 0.0f, 1.0f), std::memory_order_relaxed);
    if (!g) return;
    std::lock_guard<std::mutex> lock(g->mutex);
    apply_layer_mode();
}

float hdr_headroom() {
    float now = 1.0f, most = 1.0f;
    screen_headroom(now, most);
    return most;
}

bool window_pass(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height, std::uint32_t out_w, std::uint32_t out_h, bool graded, std::uint32_t lines,
                 std::uint32_t frame, std::vector<std::uint32_t> &out, int passes, double *gpu_ms) {
    if (!g || !rgba || !width || !height || !out_w || !out_h) return false;
    if (!pipelines_ready(true)) return false;
    passes = std::max(1, passes);
    bool done = false;
    // HDR (#330): the graded timing pass draws into an RGBA16Float target like the extended-linear drawable, with the display's full headroom.
    const bool hdr = graded && grade.hdr.load(std::memory_order_relaxed) > 0.0f && hdr_headroom() > 1.0f;
    if (hdr) g->headroom.store(hdr_headroom(), std::memory_order_relaxed);
    @autoreleasepool {
        id<MTLTexture> picture = texture(MTLPixelFormatRGBA8Unorm, width, height, MTLTextureUsageShaderRead, MTLStorageModeShared);
        [picture replaceRegion:MTLRegionMake2D(0, 0, width, height) mipmapLevel:0 withBytes:rgba bytesPerRow:static_cast<NSUInteger>(width) * 4];
        id<MTLTexture> to = texture(MTLPixelFormatBGRA8Unorm, out_w, out_h, MTLTextureUsageRenderTarget, MTLStorageModeShared);
        const std::uint32_t osize[2] = {0, 0};
        const MTLViewport view{0.0, 0.0, double(out_w), double(out_h), 0.0, 1.0};
        id<MTLCommandBuffer> cb = [g->queue commandBuffer];
        cb.label = @"Window pass check";
        // The bloom's glow (#332) is made from the picture before the pass, as `present` does, when the bloom is on and the pass is graded.
        BloomTex glow;
        const bool bloomed = graded && grade.bloom.load(std::memory_order_relaxed) > 0.0f;
        if (bloomed) bloom_encode(cb, picture, glow);
        fit_pass(cb, picture, nil, osize, to, view, @"Fit check", graded, lines, frame, bloomed ? glow.out() : nil);
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status == MTLCommandBufferStatusCompleted) {
            out.resize(static_cast<std::size_t>(out_w) * out_h);
            [to getBytes:out.data() bytesPerRow:static_cast<NSUInteger>(out_w) * 4 fromRegion:MTLRegionMake2D(0, 0, out_w, out_h) mipmapLevel:0];
            for (std::uint32_t &px : out) px = (px & 0xFF00FF00u) | ((px >> 16) & 0xFFu) | ((px & 0xFFu) << 16);  // BGRA -> RGBA
            done = true;
        }
        // Timing: into a private target like the drawable, the passes in groups of ten per command buffer, committed back to back so the
        // GPU stays busy (and its clock up); a pass's time is the span from the first group's start to the last one's end over the passes.
        // Command buffers queued together overlap on the GPU, so their own start and end times would count the waits too.
        if (done && gpu_ms && passes > 1) {
            // The picture and the target private, as the game's read-out and the drawable are (a shared texture is laid out linearly).
            id<MTLTexture> target = texture(hdr ? MTLPixelFormatRGBA16Float : MTLPixelFormatBGRA8Unorm, out_w, out_h, MTLTextureUsageRenderTarget, MTLStorageModePrivate);
            id<MTLTexture> source = texture(MTLPixelFormatRGBA8Unorm, width, height, MTLTextureUsageShaderRead, MTLStorageModePrivate);
            id<MTLCommandBuffer> copy = [g->queue commandBuffer];
            id<MTLBlitCommandEncoder> blit = [copy blitCommandEncoder];
            [blit copyFromTexture:picture toTexture:source];
            [blit endEncoding];
            [copy commit];
            constexpr int kGroup = 10;
            const int groups = (passes + kGroup - 1) / kGroup;
            id<MTLCommandBuffer> first = nil, last = nil;
            BloomTex timed_glow;
            for (int i = 0; i < groups; ++i) {
                id<MTLCommandBuffer> t = [g->queue commandBuffer];
                t.label = @"Window pass timing";
                // With the bloom on, each timed pass includes making the glow: the frame's worst case (the game's frame and the display tick together).
                for (int j = 0; j < kGroup; ++j) {
                    if (bloomed) bloom_encode(t, source, timed_glow);
                    fit_pass(t, source, nil, osize, target, view, @"Fit timing", graded, lines, frame + static_cast<std::uint32_t>(j), bloomed ? timed_glow.out() : nil);
                }
                [t commit];
                if (!first) first = t;
                last = t;
            }
            [last waitUntilCompleted];
            [first waitUntilCompleted];
            *gpu_ms = (last.GPUEndTime - first.GPUStartTime) * 1000.0 / (groups * kGroup);
        }
    }
    return done;
}

ReadoutStats readout_stats() { return g ? g->readouts : ReadoutStats{}; }

GpuTotals gpu_totals() {
    if (!g) return {};
    std::lock_guard<std::mutex> lock(g->busy_mutex);
    return {g->busy_total * 1000.0, g->gs_total * 1000.0, g->window_total * 1000.0};
}

void gpu_span(id<MTLCommandBuffer> cb, GpuWork work) {
    Backend *b = g;
    if (!b) return;
    const double start = cb.GPUStartTime, end = cb.GPUEndTime;
    if (!(end > start)) return;
    std::lock_guard<std::mutex> lock(b->busy_mutex);
    b->busy_total += b->busy.add(start, end);
    (work == GpuWork::Window ? b->window_total : b->gs_total) += end - start;
}

void stats() {
    if (!g) return;
    if (std::getenv("PS2_HW_PREBUILD_WAIT")) hwdraw::wait_prebuild();  // prep's warm-up (#62): every recorded pipeline in the archive before it is written
    hwdraw::pipeline_report();
    hwdraw::save_archive();  // a game run's end: the specialised pipelines compiled while playing, and the keys they were for
    const double total = g->gpu_ms.load();
    const std::uint64_t frames = g->frames.load();
    if (frames) std::fprintf(stderr, "[hw] %llu command buffers, %.3f ms GPU each\n", static_cast<unsigned long long>(frames), total / static_cast<double>(frames));
    const PresentPacing p = present_pacing();
    std::uint64_t shown = 0;
    for (int i = 0; i < kPacingBuckets; ++i) shown += p.histogram[i];
    if (shown) {
        std::fprintf(
            stderr,
            "[hw] presented %llu frames in %llu display ticks: %llu repeated, %llu dropped, %llu ticks without a free pass, %llu not shown by the system; intervals (ms: count):",
            static_cast<unsigned long long>(shown), static_cast<unsigned long long>(p.ticks), static_cast<unsigned long long>(p.repeats),
            static_cast<unsigned long long>(p.dropped), static_cast<unsigned long long>(p.skipped), static_cast<unsigned long long>(p.system_dropped));
        for (int i = 0; i < kPacingBuckets; ++i)
            if (p.histogram[i]) std::fprintf(stderr, " %d%s: %u", i, i == kPacingBuckets - 1 ? "+" : "", p.histogram[i]);
        std::fprintf(stderr, "\n");
    }
    const ReadoutStats &r = g->readouts;
    if (r.readouts)
        std::fprintf(
            stderr,
            "[hw] %llu read-outs: pages from targets %llu, from GS memory %llu, owned by a target the read-out cannot use %llu; %llu waited for their draws, %llu waits of draws for a read-out\n",
            static_cast<unsigned long long>(r.readouts), static_cast<unsigned long long>(r.from_targets), static_cast<unsigned long long>(r.from_memory),
            static_cast<unsigned long long>(r.unusable), static_cast<unsigned long long>(r.waited), static_cast<unsigned long long>(hwdraw::read_waits()));
}

}
