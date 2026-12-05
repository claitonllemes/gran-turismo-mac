// replace-check (#240): the texture replacement loader's XXH3-64 against values from prep's xxhash-rust (`manifest::TEST_VECTOR` among them), its manifest reader
// against the lines prep's `manifest::parse` takes and refuses, and, given a folder `prep fonts` wrote, every file of its manifests (the Outfit set's too, #262) decoded as the renderer loads it.
//
//   replace-check [folder]
//
// Exit code 0 when everything passes.

#include "../src/gs/hw/replace.hpp"

#include <cstdio>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

using namespace ps2::gs::hwreplace;

namespace {

int failures = 0;

void expect(bool ok, const std::string &what) {
    if (!ok) {
        std::printf("FAIL %s\n", what.c_str());
        ++failures;
    }
}

void hashes() {
    // prep's TEST_VECTOR: bytes 0, 1, ... 255, 0, ... (1000), as xxhsum -H3 0.8.4 gives it.
    std::vector<std::uint8_t> tv(1000);
    for (std::size_t i = 0; i < tv.size(); ++i) tv[i] = static_cast<std::uint8_t>(i);
    expect(xxh3_64(tv.data(), tv.size()) == 0xd33dd80b46f60e50ull, "TEST_VECTOR");
    // Every length class of XXH3-64 (0, 1-3, 4-8, 9-16, 17-128, 129-240, longer, across block edges): bytes i * 7 + 3, values from xxhash-rust 0.8.21's xxh3_64.
    static const struct {
        std::size_t len;
        std::uint64_t key;
    } known[] = {
        {0, 0x2d06800538d394c2ull},     {1, 0x13e608bc156defedull},     {2, 0x1c9074b93943b86cull},     {3, 0xa9088dda485b481cull},     {4, 0x6d9253b16c8b1ed3ull},
        {5, 0x998620e10e3a4b37ull},     {8, 0x60539db630471163ull},     {9, 0xfeff668361d723a8ull},     {15, 0x9ec169f4a98231c1ull},    {16, 0xb8c859b0f030b585ull},
        {17, 0x714a04408e79b80full},    {32, 0x19ff4ee1d6ba1a55ull},    {33, 0x3e44983ad21679c8ull},    {64, 0x287eb1fa9e4be2c1ull},    {65, 0x829218de4d798646ull},
        {96, 0xf084e7cfbc624743ull},    {97, 0x1daa83271a8e7b7cull},    {128, 0x67425a03650261bfull},   {129, 0xc664bf3311c6abc4ull},   {200, 0x746cd0025327bf5bull},
        {240, 0x64556dc6b462a6cfull},   {241, 0x8beadd3a8874fe17ull},   {255, 0xb67b6637a76e6c39ull},   {256, 0x3c38817f6d79c0daull},   {1000, 0x6c4f14bd97bd9e82ull},
        {1024, 0x9b81661c641c72b1ull},  {1025, 0x806c2072ed713576ull},  {4096, 0xd7428746842be37eull},  {65536, 0x5d03b43b14c75500ull}, {100000, 0x0c056f6fcc340974ull},
    };
    for (const auto &k : known) {
        std::vector<std::uint8_t> b(k.len);
        for (std::size_t i = 0; i < b.size(); ++i) b[i] = static_cast<std::uint8_t>(i * 7 + 3);
        const std::uint64_t got = xxh3_64(b.data(), b.size());
        char what[96];
        std::snprintf(what, sizeof what, "xxh3_64 of %zu bytes: %016llx, expected %016llx", k.len, static_cast<unsigned long long>(got), static_cast<unsigned long long>(k.key));
        expect(got == k.key, what);
    }
    // The CLUT key is over u32 little endian (prep's clut_key_is_over_little_endian_words).
    const std::uint32_t clut[2] = {0x80123456u, 0x000000FFu};
    const std::uint8_t bytes[8] = {0x56, 0x34, 0x12, 0x80, 0xFF, 0, 0, 0};
    expect(xxh3_64(clut, sizeof clut) == xxh3_64(bytes, sizeof bytes), "CLUT words little endian");
}

void manifests() {
    const std::string header = "# gt4 replacement manifest 1\n";
    const std::string good = "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4\ta.png";
    std::vector<Entry> out;
    std::string error;
    expect(parse_manifest(header + "# psm\ttw\n" + good + "\n", out, error) && out.size() == 1, "a good line: " + error);
    if (out.size() == 1) {
        const Entry &e = out[0];
        expect(e.psm == 20 && e.tw == 7 && e.th == 10 && e.width == 128 && e.rows == 605 && e.region_key == 0x0123456789abcdefull && e.clut_key == 0xfedcba9876543210ull &&
                   e.scale == 4 && e.file == "a.png",
               "the good line's fields");
    }
    out.clear();
    expect(!parse_manifest("14\t7\n", out, error), "no header");
    for (const char *broken : {
             "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4",
             "20\t7\t10\t129\t605\t0123456789abcdef\tfedcba9876543210\t4\ta.png",
             "20\t7\t10\t128\t1025\t0123456789abcdef\tfedcba9876543210\t4\ta.png",
             "20\t7\t10\t128\t605\t0123\tfedcba9876543210\t4\ta.png",
             "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4\t../a.png",
             "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4\t/a.png",
         }) {
        out.clear();
        expect(!parse_manifest(header + broken + "\n", out, error), std::string("refuses ") + broken);
    }
}

// One manifest of the folder: every file decoded as the renderer loads it.
void manifest(const std::string &dir, const std::string &name) {
    std::ifstream in(dir + "/" + name, std::ios::binary);
    std::stringstream text;
    text << in.rdbuf();
    std::vector<Entry> entries;
    std::string error;
    if (!in || !parse_manifest(text.str(), entries, error)) {
        expect(false, dir + "/" + name + ": " + error);
        return;
    }
    std::size_t bytes = 0;
    for (const Entry &e : entries) {
        std::vector<std::uint32_t> texels;
        if (!decode_file(dir + "/" + e.file, e, texels, error)) {
            expect(false, e.file + ": " + error);
            continue;
        }
        std::uint32_t amax = 0, a_opaque = 0;
        for (const std::uint32_t t : texels) amax = std::max(amax, t >> 24), a_opaque += (t >> 24) == 0x80u;
        expect(amax <= 0x80u, e.file + ": alpha above 0x80");
        bytes += texels.size() * 4;
        std::printf("%-28s %5ux%-5u alpha max %02X, %5.1f%% opaque\n", e.file.c_str(), e.width * e.scale, e.rows * e.scale, amax, 100.0 * a_opaque / texels.size());
    }
    std::printf("%s: %zu files, %.1f MB as the renderer holds them\n", name.c_str(), entries.size(), bytes / 1048576.0);
}

// The fonts' manifest, and the Outfit set's when the folder has it (#262).
void folder(const std::string &dir) {
    manifest(dir, "manifest.tsv");
    if (std::ifstream(dir + "/manifest.outfit.tsv")) manifest(dir, "manifest.outfit.tsv");
}

}  // namespace

int main(int argc, char **argv) {
    hashes();
    manifests();
    if (argc > 1) folder(argv[1]);
    std::printf(failures ? "%d failed\n" : "all passed\n", failures);
    return failures ? 1 : 0;
}
