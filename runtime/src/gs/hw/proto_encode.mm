// gs-replay --metal prototype: encoding one recorded frame in a schedule into a command buffer (`encode`), the target textures per
// scale and version, and the Metal setup (`setup`).
// Part of hwproto; what the proto*.mm files share is in proto_state.hpp (#293).

#include "proto_state.hpp"

namespace ps2::gs::hwproto::detail {

constexpr std::uint32_t kAtlasColumns = 16;

std::uint32_t rows_of(const Target &t) { return std::max(32u, (static_cast<std::uint32_t>(t.rows) + 31u) & ~31u); }
std::uint32_t cols_of(const Target &t) { return std::min(t.bw * 64, std::max(64u, (static_cast<std::uint32_t>(t.cols) + 63u) & ~63u)); }

id<MTLTexture> texture_of(Textures &tx, int target, int version) {
    auto key = std::make_pair(target, version);
    auto it = tx.pool.find(key);
    if (it != tx.pool.end()) return it->second;
    const Target &t = g_targets[static_cast<std::size_t>(target)];
    MTLTextureDescriptor *d = [MTLTextureDescriptor new];
    d.textureType = MTLTextureType2D;
    d.pixelFormat = t.kind == kZ ? MTLPixelFormatDepth32Float : MTLPixelFormatRGBA8Unorm;
    d.width = static_cast<NSUInteger>(std::ceil(cols_of(t) * tx.scale));
    d.height = static_cast<NSUInteger>(std::ceil(rows_of(t) * tx.scale));
    d.storageMode = MTLStorageModePrivate;
    d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
    id<MTLTexture> tex = [g_device newTextureWithDescriptor:d];
    return tx.pool[key] = tex;
}

id<MTLTexture> copy_of(Textures &tx, int target) {
    auto it = tx.copies.find(target);
    if (it != tx.copies.end()) return it->second;
    id<MTLTexture> base = texture_of(tx, target, 0);
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:base.pixelFormat width:base.width height:base.height mipmapped:NO];
    d.storageMode = MTLStorageModePrivate;
    d.usage = MTLTextureUsageShaderRead;
    return tx.copies[target] = [g_device newTextureWithDescriptor:d];
}

// Encodes one recorded frame in the given schedule into `cb`. `skip_view` leaves out the batches
// that read a target through GS addresses (GT4's colour LUT loop), to see what that loop costs.
// `lut_only` encodes nothing but that loop (the batches that read a target through GS addresses, and the strips that use a palette drawn by them), in the groups the schedule
// made of them: the loop on its own, to time it and to check it from the same input as the CPU renderer had.
Stats encode(id<MTLCommandBuffer> cb, const Frame &f, const std::vector<Group> &order, Textures &tx, bool rename, bool skip_view, bool lut_only) {
    Stats st;
    if (f.b.empty()) return st;
    id<MTLBuffer> vb = [g_device newBufferWithBytes:f.v.data() length:std::max<std::size_t>(f.v.size() * sizeof(Vtx), 16) options:MTLResourceStorageModeShared];
    static const std::uint32_t zeros[4] = {};
    id<MTLBuffer> cbuf = [g_device newBufferWithBytes:(f.clut.empty() ? static_cast<const void *>(zeros) : f.clut.data()) length:std::max<std::size_t>(f.clut.size() * 4, 16)
                                              options:MTLResourceStorageModeShared];
    const std::size_t np = f.p.size();
    std::vector<int> pass_group(np, -1), version(g_targets.size(), 0), next_version(g_targets.size(), 1);
    std::vector<id<MTLTexture>> written(np, nil);
    std::vector<simd_uint2> written_at(np, simd_uint2{0, 0});
    std::vector<bool> done(np, false);
    for (std::size_t g = 0; g < order.size(); ++g)
        for (int p : order[g].passes) pass_group[static_cast<std::size_t>(p)] = static_cast<int>(g);
    // Passes that read each target (through a texture or a CLUT), for renaming.
    std::vector<std::vector<int>> readers(g_targets.size());
    for (std::size_t i = 0; i < np; ++i)
        for (int bi : f.p[i].batches) {
            const Batch &b = f.b[static_cast<std::size_t>(bi)];
            if (b.src_target >= 0) readers[static_cast<std::size_t>(b.src_target)].push_back(static_cast<int>(i));
            if (b.clut_target >= 0) readers[static_cast<std::size_t>(b.clut_target)].push_back(static_cast<int>(i));
        }
    // The texture holding target t as pass p (capture order) saw it: the latest earlier writer's,
    // and where in it (an atlas slot).
    const auto as_seen_by = [&](int t, int p, simd_uint2 *at = nullptr) -> id<MTLTexture> {
        for (int q = p - 1; q >= 0; --q)
            if (f.p[static_cast<std::size_t>(q)].color == t && written[static_cast<std::size_t>(q)]) {
                if (at) *at = written_at[static_cast<std::size_t>(q)];
                return written[static_cast<std::size_t>(q)];
            }
        if (at) *at = simd_uint2{0, 0};
        return texture_of(tx, t, 0);
    };
    const simd_float2 scale = {static_cast<float>(tx.scale), static_cast<float>(tx.scale)};
    const auto in_loop = [](const Batch &b) { return b.src == kSrcView || b.src == kSrcIndexed; };
    for (const Group &g : order) {
        if (lut_only) {
            bool any = false;
            for (int p : g.passes)
                for (int bi : f.p[static_cast<std::size_t>(p)].batches) any = any || in_loop(f.b[static_cast<std::size_t>(bi)]);
            if (!any) continue;
        }
        const int t = g.color;
        const int first = g.passes.front();
        // Renaming: a reader earlier in capture order that has not run yet needs what is there now.
        bool fresh_covered = false;
        const Target &target = g_targets[static_cast<std::size_t>(t)];
        id<MTLTexture> atlas = nil;
        if (g.atlas) {
            const int slots = static_cast<int>(g.passes.size());
            id<MTLTexture> a = tx.atlases[{t, slots}];
            if (!a) {
                const std::uint32_t cols = std::min<std::uint32_t>(kAtlasColumns, static_cast<std::uint32_t>(slots));
                const std::uint32_t rows = (static_cast<std::uint32_t>(slots) + kAtlasColumns - 1) / kAtlasColumns;
                MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm
                                                                                             width:static_cast<NSUInteger>(std::ceil(cols * cols_of(target) * tx.scale))
                                                                                            height:static_cast<NSUInteger>(std::ceil(rows * rows_of(target) * tx.scale))
                                                                                         mipmapped:NO];
                d.storageMode = MTLStorageModePrivate;
                d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
                a = [g_device newTextureWithDescriptor:d];
                tx.atlases[{t, slots}] = a;
            }
            atlas = a;
            fresh_covered = true;
        } else if (rename) {
            bool pending = false;
            for (int r : readers[static_cast<std::size_t>(t)])
                if (r < first && !done[static_cast<std::size_t>(r)] && pass_group[static_cast<std::size_t>(r)] != pass_group[static_cast<std::size_t>(first)]) pending = true;
            if (pending) {
                id<MTLTexture> old = texture_of(tx, t, version[static_cast<std::size_t>(t)]);
                version[static_cast<std::size_t>(t)] = next_version[static_cast<std::size_t>(t)]++;
                id<MTLTexture> fresh = texture_of(tx, t, version[static_cast<std::size_t>(t)]);
                const Target &tt = g_targets[static_cast<std::size_t>(t)];
                const bool covers = g.x0 <= 0 && g.y0 <= 0 && g.x1 >= static_cast<int>(cols_of(tt)) - 1 && g.y1 >= static_cast<int>(rows_of(tt)) - 1;
                fresh_covered = covers && !lut_only;  // the LUT loop alone keeps what was seeded under the draws it leaves out
                if (!fresh_covered) {
                    id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
                    [bl copyFromTexture:old toTexture:fresh];
                    [bl endEncoding];
                }
                ++st.renames;
            }
        }
        id<MTLTexture> color = atlas ? atlas : texture_of(tx, t, version[static_cast<std::size_t>(t)]);
        id<MTLTexture> depth = g.z >= 0 ? texture_of(tx, g.z, 0) : nil;
        const auto slot_of = [&](std::size_t k) -> simd_uint2 {
            if (!atlas) return simd_uint2{0, 0};
            return simd_uint2{static_cast<std::uint32_t>(k % kAtlasColumns) * cols_of(target), static_cast<std::uint32_t>(k / kAtlasColumns) * rows_of(target)};
        };
        // Copies of what this group's batches read of its own attachments, made before it.
        std::vector<int> copied;
        for (int p : g.passes)
            for (int bi : f.p[static_cast<std::size_t>(p)].batches) {
                const Batch &b = f.b[static_cast<std::size_t>(bi)];
                for (int s : {b.src_target, b.clut_target}) {
                    if (s < 0) continue;
                    id<MTLTexture> seen = s == t ? as_seen_by(s, p) : nil;
                    if ((s == t && seen == color) || s == g.z) {
                        if (std::find(copied.begin(), copied.end(), s) == copied.end()) copied.push_back(s);
                    }
                }
            }
        for (int s : copied) {
            id<MTLTexture> from = s == g.z ? depth : color;
            id<MTLTexture> to = copy_of(tx, s);
            if (from.pixelFormat != to.pixelFormat) continue;
            id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
            [bl copyFromTexture:from toTexture:to];
            [bl endEncoding];
            ++st.copies;
        }
        MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
        rp.colorAttachments[0].texture = color;
        rp.colorAttachments[0].loadAction = fresh_covered ? MTLLoadActionDontCare : MTLLoadActionLoad;
        rp.colorAttachments[0].storeAction = MTLStoreActionStore;
        if (depth) {
            rp.depthAttachment.texture = depth;
            rp.depthAttachment.loadAction = MTLLoadActionLoad;
            rp.depthAttachment.storeAction = MTLStoreActionStore;
        }
        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rp];
        ++st.groups;
        [enc setVertexBuffer:vb offset:0 atIndex:0];
        [enc setFragmentBuffer:g_tables offset:0 atIndex:1];
        [enc setFragmentBuffer:cbuf offset:0 atIndex:2];
        const simd_float2 size = {static_cast<float>(color.width), static_cast<float>(color.height)};
        for (std::size_t member = 0; member < g.passes.size(); ++member) {
            const int p = g.passes[member];
            const simd_uint2 slot = slot_of(member);
            for (int bi : f.p[static_cast<std::size_t>(p)].batches) {
                const Batch &b = f.b[static_cast<std::size_t>(bi)];
                if (skip_view && in_loop(b)) {
                    ++st.skipped;
                    continue;
                }
                if (lut_only && !in_loop(b)) continue;
                const Cached &cached = plan_of(b, depth != nil);
                const Plan &pl = cached.pl;
                if (!pl.n) continue;
                const Context &c = b.c;
                DrawU u{};
                u.scale = scale;
                u.target = size;
                u.origin = {static_cast<float>(slot.x), static_cast<float>(slot.y)};
                const std::uint32_t tw = 1u << std::min<std::uint32_t>((c.tex0 >> 26) & 15u, 10u), th = 1u << std::min<std::uint32_t>((c.tex0 >> 30) & 15u, 10u);
                u.tex_size = {static_cast<float>(tw), static_cast<float>(th)};
                const std::uint32_t wms = c.clamp & 3u, wmt = (c.clamp >> 2) & 3u;
                u.wrap = (wms == 1 ? 1u : 0u) | (wmt == 1 ? 2u : 0u) | (wms == 2 ? 4u : 0u) | (wmt == 2 ? 8u : 0u) | (wms == 3 ? 16u : 0u) | (wmt == 3 ? 32u : 0u);
                u.region = {static_cast<float>((c.clamp >> 4) & 0x3FFu), static_cast<float>((c.clamp >> 24) & 0x3FFu), static_cast<float>((c.clamp >> 14) & 0x3FFu),
                            static_cast<float>((c.clamp >> 34) & 0x3FFu)};
                u.aref = static_cast<std::uint32_t>(c.test >> 4) & 0xFFu;
                const std::uint32_t C = static_cast<std::uint32_t>(c.alpha >> 4) & 3u;
                u.fix = C == 0 ? -1.0f : static_cast<float>(static_cast<std::uint32_t>(c.alpha >> 32) & 0xFFu) / 128.0f;
                u.fogcol = static_cast<std::uint32_t>(b.fogcol) & 0xFFFFFFu;
                u.fbmask = static_cast<std::uint32_t>(c.frame >> 32);
                u.ta0 = static_cast<std::uint32_t>(b.texa) & 0xFFu;
                u.ta1 = static_cast<std::uint32_t>(b.texa >> 32) & 0xFFu;
                u.aem = (b.texa >> 15) & 1u;
                u.tbp = static_cast<std::uint32_t>(c.tex0) & 0x3FFFu;
                u.tbw = static_cast<std::uint32_t>(c.tex0 >> 14) & 0x3Fu;
                u.csa = static_cast<std::uint32_t>(c.tex0 >> 56) & 0x1Fu;
                const std::uint32_t cpsm = static_cast<std::uint32_t>(c.tex0 >> 51) & 0xFu;
                u.cpsm16 = (cpsm == PSMCT32 || cpsm == PSMCT24) ? 0u : 1u;
                u.psm24 = bits(static_cast<std::uint32_t>(c.frame >> 24) & 0x3Fu) == 24 ? 1u : 0u;
                u.clut_offset = b.clut_offset;
                u.src_scale = static_cast<float>(tx.scale);
                id<MTLTexture> tex = g_dummy, src = g_dummy, clut_t = g_dummy;
                if ((b.src == kSrcDecoded || b.src == kSrcIndexed) && b.tex >= 0) tex = g_decoded_tex[static_cast<std::size_t>(b.tex)];
                const auto source = [&](int s, simd_uint2 &at) -> id<MTLTexture> {
                    id<MTLTexture> seen = as_seen_by(s, p, &at);
                    if (seen == color || seen == depth) seen = copy_of(tx, s);
                    if (seen.pixelFormat != MTLPixelFormatRGBA8Unorm) seen = g_dummy;
                    return seen;
                };
                if (b.src_target >= 0 && (b.src == kSrcTarget || b.src == kSrcView)) {
                    src = source(b.src_target, u.src_origin);
                    const Target &s = g_targets[static_cast<std::size_t>(b.src_target)];
                    u.src_size = {static_cast<float>(src.width / tx.scale), static_cast<float>(src.height / tx.scale)};
                    u.src_offset = {b.ox, b.oy};
                    u.sbp = s.page * 32;
                    u.sbw = s.bw;
                    if (b.src == kSrcTarget) u.psm24 = bits(static_cast<std::uint32_t>(c.tex0 >> 20) & 0x3Fu) == 24 ? 1u : 0u;
                }
                if (b.clut_target >= 0) clut_t = source(b.clut_target, u.clut_origin);
                const std::uint32_t sc0x = static_cast<std::uint32_t>(c.scissor) & 0x7FFu, sc1x = static_cast<std::uint32_t>(c.scissor >> 16) & 0x7FFu;
                const std::uint32_t sc0y = static_cast<std::uint32_t>(c.scissor >> 32) & 0x7FFu, sc1y = static_cast<std::uint32_t>(c.scissor >> 48) & 0x7FFu;
                MTLScissorRect sr;
                const auto lo = [&](std::uint32_t v, NSUInteger lim) { return std::min<NSUInteger>(static_cast<NSUInteger>(std::ceil(v * tx.scale)), lim); };
                std::uint32_t x0 = sc0x, y0 = sc0y, x1 = sc1x + 1, y1 = sc1y + 1;
                if (atlas) {
                    x1 = std::min(x1, cols_of(target)) + slot.x, y1 = std::min(y1, rows_of(target)) + slot.y;
                    x0 = std::min(x0 + slot.x, x1), y0 = std::min(y0 + slot.y, y1);
                }
                sr.x = lo(x0, color.width);
                sr.y = lo(y0, color.height);
                sr.width = lo(x1, color.width) - sr.x;
                sr.height = lo(y1, color.height) - sr.y;
                if (!sr.width || !sr.height) continue;
                [enc setScissorRect:sr];
                [enc setVertexBytes:&u length:sizeof u atIndex:1];
                [enc setFragmentBytes:&u length:sizeof u atIndex:0];
                [enc setFragmentTexture:tex atIndex:0];
                [enc setFragmentTexture:src atIndex:1];
                [enc setFragmentTexture:clut_t atIndex:2];
                const int si = (pl.k[0].bilinear ? 4 : 0) | (wms == 1 || wms == 2 ? 1 : 0) | (wmt == 1 || wmt == 2 ? 2 : 0);
                [enc setFragmentSamplerState:g_samplers[b.src == kSrcTarget ? ((pl.k[0].bilinear ? 4 : 0) | 3) : si] atIndex:0];
                const MTLPrimitiveType type = b.topo == 0 ? MTLPrimitiveTypeTriangle : b.topo == 1 ? MTLPrimitiveTypeLine : MTLPrimitiveTypePoint;
                for (int i = 0; i < pl.n; ++i) {
                    [enc setRenderPipelineState:cached.pso[i]];
                    if (depth) [enc setDepthStencilState:depth_state(pl.k[i].zfunc, pl.k[i].zwrite)];
                    [enc drawPrimitives:type vertexStart:b.first vertexCount:b.count];
                    ++st.draws;
                }
            }
        }
        [enc endEncoding];
        for (std::size_t member = 0; member < g.passes.size(); ++member) {
            const std::size_t p = static_cast<std::size_t>(g.passes[member]);
            written[p] = color;
            written_at[p] = slot_of(member);
            done[p] = true;
        }
    }
    for (std::size_t p = 0; p < np; ++p)
        if (written[p]) {
            tx.last[f.p[p].color] = written[p];
            tx.last_at[f.p[p].color] = written_at[p];
        }
    return st;
}

void setup() {
    g_device = MTLCreateSystemDefaultDevice();
    g_queue = [g_device newCommandQueue];
    NSError *err = nil;
    MTLCompileOptions *opts = [MTLCompileOptions new];
    opts.languageVersion = MTLLanguageVersion3_0;
    g_library = [g_device newLibraryWithSource:@(kShader) options:opts error:&err];
    if (!g_library) {
        std::fprintf(stderr, "[metal] shader: %s\n", err.localizedDescription.UTF8String);
        std::exit(1);
    }
    std::vector<std::uint32_t> tables;
    swizzle_tables(tables);
    tables.resize(45056);
    tables.insert(tables.end(), g_inverse32.begin(), g_inverse32.end());
    g_tables = [g_device newBufferWithBytes:tables.data() length:tables.size() * 4 options:MTLResourceStorageModeShared];
    for (int i = 0; i < 8; ++i) {
        MTLSamplerDescriptor *d = [MTLSamplerDescriptor new];
        d.minFilter = d.magFilter = (i & 4) ? MTLSamplerMinMagFilterLinear : MTLSamplerMinMagFilterNearest;
        d.sAddressMode = (i & 1) ? MTLSamplerAddressModeClampToEdge : MTLSamplerAddressModeRepeat;
        d.tAddressMode = (i & 2) ? MTLSamplerAddressModeClampToEdge : MTLSamplerAddressModeRepeat;
        g_samplers[i] = [g_device newSamplerStateWithDescriptor:d];
    }
    MTLTextureDescriptor *dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:1 height:1 mipmapped:NO];
    g_dummy = [g_device newTextureWithDescriptor:dd];
    // Decoded textures: private, without ShaderWrite, so the GPU may compress them (#63).
    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
    id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
    for (const Decoded &d : g_decoded) {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:d.w height:d.h mipmapped:NO];
        td.storageMode = MTLStorageModePrivate;
        td.usage = MTLTextureUsageShaderRead;
        id<MTLTexture> tex = [g_device newTextureWithDescriptor:td];
        id<MTLBuffer> staging = [g_device newBufferWithBytes:d.rgba.data() length:d.rgba.size() * 4 options:MTLResourceStorageModeShared];
        [bl copyFromBuffer:staging sourceOffset:0 sourceBytesPerRow:d.w * 4 sourceBytesPerImage:d.w * d.h * 4 sourceSize:MTLSizeMake(d.w, d.h, 1) toTexture:tex destinationSlice:0
               destinationLevel:0
              destinationOrigin:MTLOriginMake(0, 0, 0)];
        g_decoded_tex.push_back(tex);
    }
    [bl endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    MTLRenderPipelineDescriptor *fd = [MTLRenderPipelineDescriptor new];
    fd.vertexFunction = [g_library newFunctionWithName:@"fill_vs"];
    fd.fragmentFunction = [g_library newFunctionWithName:@"fill_fs"];
    fd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
    g_fill = [g_device newRenderPipelineStateWithDescriptor:fd error:&err];
}

}  // namespace ps2::gs::hwproto::detail
