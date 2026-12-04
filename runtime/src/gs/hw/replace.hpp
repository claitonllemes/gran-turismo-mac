#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <span>
#include <string>
#include <vector>

#ifdef __OBJC__
#import <Metal/Metal.h>
#endif

// Texture replacement (#240, epic #243): textures the game draws are replaced by pictures `prep fonts` (#242) generated from the player's disc, found by content.
//
// The manifest (`prep/src/manifest.rs` is the reference) lists entries: PSM, TEX0's TW and TH, a region (width and rows from the texture's corner), the XXH3-64 of the
// texture's indices over that region (one byte per texel, row by row), the XXH3-64 of the 16 CT32 CLUT entries the texture reads (u32 little endian), the replacement's
// scale and its file: an RGBA PNG of the region at that scale, the CLUT applied, straight alpha with 255 for the GS's 0x80.
//
// The renderer hashes a texture it makes from GS memory when its PSM, TW, TH and CLUT key are an entry's, once per new texture key (draw.mm, `replacement_for`), and reads
// the replacement inside the region (kTsrc 5). The files are loaded at start on a thread of their own; a texture seen before its file is ready keeps the original until it is.
namespace ps2::gs::hwreplace {

// XXH3-64 with seed 0 (Yann Collet's XXH3, xxHash 0.8; written here from the algorithm). prep's `manifest::TEST_VECTOR` pins it: 1000 bytes of i % 256 give
// 0xd33dd80b46f60e50.
std::uint64_t xxh3_64(const void *data, std::size_t len);

struct Entry {
    std::uint32_t psm = 0, tw = 0, th = 0;  // TEX0's PSM and size exponents
    std::uint32_t width = 0, rows = 0;      // the region, in texels from (0, 0)
    std::uint64_t region_key = 0, clut_key = 0;
    std::uint32_t scale = 0;                // the file is width * scale x rows * scale
    std::string file;                       // relative to the manifest's folder
};

// The manifest's text as prep's `manifest::parse` reads it: false with the reason in `error` on the first bad line.
bool parse_manifest(const std::string &text, std::vector<Entry> &out, std::string &error);

// Entry `e`'s file decoded for the renderer: RGBA8 texels (r | g << 8 | b << 16 | a << 24), alpha in GS units (255 -> 0x80). False with the reason in `error`.
bool decode_file(const std::string &path, const Entry &e, std::vector<std::uint32_t> &texels, std::string &error);

#ifdef __OBJC__
struct Replacement {
    Entry e;
    id<MTLTexture> tex = nil;           // private RGBA8Uint, width * scale x rows * scale; set before `ready`
    std::atomic<bool> ready{false};
    bool said_match = false, said_miss = false;  // the drawing thread printed its first match, its first CLUT match with another region key
};

// Reads `dir`/manifest.tsv and loads its files on a thread of their own. False (printed) when there is no manifest or it does not parse; nothing is replaced then.
bool start(id<MTLDevice> device, const std::string &dir);
// Whether some entry has this PSM and size: the test before a CLUT key is hashed.
bool sized(std::uint32_t psm, std::uint32_t tw, std::uint32_t th);
// The entries with this PSM, size and CLUT key (usually one); empty when none.
std::span<Replacement *const> candidates(std::uint32_t psm, std::uint32_t tw, std::uint32_t th, std::uint64_t clut_key);
#endif

}  // namespace ps2::gs::hwreplace
