// gs-replay --metal prototype: the MSL source (kShader) of its draw and fill shaders, with the GS address math for textures read
// from render targets in another layout; compiled at run time.
// Part of hwproto; what the proto*.mm files share is in proto_state.hpp (#293).

#include "proto_state.hpp"

namespace ps2::gs::hwproto::detail {

const char *kShader = R"MSL(
#include <metal_stdlib>
using namespace metal;

constant int kSrc [[function_constant(0)]];
constant int kTfx [[function_constant(1)]];
constant bool kTcc [[function_constant(2)]];
constant bool kFge [[function_constant(3)]];
constant int kAtst [[function_constant(4)]];
constant bool kAinv [[function_constant(5)]];
constant int kBlend [[function_constant(6)]];
constant bool kDate [[function_constant(7)]];
constant bool kDatm [[function_constant(8)]];
constant bool kWrap [[function_constant(9)]];
constant bool kBilinear [[function_constant(10)]];
constant int kView [[function_constant(11)]];
constant int kClut [[function_constant(12)]];
constant bool kFba [[function_constant(13)]];
constant bool kMask [[function_constant(14)]];

constant uint kOff32 = 0, kOff8 = 20480, kOff4 = 28672, kInv32 = 45056;

struct Vin { float x, y, z, q, s, t, fog; uint rgba; };

struct Draw {
    float2 scale, target, tex_size, src_size;
    float4 region;
    int2 src_offset;
    uint wrap, aref;
    float fix;
    uint fogcol, fbmask, ta0, ta1, aem, tbp, tbw, sbp, sbw;
    float src_scale;
    uint clut_offset, csa, cpsm16, psm24, pad;
    float2 origin;           // where this pass draws in its texture (an atlas slot), GS pixels
    uint2 src_origin, clut_origin;
};

struct VOut {
    float4 pos [[position]];
    float4 color [[center_no_perspective]];
    float3 stq [[center_no_perspective]];
    float fog [[center_no_perspective]];
};

vertex VOut vs(uint vid [[vertex_id]], const device Vin *v [[buffer(0)]], constant Draw &d [[buffer(1)]]) {
    const Vin i = v[vid];
    const float2 p = (float2(i.x, i.y) + d.origin) * d.scale + 0.5;
    VOut o;
    o.pos = float4(p.x / d.target.x * 2.0 - 1.0, 1.0 - p.y / d.target.y * 2.0, i.z, 1.0);
    o.color = unpack_unorm4x8_to_float(i.rgba) * 255.0;
    o.stq = float3(i.s, i.t, i.q);
    o.fog = i.fog;
    return o;
}

float4 expand16(uint c, constant Draw &d) {
    float4 r = float4(float((c & 31u) << 3), float(((c >> 5) & 31u) << 3), float(((c >> 10) & 31u) << 3), 0.0);
    r.a = (c & 0x8000u) ? float(d.ta1) : ((d.aem != 0u && (c & 0x7FFFu) == 0u) ? 0.0 : float(d.ta0));
    return r;
}

uint page_address(uint bp, uint bw, uint x, uint y, uint pw, uint ph) {
    const uint per_row = max(1u, bw * 64u / pw);
    return bp * 256u + ((x / pw) + (y / ph) * per_row) * 8192u;
}

float4 read_target(texture2d<float> t, uint2 p, float s) {
    uint2 q = uint2(floor((float2(p) + 0.5) * s));
    q = min(q, uint2(t.get_width() - 1, t.get_height() - 1));
    return t.read(q) * 255.0;
}

// Texel (x, y) of the texture as its format sees GS memory, read from the 32-bit target that holds
// those pages, and through the palette for 8- and 4-bit formats.
float4 palette(uint index, constant Draw &d, texture2d<float> clut_target, const device uint *clut) {
    const uint e = clut[d.clut_offset + index];
    if (kClut == 1) return read_target(clut_target, uint2(e & 0xFFFFu, e >> 16) + d.clut_origin, d.src_scale);
    return d.cpsm16 != 0u ? expand16(e, d) : unpack_unorm4x8_to_float(e) * 255.0;
}

float4 view_texel(uint x, uint y, constant Draw &d, const device uint *tab, texture2d<float> tex, texture2d<float> src, texture2d<float> clut_target,
                  const device uint *clut) {
    if (kSrc == 4) {
        const uint raw = uint(tex.read(uint2(x, y)).r * 255.0 + 0.5);
        return palette(kView == 3 ? ((d.csa & 15u) * 16u + (raw & 15u)) & 511u : raw & 255u, d, clut_target, clut);
    }
    uint addr, nibble = 0;
    if (kView == 2) addr = page_address(d.tbp, d.tbw, x, y, 128u, 64u) + tab[kOff8 + (y & 63u) * 128u + (x & 127u)];
    else if (kView == 3) {
        const uint n = tab[kOff4 + (y & 127u) * 128u + (x & 127u)];
        addr = page_address(d.tbp, d.tbw, x, y, 128u, 128u) + n / 2u;
        nibble = n & 1u;
    } else addr = page_address(d.tbp, d.tbw, x, y, 64u, 32u) + tab[kOff32 + (y & 31u) * 64u + (x & 63u)];
    const uint rel = (addr - d.sbp * 256u) & 0x3FFFFFu;
    const uint page = rel >> 13, xy = tab[kInv32 + ((rel & 8191u) >> 2)], per_row = max(d.sbw, 1u);
    const uint2 p = uint2((page % per_row) * 64u + (xy & 63u), (page / per_row) * 32u + (xy >> 8));
    const float4 c = read_target(src, p + d.src_origin, d.src_scale);
    if (kView == 0) return c;
    if (kView == 1) return float4(c.rgb, (d.aem != 0u && all(c.rgb == 0.0)) ? 0.0 : float(d.ta0));
    const uint4 u = uint4(c + 0.5);
    uint index = u[(rel & 3u)];
    if (kView == 3) index = ((d.csa & 15u) * 16u + (nibble ? (index >> 4) : (index & 15u))) & 511u;
    else index &= 255u;
    return palette(index, d, clut_target, clut);
}

int wrap_coord(int v, int size, uint clampbit, uint regionbit, uint repeatbit, float lo, float hi) {
    if (repeatbit) return (v & int(lo)) | int(hi);
    if (regionbit) return clamp(v, int(lo), int(hi));
    if (clampbit) return clamp(v, 0, size - 1);
    return v & (size - 1);
}

float4 view_sample(float2 t, constant Draw &d, const device uint *tab, texture2d<float> tex, texture2d<float> src, texture2d<float> clut_target,
                   const device uint *clut) {
    const int2 size = int2(d.tex_size);
    if (!kBilinear) {
        const int x = wrap_coord(int(floor(t.x)), size.x, d.wrap & 1u, d.wrap & 4u, d.wrap & 16u, d.region.x, d.region.z);
        const int y = wrap_coord(int(floor(t.y)), size.y, d.wrap & 2u, d.wrap & 8u, d.wrap & 32u, d.region.y, d.region.w);
        return view_texel(uint(x), uint(y), d, tab, tex, src, clut_target, clut);
    }
    t -= 0.5;
    const float2 b = floor(t), f = t - b;
    const int x0 = wrap_coord(int(b.x), size.x, d.wrap & 1u, d.wrap & 4u, d.wrap & 16u, d.region.x, d.region.z);
    const int x1 = wrap_coord(int(b.x) + 1, size.x, d.wrap & 1u, d.wrap & 4u, d.wrap & 16u, d.region.x, d.region.z);
    const int y0 = wrap_coord(int(b.y), size.y, d.wrap & 2u, d.wrap & 8u, d.wrap & 32u, d.region.y, d.region.w);
    const int y1 = wrap_coord(int(b.y) + 1, size.y, d.wrap & 2u, d.wrap & 8u, d.wrap & 32u, d.region.y, d.region.w);
    const float4 c00 = view_texel(uint(x0), uint(y0), d, tab, tex, src, clut_target, clut), c10 = view_texel(uint(x1), uint(y0), d, tab, tex, src, clut_target, clut);
    const float4 c01 = view_texel(uint(x0), uint(y1), d, tab, tex, src, clut_target, clut), c11 = view_texel(uint(x1), uint(y1), d, tab, tex, src, clut_target, clut);
    return floor(mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y) + 0.5);
}

float4 tex_color(VOut in, constant Draw &d, texture2d<float> tex, sampler smp, const device uint *tab, texture2d<float> src,
                 texture2d<float> clut_target, const device uint *clut) {
    float2 t = in.stq.xy / in.stq.z * d.tex_size;
    if (kSrc >= 3) return view_sample(t, d, tab, tex, src, clut_target, clut);
    if (d.wrap & 4u) t.x = clamp(t.x, d.region.x, d.region.z + 0.999);
    if (d.wrap & 8u) t.y = clamp(t.y, d.region.y, d.region.w + 0.999);
    if (kSrc == 1) return floor(tex.sample(smp, t / d.tex_size) * 255.0 + 0.5);
    float4 c = floor(src.sample(smp, (t + float2(d.src_offset) + float2(d.src_origin)) / d.src_size) * 255.0 + 0.5);
    if (d.psm24 != 0u) c.a = (d.aem != 0u && all(c.rgb == 0.0)) ? 0.0 : float(d.ta0);
    return c;
}

float4 shade(VOut in, constant Draw &d, texture2d<float> tex, sampler smp, const device uint *tab, texture2d<float> src,
             texture2d<float> clut_target, const device uint *clut) {
    float4 c = floor(in.color);
    if (kSrc != 0) {
        const float4 t = tex_color(in, d, tex, smp, tab, src, clut_target, clut);
        float4 r;
        if (kTfx == 0) {
            r.rgb = floor(t.rgb * c.rgb / 128.0);
            r.a = kTcc ? floor(t.a * c.a / 128.0) : c.a;
        } else if (kTfx == 1) {
            r.rgb = t.rgb;
            r.a = kTcc ? t.a : c.a;
        } else if (kTfx == 2) {
            r.rgb = floor(t.rgb * c.rgb / 128.0) + c.a;
            r.a = kTcc ? t.a + c.a : c.a;
        } else {
            r.rgb = floor(t.rgb * c.rgb / 128.0) + c.a;
            r.a = kTcc ? t.a : c.a;
        }
        c = clamp(r, 0.0, 255.0);
    }
    if (kFge) {
        const float f = floor(in.fog);
        const float3 fc = unpack_unorm4x8_to_float(d.fogcol).rgb * 255.0;
        c.rgb = floor((c.rgb * f + fc * (255.0 - f)) / 256.0);
    }
    if (kAtst != 1) {
        const float a = c.a, r = float(d.aref);
        bool pass = false;
        if (kAtst == 2) pass = a < r;
        else if (kAtst == 3) pass = a <= r;
        else if (kAtst == 4) pass = a == r;
        else if (kAtst == 5) pass = a >= r;
        else if (kAtst == 6) pass = a > r;
        else if (kAtst == 7) pass = a != r;
        if (pass == kAinv) discard_fragment();
    }
    if (kFba) c.a = max(c.a, 128.0);
    return c;
}

struct FixedOut {
    float4 c [[color(0), index(0)]];
    float4 f [[color(0), index(1)]];
};

fragment FixedOut fs_fixed(VOut in [[stage_in]], constant Draw &d [[buffer(0)]], const device uint *tab [[buffer(1)]],
                           const device uint *clut [[buffer(2)]], texture2d<float> tex [[texture(0)]], texture2d<float> src [[texture(1)]],
                           texture2d<float> clut_target [[texture(2)]], sampler smp [[sampler(0)]]) {
    const float4 c = shade(in, d, tex, smp, tab, src, clut_target, clut);
    FixedOut o;
    o.c = c / 255.0;
    o.f = float4(0.0, 0.0, 0.0, d.fix < 0.0 ? c.a / 128.0 : d.fix);
    return o;
}

fragment float4 fs_fetch(VOut in [[stage_in]], float4 dst_in [[color(0)]], constant Draw &d [[buffer(0)]], const device uint *tab [[buffer(1)]],
                         const device uint *clut [[buffer(2)]], texture2d<float> tex [[texture(0)]], texture2d<float> src [[texture(1)]],
                         texture2d<float> clut_target [[texture(2)]], sampler smp [[sampler(0)]]) {
    float4 dst = floor(dst_in * 255.0 + 0.5);
    if (d.psm24 != 0u) dst.a = 128.0;
    if (kDate && ((dst.a >= 128.0) != kDatm)) discard_fragment();
    const float4 c = shade(in, d, tex, smp, tab, src, clut_target, clut);
    float4 o = c;
    if (kBlend >= 0) {
        const int A = kBlend & 3, B = (kBlend >> 2) & 3, C = (kBlend >> 4) & 3, D = (kBlend >> 6) & 3;
        const float3 va = A == 0 ? c.rgb : A == 1 ? dst.rgb : float3(0.0);
        const float3 vb = B == 0 ? c.rgb : B == 1 ? dst.rgb : float3(0.0);
        const float3 vd = D == 0 ? c.rgb : D == 1 ? dst.rgb : float3(0.0);
        const float vc = C == 0 ? c.a : C == 1 ? dst.a : d.fix * 128.0;
        const float3 r = floor((va - vb) * vc / 128.0) + vd;
        o.rgb = kWrap ? float3(uint3(int3(r)) & 255u) : clamp(r, 0.0, 255.0);
    }
    if (kMask) {
        const uint m = d.fbmask;
        const uint4 mm = uint4(m & 255u, (m >> 8) & 255u, (m >> 16) & 255u, m >> 24);
        o = float4((uint4(o) & ~mm) | (uint4(dst) & mm));
    }
    return o / 255.0;
}

struct FillOut { float4 pos [[position]]; };
vertex FillOut fill_vs(uint vid [[vertex_id]], constant float4 *rects [[buffer(0)]]) {
    const float4 r = rects[vid / 6];
    const uint k = vid % 6;
    const float2 p = float2((k == 1 || k == 4 || k == 5) ? r.z : r.x, (k == 2 || k == 3 || k == 5) ? r.w : r.y);
    FillOut o;
    o.pos = float4(p, 0.0, 1.0);
    return o;
}
fragment float4 fill_fs(FillOut in [[stage_in]]) { return float4(0.5, 0.25, 0.75, 1.0); }
)MSL";

}  // namespace ps2::gs::hwproto::detail
