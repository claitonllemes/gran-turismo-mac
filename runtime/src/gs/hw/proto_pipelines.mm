// gs-replay --metal prototype: the Metal device objects, what a batch draws with (DrawKind, `plan`: one draw or two, blending fixed
// function or in the shader), pipelines and depth states, and the per-batch cache of both (`plan_of`).
// Part of hwproto; what the proto*.mm files share is in proto_state.hpp (#293).

#include "proto_state.hpp"

namespace ps2::gs::hwproto::detail {

id<MTLDevice> g_device = nil;
id<MTLCommandQueue> g_queue = nil;
id<MTLLibrary> g_library = nil;
id<MTLBuffer> g_tables = nil;
id<MTLTexture> g_dummy = nil;
id<MTLSamplerState> g_samplers[8] = {};
std::map<std::string, id<MTLRenderPipelineState>> g_pipelines;
id<MTLDepthStencilState> g_depth[2][8] = {};
std::vector<id<MTLTexture>> g_decoded_tex;
double g_compile_ms = 0;

MTLBlendFactor kFactors[] = {MTLBlendFactorZero, MTLBlendFactorOne, MTLBlendFactorSource1Alpha, MTLBlendFactorOneMinusSource1Alpha};

id<MTLRenderPipelineState> pipeline(const DrawKind &k) {
    const std::string key = k.key();
    auto it = g_pipelines.find(key);
    if (it != g_pipelines.end()) return it->second;
    const auto t0 = std::chrono::steady_clock::now();
    MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
    const auto seti = [&](int v, NSUInteger i) { [cv setConstantValue:&v type:MTLDataTypeInt atIndex:i]; };
    const auto setb = [&](bool v, NSUInteger i) { [cv setConstantValue:&v type:MTLDataTypeBool atIndex:i]; };
    seti(k.src, 0);
    seti(k.tfx, 1);
    setb(k.tcc, 2);
    setb(k.fge, 3);
    seti(k.atst, 4);
    setb(k.ainv, 5);
    seti(k.blend, 6);
    setb(k.date, 7);
    setb(k.datm, 8);
    setb(k.wrap, 9);
    setb(k.bilinear, 10);
    seti(k.view, 11);
    seti(k.clut, 12);
    setb(k.fba, 13);
    setb(k.mask, 14);
    NSError *err = nil;
    id<MTLFunction> vs = [g_library newFunctionWithName:@"vs" constantValues:cv error:&err];
    id<MTLFunction> fs = [g_library newFunctionWithName:(k.fetch ? @"fs_fetch" : @"fs_fixed") constantValues:cv error:&err];
    if (!vs || !fs) {
        std::fprintf(stderr, "[metal] function: %s\n", err ? err.localizedDescription.UTF8String : "?");
        std::exit(1);
    }
    MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
    d.vertexFunction = vs;
    d.fragmentFunction = fs;
    d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
    d.colorAttachments[0].writeMask = k.write;
    if (k.blending && !k.fetch) {
        d.colorAttachments[0].blendingEnabled = YES;
        d.colorAttachments[0].rgbBlendOperation = static_cast<MTLBlendOperation>(k.op);
        d.colorAttachments[0].sourceRGBBlendFactor = kFactors[k.sf];
        d.colorAttachments[0].destinationRGBBlendFactor = kFactors[k.df];
        d.colorAttachments[0].alphaBlendOperation = MTLBlendOperationAdd;
        d.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
        d.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorZero;
    }
    if (k.depth) d.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
    id<MTLRenderPipelineState> p = [g_device newRenderPipelineStateWithDescriptor:d error:&err];
    if (!p) {
        std::fprintf(stderr, "[metal] pipeline %s: %s\n", key.c_str(), err ? err.localizedDescription.UTF8String : "?");
        std::exit(1);
    }
    g_compile_ms += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    return g_pipelines[key] = p;
}

id<MTLRenderPipelineState> g_fill = nil;

// Blend coefficient of Cs or Cd in (A - B) * F + D, as (constant, F) with each in -1..1.
void coefficient(int a, int b, int d, int which, int &k, int &f) {
    f = (a == which ? 1 : 0) - (b == which ? 1 : 0);
    k = d == which ? 1 : 0;
}

bool factor(int k, int f, int &out, bool &negative) {
    negative = false;
    if (k == 0 && f == 0) out = 0;
    else if (k == 1 && f == 0) out = 1;
    else if (k == 0 && f == 1) out = 2;
    else if (k == 1 && f == -1) out = 3;
    else if (k == 0 && f == -1) out = 2, negative = true;
    else return false;
    return true;
}

Plan plan(const Batch &b, bool depth) {
    const Context &c = b.c;
    const std::uint64_t prim = b.prim;
    const bool tme = (prim >> 4) & 1u, fge = (prim >> 5) & 1u, abe = (prim >> 6) & 1u;
    const std::uint32_t fpsm = static_cast<std::uint32_t>(c.frame >> 24) & 0x3Fu, fbmsk = static_cast<std::uint32_t>(c.frame >> 32);
    const std::uint32_t t = static_cast<std::uint32_t>(c.test);
    const bool ate = t & 1u, date = (t >> 14) & 1u, datm = (t >> 15) & 1u, zte = (t >> 16) & 1u;
    const std::uint32_t atst = (t >> 1) & 7u, afail = (t >> 12) & 3u, ztst = (t >> 17) & 3u;
    DrawKind k;
    k.depth = depth;
    k.src = tme ? b.src : 0;
    k.tfx = static_cast<int>(c.tex0 >> 35) & 3;
    k.tcc = (c.tex0 >> 34) & 1u;
    k.fge = fge;
    k.bilinear = (c.tex1 >> 5) & 1u;
    k.view = static_cast<int>(b.view);
    k.clut = b.clut_kind == 1 ? 1 : 0;
    k.fba = c.fba & 1u;
    k.wrap = !(b.colclamp & 1u);
    if (k.src < 3) k.view = 0, k.clut = 0;
    if (k.src == 0) k.tfx = 0, k.tcc = false, k.bilinear = false;
    // Colour writes: CT24 has no alpha, FBMSK in whole bytes is a write mask, anything else is fetched.
    std::uint32_t write = 0xF;
    bool mask = false;
    for (int i = 0; i < 4; ++i) {
        const std::uint32_t m = (fbmsk >> (i * 8)) & 0xFFu;
        if (m == 0xFFu) write &= ~(1u << (3 - i));
        else if (m) mask = true;
    }
    if (bits(fpsm) == 24) write &= ~1u;
    if (bits(fpsm) == 16) mask = false;
    k.write = b.color_write ? write : 0;
    k.mask = mask && b.color_write;
    k.date = date;
    k.datm = datm;
    // Blend: fixed function where the equation maps onto it with F = As or FIX, framebuffer fetch otherwise.
    const int A = static_cast<int>(c.alpha) & 3, B = static_cast<int>(c.alpha >> 2) & 3, C = static_cast<int>(c.alpha >> 4) & 3, D = static_cast<int>(c.alpha >> 6) & 3;
    const std::uint32_t fix = static_cast<std::uint32_t>(c.alpha >> 32) & 0xFFu;
    bool fetch = date || k.mask;
    if (abe) {
        int ks, fs, kd, fd, sf, df;
        bool ns, nd;
        coefficient(A, B, D, 0, ks, fs);
        coefficient(A, B, D, 1, kd, fd);
        const bool ok = C != 1 && !(b.pabe & 1u) && (b.colclamp & 1u) && !(C == 2 && fix > 0x80) && factor(ks, fs, sf, ns) && factor(kd, fd, df, nd) && !(ns && nd);
        if (ok && !fetch) {
            k.blending = true;
            k.sf = sf;
            k.df = df;
            k.op = ns ? MTLBlendOperationReverseSubtract : nd ? MTLBlendOperationSubtract : MTLBlendOperationAdd;
        } else {
            fetch = true;
            k.blend = A | (B << 2) | (C << 4) | (D << 6);
        }
    }
    k.fetch = fetch;
    if (!fetch) k.date = k.datm = k.mask = k.wrap = false;
    if (!zte) {
        k.zfunc = MTLCompareFunctionAlways;
        k.zwrite = false;
    } else {
        static const MTLCompareFunction f[4] = {MTLCompareFunctionNever, MTLCompareFunctionAlways, MTLCompareFunctionGreaterEqual, MTLCompareFunctionGreater};
        k.zfunc = f[ztst];
        k.zwrite = b.z_write;
    }
    Plan p;
    p.k[0] = k;
    if (!ate || atst == 1) return p;
    // Alpha test: KEEP discards; the other modes write part of a failing pixel, in a second draw.
    DrawKind fail = k;
    fail.atst = static_cast<int>(atst);
    fail.ainv = true;
    bool fail_writes = true;
    if (afail == 0) fail_writes = false;
    else if (afail == 1) fail.zwrite = false;
    else if (afail == 2) fail.write = 0;
    else {
        fail.write &= 0xEu;
        fail.zwrite = false;
    }
    if (fail_writes && fail.write == k.write && fail.zwrite == k.zwrite) {
        p.k[0].atst = 1;  // a failing pixel writes the same as a passing one
        return p;
    }
    if (fail_writes && fail.write == 0 && !fail.zwrite) fail_writes = false;
    if (atst == 0) {
        if (fail_writes) p.k[0] = fail;
        else p.n = 0;
        return p;
    }
    p.k[0].atst = static_cast<int>(atst);
    if (fail_writes) {
        p.k[1] = fail;
        p.n = 2;
    }
    return p;
}

id<MTLDepthStencilState> depth_state(int func, bool write) {
    if (!g_depth[write][func]) {
        MTLDepthStencilDescriptor *d = [MTLDepthStencilDescriptor new];
        d.depthCompareFunction = static_cast<MTLCompareFunction>(func);
        d.depthWriteEnabled = write;
        g_depth[write][func] = [g_device newDepthStencilStateWithDescriptor:d];
    }
    return g_depth[write][func];
}

std::unordered_map<std::uintptr_t, Cached> g_cached;

const Cached &plan_of(const Batch &b, bool depth) {
    const std::uintptr_t key = reinterpret_cast<std::uintptr_t>(&b) * 2 + (depth ? 1 : 0);
    auto it = g_cached.find(key);
    if (it != g_cached.end()) return it->second;
    Cached c;
    c.pl = plan(b, depth);
    for (int i = 0; i < c.pl.n; ++i) c.pso[i] = pipeline(c.pl.k[i]);
    return g_cached[key] = c;
}

}  // namespace ps2::gs::hwproto::detail
