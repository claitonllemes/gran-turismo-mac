// Implementation of texture replacement (interface in replace.hpp): a built-in XXH3-64, the manifest parser, PNG decoding with ImageIO, the
// table of replacements by texture key, and the loader thread that puts each file into a private Metal texture.

#include "replace.hpp"

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <Metal/Metal.h>

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <map>
#include <memory>
#include <set>
#include <sstream>
#include <thread>
#include <tuple>

namespace ps2::gs::hwreplace {

// ---- XXH3-64, seed 0 ----

namespace {

constexpr std::uint64_t kP32_1 = 0x9E3779B1u, kP32_2 = 0x85EBCA77u, kP32_3 = 0xC2B2AE3Du;
constexpr std::uint64_t kP64_1 = 0x9E3779B185EBCA87ull, kP64_2 = 0xC2B2AE3D27D4EB4Full, kP64_3 = 0x165667B19E3779F9ull, kP64_4 = 0x85EBCA77C2B2AE63ull,
                        kP64_5 = 0x27D4EB2F165667C5ull;

// The default secret (xxHash's kSecret).
constexpr std::uint8_t kSecret[192] = {
    0xb8, 0xfe, 0x6c, 0x39, 0x23, 0xa4, 0x4b, 0xbe, 0x7c, 0x01, 0x81, 0x2c, 0xf7, 0x21, 0xad, 0x1c, 0xde, 0xd4, 0x6d, 0xe9, 0x83, 0x90, 0x97, 0xdb, 0x72, 0x40, 0xa4, 0xa4,
    0xb7, 0xb3, 0x67, 0x1f, 0xcb, 0x79, 0xe6, 0x4e, 0xcc, 0xc0, 0xe5, 0x78, 0x82, 0x5a, 0xd0, 0x7d, 0xcc, 0xff, 0x72, 0x21, 0xb8, 0x08, 0x46, 0x74, 0xf7, 0x43, 0x24, 0x8e,
    0xe0, 0x35, 0x90, 0xe6, 0x81, 0x3a, 0x26, 0x4c, 0x3c, 0x28, 0x52, 0xbb, 0x91, 0xc3, 0x00, 0xcb, 0x88, 0xd0, 0x65, 0x8b, 0x1b, 0x53, 0x2e, 0xa3, 0x71, 0x64, 0x48, 0x97,
    0xa2, 0x0d, 0xf9, 0x4e, 0x38, 0x19, 0xef, 0x46, 0xa9, 0xde, 0xac, 0xd8, 0xa8, 0xfa, 0x76, 0x3f, 0xe3, 0x9c, 0x34, 0x3f, 0xf9, 0xdc, 0xbb, 0xc7, 0xc7, 0x0b, 0x4f, 0x1d,
    0x8a, 0x51, 0xe0, 0x4b, 0xcd, 0xb4, 0x59, 0x31, 0xc8, 0x9f, 0x7e, 0xc9, 0xd9, 0x78, 0x73, 0x64, 0xea, 0xc5, 0xac, 0x83, 0x34, 0xd3, 0xeb, 0xc3, 0xc5, 0x81, 0xa0, 0xff,
    0xfa, 0x13, 0x63, 0xeb, 0x17, 0x0d, 0xdd, 0x51, 0xb7, 0xf0, 0xda, 0x49, 0xd3, 0x16, 0x55, 0x26, 0x29, 0xd4, 0x68, 0x9e, 0x2b, 0x16, 0xbe, 0x58, 0x7d, 0x47, 0xa1, 0xfc,
    0x8f, 0xf8, 0xb8, 0xd1, 0x7a, 0xd0, 0x31, 0xce, 0x45, 0xcb, 0x3a, 0x8f, 0x95, 0x16, 0x04, 0x28, 0xaf, 0xd7, 0xfb, 0xca, 0xbb, 0x4b, 0x40, 0x7e,
};
constexpr std::size_t kSecretSize = sizeof kSecret, kStripe = 64, kAccs = 8, kConsume = 8, kMergeStart = 11, kLastAccStart = 7, kMidStart = 3, kMidLast = 17, kSecretMin = 136;

inline std::uint64_t r64(const std::uint8_t *p) {
    std::uint64_t v;
    std::memcpy(&v, p, 8);
    return v;  // little endian (arm64)
}
inline std::uint32_t r32(const std::uint8_t *p) {
    std::uint32_t v;
    std::memcpy(&v, p, 4);
    return v;
}
inline std::uint64_t rotl(std::uint64_t v, int r) { return (v << r) | (v >> (64 - r)); }
inline std::uint64_t fold(std::uint64_t a, std::uint64_t b) {
    const unsigned __int128 m = static_cast<unsigned __int128>(a) * b;
    return static_cast<std::uint64_t>(m) ^ static_cast<std::uint64_t>(m >> 64);
}
inline std::uint64_t avalanche(std::uint64_t h) {
    h ^= h >> 37;
    h *= 0x165667919E3779F9ull;
    return h ^ (h >> 32);
}
inline std::uint64_t avalanche64(std::uint64_t h) {  // XXH64's
    h ^= h >> 33;
    h *= kP64_2;
    h ^= h >> 29;
    h *= kP64_3;
    return h ^ (h >> 32);
}
inline std::uint64_t mix16(const std::uint8_t *in, const std::uint8_t *sec) { return fold(r64(in) ^ r64(sec), r64(in + 8) ^ r64(sec + 8)); }

std::uint64_t len_0to16(const std::uint8_t *in, std::size_t n) {
    if (n > 8) {
        const std::uint64_t lo = r64(in) ^ (r64(kSecret + 24) ^ r64(kSecret + 32)), hi = r64(in + n - 8) ^ (r64(kSecret + 40) ^ r64(kSecret + 48));
        return avalanche(n + __builtin_bswap64(lo) + hi + fold(lo, hi));
    }
    if (n >= 4) {
        const std::uint64_t v = (static_cast<std::uint64_t>(r32(in)) << 32) + r32(in + n - 4);
        std::uint64_t h = v ^ (r64(kSecret + 8) ^ r64(kSecret + 16));
        h ^= rotl(h, 49) ^ rotl(h, 24);
        h *= 0x9FB21C651E98DF25ull;
        h ^= (h >> 35) + n;
        h *= 0x9FB21C651E98DF25ull;
        return h ^ (h >> 28);
    }
    if (n > 0) {
        const std::uint32_t combo = (static_cast<std::uint32_t>(in[0]) << 16) | (static_cast<std::uint32_t>(in[n >> 1]) << 24) | in[n - 1] | (static_cast<std::uint32_t>(n) << 8);
        return avalanche64(combo ^ static_cast<std::uint64_t>(r32(kSecret) ^ r32(kSecret + 4)));
    }
    return avalanche64(r64(kSecret + 56) ^ r64(kSecret + 64));
}

std::uint64_t len_17to128(const std::uint8_t *in, std::size_t n) {
    std::uint64_t acc = n * kP64_1;
    if (n > 32) {
        if (n > 64) {
            if (n > 96) acc += mix16(in + 48, kSecret + 96) + mix16(in + n - 64, kSecret + 112);
            acc += mix16(in + 32, kSecret + 64) + mix16(in + n - 48, kSecret + 80);
        }
        acc += mix16(in + 16, kSecret + 32) + mix16(in + n - 32, kSecret + 48);
    }
    acc += mix16(in, kSecret) + mix16(in + n - 16, kSecret + 16);
    return avalanche(acc);
}

std::uint64_t len_129to240(const std::uint8_t *in, std::size_t n) {
    std::uint64_t acc = n * kP64_1;
    for (std::size_t i = 0; i < 8; ++i) acc += mix16(in + 16 * i, kSecret + 16 * i);
    acc = avalanche(acc);
    for (std::size_t i = 8; i < n / 16; ++i) acc += mix16(in + 16 * i, kSecret + 16 * (i - 8) + kMidStart);
    acc += mix16(in + n - 16, kSecret + kSecretMin - kMidLast);
    return avalanche(acc);
}

inline void accumulate_512(std::uint64_t *acc, const std::uint8_t *in, const std::uint8_t *sec) {
    for (std::size_t i = 0; i < kAccs; ++i) {
        const std::uint64_t v = r64(in + 8 * i), k = v ^ r64(sec + 8 * i);
        acc[i ^ 1] += v;
        acc[i] += (k & 0xFFFFFFFFull) * (k >> 32);
    }
}

std::uint64_t len_long(const std::uint8_t *in, std::size_t n) {
    std::uint64_t acc[kAccs] = {kP32_3, kP64_1, kP64_2, kP64_3, kP64_4, kP32_2, kP64_5, kP32_1};
    const std::size_t stripes = (kSecretSize - kStripe) / kConsume, block = kStripe * stripes, blocks = (n - 1) / block;
    for (std::size_t b = 0; b < blocks; ++b) {
        for (std::size_t s = 0; s < stripes; ++s) accumulate_512(acc, in + b * block + s * kStripe, kSecret + s * kConsume);
        for (std::size_t i = 0; i < kAccs; ++i) {
            std::uint64_t a = acc[i];
            a ^= a >> 47;
            a ^= r64(kSecret + kSecretSize - kStripe + 8 * i);
            acc[i] = a * kP32_1;
        }
    }
    const std::size_t last = ((n - 1) - block * blocks) / kStripe;
    for (std::size_t s = 0; s < last; ++s) accumulate_512(acc, in + blocks * block + s * kStripe, kSecret + s * kConsume);
    accumulate_512(acc, in + n - kStripe, kSecret + kSecretSize - kStripe - kLastAccStart);
    std::uint64_t h = n * kP64_1;
    for (std::size_t i = 0; i < 4; ++i) h += fold(acc[2 * i] ^ r64(kSecret + kMergeStart + 16 * i), acc[2 * i + 1] ^ r64(kSecret + kMergeStart + 16 * i + 8));
    return avalanche(h);
}

}  // namespace

std::uint64_t xxh3_64(const void *data, std::size_t len) {
    const auto *in = static_cast<const std::uint8_t *>(data);
    if (len <= 16) return len_0to16(in, len);
    if (len <= 128) return len_17to128(in, len);
    if (len <= 240) return len_129to240(in, len);
    return len_long(in, len);
}

// ---- Manifest ----

namespace {

constexpr const char *kHeader = "# gt4 replacement manifest 1";

bool number(const std::string &s, std::uint32_t &out) {
    if (s.empty() || s.size() > 9) return false;
    out = 0;
    for (const char ch : s) {
        if (ch < '0' || ch > '9') return false;
        out = out * 10 + static_cast<std::uint32_t>(ch - '0');
    }
    return true;
}

bool key(const std::string &s, std::uint64_t &out) {
    if (s.size() != 16) return false;
    out = 0;
    for (const char ch : s) {
        const int d = ch >= '0' && ch <= '9' ? ch - '0' : ch >= 'a' && ch <= 'f' ? ch - 'a' + 10 : ch >= 'A' && ch <= 'F' ? ch - 'A' + 10 : -1;
        if (d < 0) return false;
        out = out << 4 | static_cast<std::uint64_t>(d);
    }
    return true;
}

}  // namespace

bool parse_manifest(const std::string &text, std::vector<Entry> &out, std::string &error) {
    std::istringstream lines(text);
    std::string line;
    if (!std::getline(lines, line) || line != kHeader) {
        error = "no header";
        return false;
    }
    for (int n = 2; std::getline(lines, line); ++n) {
        if (line.empty() || line[0] == '#') continue;
        std::vector<std::string> f;
        for (std::size_t at = 0;;) {
            const std::size_t tab = line.find('\t', at);
            f.push_back(line.substr(at, tab == std::string::npos ? std::string::npos : tab - at));
            if (tab == std::string::npos) break;
            at = tab + 1;
        }
        const std::string where = "line " + std::to_string(n) + ": ";
        if (f.size() != 9) {
            error = where + std::to_string(f.size()) + " fields";
            return false;
        }
        Entry e;
        std::uint32_t *nums[] = {&e.psm, &e.tw, &e.th, &e.width, &e.rows};
        for (int i = 0; i < 5; ++i)
            if (!number(f[static_cast<std::size_t>(i)], *nums[i])) {
                error = where + "field " + std::to_string(i + 1) + " is \"" + f[static_cast<std::size_t>(i)] + "\"";
                return false;
            }
        if (!key(f[5], e.region_key) || !key(f[6], e.clut_key)) {
            error = where + "key";
            return false;
        }
        if (!number(f[7], e.scale) || e.scale == 0 || e.scale > 16) {
            error = where + "scale \"" + f[7] + "\"";
            return false;
        }
        e.file = f[8];
        if (e.file.empty() || e.file[0] == '/' || ("/" + e.file + "/").find("/../") != std::string::npos) {
            error = where + "file \"" + e.file + "\"";
            return false;
        }
        if (e.tw > 10 || e.th > 10 || e.width == 0 || e.rows == 0 || e.width > (1u << e.tw) || e.rows > (1u << e.th)) {
            error = where + "region " + std::to_string(e.width) + "x" + std::to_string(e.rows) + " in 2^" + std::to_string(e.tw) + " x 2^" + std::to_string(e.th);
            return false;
        }
        out.push_back(std::move(e));
    }
    return true;
}

// ---- Files ----

bool decode_file(const std::string &path, const Entry &e, std::vector<std::uint32_t> &texels, std::string &error) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path.c_str()]];
        CGImageSourceRef src = CGImageSourceCreateWithURL((__bridge CFURLRef)url, nullptr);
        if (!src) {
            error = "cannot read";
            return false;
        }
        CGImageRef img = CGImageSourceCreateImageAtIndex(src, 0, (__bridge CFDictionaryRef) @{(id)kCGImageSourceShouldCache : @NO});
        CFRelease(src);
        if (!img) {
            error = "not an image";
            return false;
        }
        const std::size_t w = CGImageGetWidth(img), h = CGImageGetHeight(img), stride = CGImageGetBytesPerRow(img);
        const CGImageAlphaInfo alpha = CGImageGetAlphaInfo(img);
        const CGBitmapInfo order = CGImageGetBitmapInfo(img) & kCGBitmapByteOrderMask;
        const bool rgba = CGImageGetBitsPerComponent(img) == 8 && CGImageGetBitsPerPixel(img) == 32 && alpha == kCGImageAlphaLast &&
                          (order == kCGBitmapByteOrderDefault || order == kCGBitmapByteOrder32Big);
        bool ok = false;
        if (w != static_cast<std::size_t>(e.width) * e.scale || h != static_cast<std::size_t>(e.rows) * e.scale) {
            error = std::to_string(w) + "x" + std::to_string(h) + ", the manifest says " + std::to_string(e.width * e.scale) + "x" + std::to_string(e.rows * e.scale);
        } else if (!rgba) {
            error = "not 8-bit RGBA with straight alpha";
        } else if (CFDataRef data = CGDataProviderCopyData(CGImageGetDataProvider(img))) {
            const std::uint8_t *p = CFDataGetBytePtr(data);
            if (static_cast<std::size_t>(CFDataGetLength(data)) < stride * (h - 1) + w * 4) {
                error = "short pixel data";
            } else {
                texels.resize(w * h);
                for (std::size_t y = 0; y < h; ++y)
                    for (std::size_t x = 0; x < w; ++x) {
                        const std::uint8_t *q = p + y * stride + x * 4;
                        // PNG alpha 255 is the GS's 0x80 (opaque): rounded to the nearest of 0..128.
                        const std::uint32_t a = (static_cast<std::uint32_t>(q[3]) * 128u + 127u) / 255u;
                        texels[y * w + x] = q[0] | (static_cast<std::uint32_t>(q[1]) << 8) | (static_cast<std::uint32_t>(q[2]) << 16) | (a << 24);
                    }
                ok = true;
            }
            CFRelease(data);
        } else {
            error = "no pixel data";
        }
        CGImageRelease(img);
        return ok;
    }
}

// ---- The table ----

namespace {

struct Table {
    id<MTLDevice> device = nil;
    std::vector<std::unique_ptr<Replacement>> all;
    std::set<std::tuple<std::uint32_t, std::uint32_t, std::uint32_t>> sizes;
    std::map<std::tuple<std::uint32_t, std::uint32_t, std::uint32_t, std::uint64_t>, std::vector<Replacement *>> by_clut;
};
Table *g_table = nullptr;  // made once by start(), never freed: the loader thread may outlive the renderer

// The loader thread: each file decoded, put in a private texture by a blit on a queue of its own, then published. `todo` comes from the folder `dir`.
void load(id<MTLDevice> device, std::string dir, std::vector<Replacement *> todo) {
    @autoreleasepool {
        const auto t0 = std::chrono::steady_clock::now();
        id<MTLCommandQueue> queue = [device newCommandQueue];
        queue.label = @"Texture replacements";
        std::size_t bytes = 0, loaded = 0;
        std::vector<std::uint32_t> texels;
        for (Replacement *r : todo) {
            @autoreleasepool {
                std::string error;
                if (!decode_file(r->dir + "/" + r->e.file, r->e, texels, error)) {
                    std::fprintf(stderr, "[hw] replacement %s: %s\n", r->e.file.c_str(), error.c_str());
                    continue;
                }
                const NSUInteger w = r->e.width * r->e.scale, h = r->e.rows * r->e.scale;
                MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Uint width:w height:h mipmapped:false];
                td.usage = MTLTextureUsageShaderRead;
                td.storageMode = MTLStorageModePrivate;
                id<MTLTexture> t = [device newTextureWithDescriptor:td];
                id<MTLBuffer> up = [device newBufferWithBytes:texels.data() length:texels.size() * 4 options:MTLResourceStorageModeShared];
                if (!t || !up) {
                    std::fprintf(stderr, "[hw] replacement %s: no texture\n", r->e.file.c_str());
                    continue;
                }
                id<MTLCommandBuffer> cb = [queue commandBuffer];
                id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
                [blit copyFromBuffer:up sourceOffset:0 sourceBytesPerRow:w * 4 sourceBytesPerImage:w * h * 4 sourceSize:MTLSizeMake(w, h, 1) toTexture:t destinationSlice:0
                       destinationLevel:0
                      destinationOrigin:MTLOriginMake(0, 0, 0)];
                [blit endEncoding];
                [cb commit];
                [cb waitUntilCompleted];
                if (cb.status != MTLCommandBufferStatusCompleted) {
                    std::fprintf(stderr, "[hw] replacement %s: upload failed\n", r->e.file.c_str());
                    continue;
                }
                t.label = [NSString stringWithUTF8String:r->e.file.c_str()];
                r->tex = t;
                r->ready.store(true, std::memory_order_release);
                bytes += w * h * 4;
                ++loaded;
            }
        }
        const double ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
        std::fprintf(stderr, "[hw] replacements: %zu of %zu files loaded from %s in %.0f ms, %.1f MB\n", loaded, todo.size(), dir.c_str(), ms, bytes / 1048576.0);
    }
}

}  // namespace

// Entries whose decoded texels are over this many bytes are lazy: the fonts' (1 to 10 MB each) are loaded at start so text never shows the original first; a map tile is
// 6 MB at 4x and the sixteen are 100 MB, which a race never needs.
constexpr std::size_t kLazyBytes = 4u << 20;

namespace {

// One folder's manifests, appended to `entries`. False (printed) when it has none or one does not parse; `entries` is left as it was then.
bool read_folder(const std::string &dir, std::vector<Entry> &entries) {
    // The fonts' set (#262): PS2_HW_REPLACE_SET=outfit reads manifest.outfit.tsv in place of manifest.tsv where the folder has one (the fonts'); a pack has only
    // manifest.tsv. The map's is read either way.
    std::string first = "manifest.tsv";
    if (const char *set = std::getenv("PS2_HW_REPLACE_SET"); set && *set) {
        const std::string name = std::string("manifest.") + set + ".tsv";
        if (std::ifstream(dir + "/" + name)) first = name;
    }
    std::vector<Entry> got;
    bool any = false;
    for (const std::string &name : {first, std::string("manifest.map.tsv")}) {
        std::ifstream in(dir + "/" + name, std::ios::binary);
        if (!in) continue;
        std::stringstream text;
        text << in.rdbuf();
        std::string error;
        if (!parse_manifest(text.str(), got, error)) {
            std::fprintf(stderr, "[hw] replacements: %s/%s, %s; the folder is skipped\n", dir.c_str(), name.c_str(), error.c_str());
            return false;
        }
        any = true;
    }
    if (!any) {
        std::fprintf(stderr, "[hw] replacements: no %s/%s; the folder is skipped\n", dir.c_str(), first.c_str());
        return false;
    }
    for (Entry &e : got) entries.push_back(std::move(e));
    return true;
}

}  // namespace

bool start(id<MTLDevice> device, const std::string &dirs) {
    if (g_table) return true;
    auto t = std::make_unique<Table>();
    t->device = device;
    std::vector<std::pair<std::string, std::vector<Replacement *>>> todo;  // per folder, in order
    for (std::size_t at = 0; at <= dirs.size();) {
        std::size_t end = dirs.find(':', at);
        if (end == std::string::npos) end = dirs.size();
        const std::string dir = dirs.substr(at, end - at);
        at = end + 1;
        std::vector<Entry> entries;
        if (dir.empty() || !read_folder(dir, entries)) continue;
        todo.emplace_back(dir, std::vector<Replacement *>{});
        for (Entry &e : entries) {
            auto r = std::make_unique<Replacement>();
            r->e = std::move(e);
            r->dir = dir;
            r->lazy = static_cast<std::size_t>(r->e.width) * r->e.scale * r->e.rows * r->e.scale * 4 > kLazyBytes;
            t->sizes.emplace(r->e.psm, r->e.tw, r->e.th);
            t->by_clut[{r->e.psm, r->e.tw, r->e.th, r->e.clut_key}].push_back(r.get());
            if (!r->lazy) {
                r->requested.store(true);
                todo.back().second.push_back(r.get());
            }
            t->all.push_back(std::move(r));
        }
    }
    if (todo.empty()) return false;
    g_table = t.release();
    for (auto &[dir, list] : todo) std::thread(load, device, dir, std::move(list)).detach();
    return true;
}

void request(Replacement *r) {
    if (!g_table || !r->lazy || r->requested.exchange(true)) return;
    std::thread(load, g_table->device, r->dir, std::vector<Replacement *>{r}).detach();
}

bool sized(std::uint32_t psm, std::uint32_t tw, std::uint32_t th) { return g_table && g_table->sizes.count({psm, tw, th}) != 0; }

std::span<Replacement *const> candidates(std::uint32_t psm, std::uint32_t tw, std::uint32_t th, std::uint64_t clut_key) {
    if (!g_table) return {};
    const auto it = g_table->by_clut.find({psm, tw, th, clut_key});
    if (it == g_table->by_clut.end()) return {};
    return {it->second.data(), it->second.size()};
}

}  // namespace ps2::gs::hwreplace
