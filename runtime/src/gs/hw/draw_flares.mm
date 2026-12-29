// GT4's light visibility loop drawn as one pass (#409).
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

// ---- GT4's light visibility loop as one pass (#409) ----
//
// Before it draws the flares of a night race, the game measures how much of each lamp the scene hides, one lamp after the other, with eight sprites (up to 30 lamps a frame):
//   0  alpha 0 over 12 x 12 pixels of the scene around the lamp
//   1  alpha 0xFF over the first 10 x 10 of them where the lamp's Z passes (GEQUAL, Z not written)
//   2  the first 11 x 11 of that alpha, copied into the corner of a 64 x 64 scratch target
//   3-6  the scratch onto itself, bilinear: 10 -> 5, 5 -> 4, 4 -> 2, 2 -> 1
//   7  the one texel left, times a grey, into the lamp's texel of a 64 x 8 table (what flares.cpp's download reads)
// Each step reads what the one before wrote, so a lamp was some 13 encoders on the GPU: 390 a frame at the Arc de Triomphe, about half of the frame's GPU time. A lamp's
// texel depends only on the depth buffer, which the loop does not write, and on the scratch's colour, which it masks: fs_flare computes it for all of them in one pass. The alpha
// left in the scene is the game's (sprites 0 and 1 are drawn, one pass for all the lamps), and so is the scratch (sprites 2-7 of the last lamp are drawn).

using Flares = Draws::Flares;

// A library of its own: a change here leaves kSource's as it is, whose pipelines take minutes to compile when it changes.
static NSString *const kFlareSource = @R"MSL(#include <metal_stdlib>
using namespace metal;
// A lamp's texel of the table, from the depth of the 10 x 10 GS pixels its Z was tested on (each read where a
// write-back takes it, floor((x + 0.5) * scale)) through the loop's four halvings, with the bilinear arithmetic of tex_sample.
struct Light { int2 at; uint2 to; uint z, alpha, rgb, pad; };
struct LightDraw { float2 scale, size; float zmul, pad; };
struct LightOut { float4 position [[position]]; uint id [[flat]]; };
vertex LightOut vs_flare(uint vid [[vertex_id]], uint id [[instance_id]], constant Light *lights [[buffer(0)]], constant LightDraw &d [[buffer(1)]]) {
    const uint k = (vid == 0) ? 0 : (vid == 1 || vid == 4) ? 1 : (vid == 2 || vid == 3) ? 2 : 3;
    const float2 p = (float2(lights[id].to) + float2(k & 1u, k >> 1)) * d.scale / d.size;
    return { float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), id };
}
inline void flare_reduce(thread float *a, int n, float step) {
    float r[25];
    for (int y = 0; y < n; ++y)
        for (int x = 0; x < n; ++x) {
            const float2 p = (float2(x, y) + 0.5) * step - 0.5;
            const int2 q = int2(floor(p));
            const float2 f = p - float2(q);
            const int i = q.y * 11 + q.x;
            const float top = a[i] + (a[i + 1] - a[i]) * f.x, bottom = a[i + 11] + (a[i + 12] - a[i + 11]) * f.x;
            r[y * n + x] = floor(clamp(top + (bottom - top) * f.y + 0.5, 0.0, 255.0));
        }
    for (int y = 0; y < n; ++y)
        for (int x = 0; x < n; ++x) a[y * 11 + x] = r[y * n + x];
}
fragment float4 fs_flare(LightOut in [[stage_in]], constant Light *lights [[buffer(0)]], constant LightDraw &d [[buffer(1)]], depth2d<float> depth [[texture(0)]],
                         texture2d<float> scratch [[texture(1)]]) {
    const Light l = lights[in.id];
    const float z = float(l.z) * d.zmul, off = float(l.alpha & 255u), on = float(l.alpha >> 8);
    float a[121];
    for (int y = 0; y < 11; ++y)
        for (int x = 0; x < 11; ++x)
            a[y * 11 + x] = x < 10 && y < 10 && z >= depth.read(uint2(floor((float2(l.at + int2(x, y)) + 0.5) * d.scale))) ? on : off;
    flare_reduce(a, 5, 2.0);
    flare_reduce(a, 4, 1.25);
    flare_reduce(a, 2, 2.0);
    flare_reduce(a, 1, 2.0);
    const uint v = uint(a[0]);
    const uint3 t = uint3(scratch.read(uint2(floor(0.5 * d.scale))).rgb * 255.0 + 0.5);
    const uint3 c = min((t * uint3(l.rgb & 255u, (l.rgb >> 8) & 255u, (l.rgb >> 16) & 255u)) >> 7, uint3(255u));
    return float4(float3(min((c * v) >> 7, uint3(255u))), float(v)) / 255.0;
}
)MSL";

void flares_start(Draws &D, MTLCompileOptions *options) {
    NSError *error = nil;
    id<MTLLibrary> lib = [D.device newLibraryWithSource:kFlareSource options:options error:&error];
    if (lib) {
        MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
        pd.vertexFunction = [lib newFunctionWithName:@"vs_flare"];
        pd.fragmentFunction = [lib newFunctionWithName:@"fs_flare"];
        pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
        pd.label = @"fs_flare";
        D.flares.pso = [D.device newRenderPipelineStateWithDescriptor:pd error:&error];
    }
    D.flares.on = D.flares.pso != nil;
    if (!D.flares.on) std::fprintf(stderr, "[hw] light table pipeline: %s (the loop is drawn lamp by lamp)\n", error ? error.localizedDescription.UTF8String : "no function");
}

// Whether a primitive can be sprite 0: registers only, it runs once per setup while no loop is open.
static bool flare_like(const State &st) {
    if ((st.prim & 7u) != 6) return false;
    std::uint64_t attr = st.prim;
    if (!(st.prmodecont & 1u)) attr = (st.prim & 7u) | (st.prmode & ~7ull);
    const std::uint64_t frame = st.ctx[(attr >> 9) & 1u].frame;
    return !(attr & 0x10u) && (frame >> 32) == 0x00FFFFFFull && ((frame >> 24) & 0x3Fu) == PSMCT32;
}

// Whether a sprite is step `k` of the loop after F.cur[0 .. k-1].
static bool flare_step(const Flares &F, std::size_t k, const Cfg &c, const Vertex *v) {
    if (c.prim != 6 || c.fpsm != PSMCT32 || !c.fbw || c.fge || c.date || c.fba || c.scanmsk >= 2 || (c.ate && c.atst != 1)) return false;
    // Corners in sixteenths of a pixel; every sprite of the loop starts half a pixel before a whole one and covers `n` pixels.
    const int x0 = static_cast<int>(v[0].x) - c.ofx, y0 = static_cast<int>(v[0].y) - c.ofy, x1 = static_cast<int>(v[1].x) - c.ofx, y1 = static_cast<int>(v[1].y) - c.ofy;
    const auto covers = [&](int n) { return x1 - x0 == n * 16 && y1 - y0 == n * 16 && (x0 & 15) == 8 && (y0 & 15) == 8; };
    const int px = (x0 + 8) >> 4, py = (y0 + 8) >> 4;
    const auto inside = [&](int n) { return px >= std::max(c.scax0, 0) && py >= std::max(c.scay0, 0) && px + n - 1 <= c.scax1 && py + n - 1 <= c.scay1; };
    const auto uv = [&](int u, int w, int n) {  // from texel (u, w) over n texels
        return static_cast<int>(v[0].u) == u * 16 && static_cast<int>(v[0].v) == w * 16 && static_cast<int>(v[1].u) == (u + n) * 16 && static_cast<int>(v[1].v) == (w + n) * 16;
    };
    const Cfg &scene = F.cur[0].c, &scratch = F.cur[2].c;
    const auto on = [](const Cfg &a, const Cfg &b) { return a.fbp == b.fbp && a.fbw == b.fbw; };
    const auto reads = [&](const Cfg &t) {
        return c.tme && c.fst && c.tcc && c.tfx == 0 && !c.mxl && c.tpsm == PSMCT32 && c.tbp == t.fbp && c.tbw == t.fbw && c.wms == 1 && c.wmt == 1 && v[1].a == 0x80u;
    };
    if (k < 7 && (c.fbmsk != 0x00FFFFFFu || c.abe)) return false;
    if (k != 1 && c.zte) return false;
    switch (k) {
    case 0: return !c.tme && covers(12) && inside(12) && px + 12 <= static_cast<int>(c.fbw) * 64 && (!F.last_held || on(c, F.scene));
    case 1:
        return !c.tme && on(c, scene) && c.zte && c.ztst == 2 && c.zmsk && c.zpsm != PSMZ32 && z_supported(c.zpsm) && covers(10) && inside(10) &&
               v[0].x - static_cast<std::uint32_t>(c.ofx) == F.cur[0].v[0].x - static_cast<std::uint32_t>(scene.ofx) &&
               v[0].y - static_cast<std::uint32_t>(c.ofy) == F.cur[0].v[0].y - static_cast<std::uint32_t>(scene.ofy) &&
               (!F.last_held || (c.zbp == F.scene.zbp && c.zpsm == F.scene.zpsm));
    case 2: {
        const int bx = (static_cast<int>(F.cur[0].v[0].x) - scene.ofx + 8) >> 4, by = (static_cast<int>(F.cur[0].v[0].y) - scene.ofy + 8) >> 4;
        return reads(scene) && !c.bilinear && covers(11) && px == 0 && py == 0 && inside(11) && uv(bx, by, 11) && bx + 11 <= (1 << c.tw) && by + 11 <= (1 << c.th) &&
               (!F.last_held || on(c, F.last[0].c));
    }
    case 3:
    case 4:
    case 5:
    case 6: {
        static constexpr int kTo[4] = {5, 4, 2, 1}, kFrom[4] = {10, 5, 4, 2};
        return on(c, scratch) && reads(scratch) && c.bilinear && covers(kTo[k - 3]) && px == 0 && py == 0 && inside(kTo[k - 3]) && uv(0, 0, kFrom[k - 3]) && c.tw >= 4 && c.th >= 4;
    }
    default:
        return reads(scratch) && c.bilinear && c.fbmsk == 0 && c.abe && c.a == 0 && c.b == 2 && c.c == 0 && c.d == 2 && c.colclamp && !c.pabe && covers(1) && inside(1) &&
               uv(0, 0, 0) && (!F.last_held || on(c, F.last[5].c));
    }
}

// The memory of the scene, its Z, the scratch and the table must be apart: the pass reads the depth once, after the lamps' sprites.
static bool flare_apart(const Flares &F) {
    const auto box = [](const Cfg &c, std::uint32_t psm, std::uint32_t bp, const Vertex *v) {
        const std::uint32_t x = static_cast<std::uint32_t>(static_cast<int>(v[0].x) - c.ofx + 8) >> 4, y = static_cast<std::uint32_t>(static_cast<int>(v[0].y) - c.ofy + 8) >> 4;
        const std::uint32_t n = (v[1].x - v[0].x) / 16u;
        return hwpages::pages_of(psm, bp, c.fbw, x, y, x + n - 1, y + n - 1);
    };
    const auto &K = F.cur;
    const PageSet scene = box(K[0].c, PSMCT32, K[0].c.fbp, K[0].v), z = box(K[1].c, K[1].c.zpsm, K[1].c.zbp, K[1].v), scratch = box(K[2].c, PSMCT32, K[2].c.fbp, K[2].v),
                  table = box(K[7].c, PSMCT32, K[7].c.fbp, K[7].v);
    return !scene.intersects(z) && !scene.intersects(scratch) && !scene.intersects(table) && !z.intersects(scratch) && !z.intersects(table) && !scratch.intersects(table);
}

static void flare_draw(const Cfg &c, const Vertex *v) {
    Draws &D = *g;
    ++D.epoch;  // no run goes on from the draw before it, whose setup is another
    D.drew = false;
    draw_metal(c, nullptr, v, 2);
    if (D.drew) {
        ++D.flares.drawn;
        return;
    }
    if (!D.flares.lost++) std::fprintf(stderr, "[hw] light visibility loop: a sprite was not taken by the Metal path (it is lost)\n");
}

// The table texels of F.lights, in one pass.
static void flare_emit() {
    Draws &D = *g;
    Flares &F = D.flares;
    const Cfg &c = F.last[5].c, &s = F.last[0].c;
    const auto key = [](std::uint32_t bp, std::uint32_t bw, std::uint32_t psm) { return (static_cast<std::uint64_t>(bp) << 20) | (bw << 8) | psm; };
    if (!D.deferred.empty() || D.atlas.dirty.any()) settle("light table");
    Target &table = target_for(D.colors, key(c.fbp, c.fbw, c.fpsm), MTLPixelFormatRGBA8Unorm, false, c.fbp, c.fbw, c.fpsm, static_cast<std::uint32_t>(c.scay1 + 1), false);
    Target &scratch = target_for(D.colors, key(s.fbp, s.fbw, s.fpsm), MTLPixelFormatRGBA8Unorm, false, s.fbp, s.fbw, s.fpsm, static_cast<std::uint32_t>(s.scay1 + 1), false);
    Target &depth = target_for(D.depths, key(F.scene.zbp, F.scene.fbw, F.scene.zpsm), MTLPixelFormatDepth32Float, true, F.scene.zbp, F.scene.fbw, F.scene.zpsm,
                               static_cast<std::uint32_t>(F.scene.scay1 + 1), false);
    DrawnRect box{c.fpsm, c.fbp, c.fbw, ~0u, ~0u, 0, 0};
    for (const Flares::Light &l : F.lights) box.x0 = std::min(box.x0, l.tx), box.y0 = std::min(box.y0, l.ty), box.x1 = std::max(box.x1, l.tx), box.y1 = std::max(box.y1, l.ty);
    const PageSet pages = hwpages::pages_of(c.fpsm, c.fbp, c.fbw, box.x0, box.y0, box.x1, box.y1);
    ensure(table, pages);
    ensure(scratch, hwpages::pages_of(s.fpsm, s.fbp, s.fbw, 0, 0, 0, 0));  // (the depth's pages are held: sprite 1 of every lamp was drawn)
    before_write(table, pages);
    struct {
        float sx, sy, w, h, zmul, pad;
    } u{static_cast<float>(D.options.scale_x), static_cast<float>(D.options.scale_y),         static_cast<float>(table.tex.width),
        static_cast<float>(table.tex.height),  static_cast<float>(1.0 / z_div(F.scene.zpsm)), 0.0f};
    id<MTLRenderCommandEncoder> enc = draw_enc(table.tex, nil, "lights");
    [enc setViewport:MTLViewport{0.0, 0.0, double(table.tex.width), double(table.tex.height), 0.0, 1.0}];
    [enc setScissorRect:MTLScissorRect{0, 0, table.tex.width, table.tex.height}];
    [enc setRenderPipelineState:F.pso];
    [enc setVertexBytes:F.lights.data() length:F.lights.size() * sizeof(Flares::Light) atIndex:0];
    [enc setVertexBytes:&u length:sizeof u atIndex:1];
    [enc setFragmentBytes:F.lights.data() length:F.lights.size() * sizeof(Flares::Light) atIndex:0];
    [enc setFragmentBytes:&u length:sizeof u atIndex:1];
    [enc setFragmentTexture:depth.tex atIndex:0];
    [enc setFragmentTexture:scratch.tex atIndex:1];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:F.lights.size()];
    drawn(table, pages, &box);
    table.used = scratch.used = depth.used = D.frame;
    ++F.passes, F.done += F.lights.size();
}

// The loop ends (a primitive that is not its next sprite, or any other hwdraw event): the table's pass, then the last lamp's sprites from the copy on, then those of a lamp left
// half way, on the usual path. With `drop` (GS memory was replaced) nothing is drawn.
void flares_end(bool drop) {
    if (!g) return;
    Draws &D = *g;
    Flares &F = D.flares;
    if (!F.pos && !F.last_held) return;
    if (!drop) {
        if (!F.lights.empty()) flare_emit();
        if (F.last_held)
            for (const Flares::Item &i : F.last) flare_draw(i.c, i.v);
        F.breaks += F.pos != 0;
        for (std::size_t i = 0; i < F.pos; ++i) flare_draw(F.cur[i].c, F.cur[i].v);
    }
    F.lights.clear(), F.pos = 0, F.last_held = false;
    ++D.epoch;
}

// A primitive through the loop's steps. True when it is one's (drawn when the loop ends, or not at all).
bool flares_take(const State &st, const Vertex *v, int count) {
    Draws &D = *g;
    Flares &F = D.flares;
    if (F.pos || F.last_held) {
        if (count == 2 && F.lights.size() < Flares::kMaxLights) {
            const Cfg c = decode(st);
            if (flare_step(F, F.pos, c, v)) {
                F.cur[F.pos++] = {c, {v[0], v[1]}};
                if (F.pos < F.cur.size()) return true;
                if (!flare_apart(F)) {
                    flares_end();
                    return true;
                }
                // A whole lamp. The one before it leaves nothing in the scratch that this one does not write over: only its texel is left to compute.
                if (F.last_held) F.lights.push_back(F.last_light);
                Cfg clear = F.cur[0].c;
                const Cfg &test = F.cur[1].c;
                clear.zte = true, clear.ztst = 1, clear.zmsk = true, clear.zbp = test.zbp, clear.zpsm = test.zpsm;  // always passes, writes no Z: the pass keeps the depth attached
                flare_draw(clear, F.cur[0].v);
                flare_draw(test, F.cur[1].v);
                ++D.epoch;
                const Vertex &to = F.cur[7].v[1];
                const auto at = [](const Flares::Item &i, bool y) { return y ? (static_cast<int>(i.v[0].y) - i.c.ofy + 8) >> 4 : (static_cast<int>(i.v[0].x) - i.c.ofx + 8) >> 4; };
                F.last_light = {at(F.cur[0], false),
                                at(F.cur[0], true),
                                static_cast<std::uint32_t>(at(F.cur[7], false)),
                                static_cast<std::uint32_t>(at(F.cur[7], true)),
                                F.cur[1].v[1].z,
                                F.cur[0].v[1].a | (static_cast<std::uint32_t>(F.cur[1].v[1].a) << 8),
                                static_cast<std::uint32_t>(to.r) | (static_cast<std::uint32_t>(to.g) << 8) | (static_cast<std::uint32_t>(to.b) << 16),
                                0};
                F.scene = test;
                std::copy(F.cur.begin() + 2, F.cur.end(), F.last.begin());
                F.last_held = true, F.pos = 0;
                return true;
            }
        }
        flares_end();
    }
    if (!flare_like(st)) {
        F.quiet = true, F.quiet_setup = g_setup_generation;
        return false;
    }
    F.quiet = false;
    if (count != 2 || checked_run() || D.options.check_targets || D.options.pipelines == Options::Pipelines::Compare) return false;
    const Cfg c = decode(st);
    if (!flare_step(F, 0, c, v)) return false;
    tone_end();
    F.cur[0] = {c, {v[0], v[1]}}, F.pos = 1;
    return true;
}

}  // namespace ps2::gs::hwdraw::detail
