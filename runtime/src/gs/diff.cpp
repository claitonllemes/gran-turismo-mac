// gs-replay diff (#66): finds the step (a primitive, a local copy or a piece of an upload) after
// which two replays of one capture stop having the same GS memory, and reports it.
//
// Each side is a gs-replay process (the same binary with other variables, such as PS2_GS=cpu or
// PS2_GS_SHADER, or another build) that replays up to a step and saves a snapshot. A bisection over
// the steps finds n with the same memory after n - 1 and a different one after n. The search starts
// from the end, so a difference that later drawing covers up can hide an earlier one; running the
// diff again on a capture cut before the step finds those.

#include "record.hpp"

#include "gs.hpp"

#include "ps2/gs_replay.hpp"

#include <fcntl.h>
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

extern char **environ;

namespace ps2 {

namespace {

using gs::record::Snapshot;
using gs::record::Step;

pid_t spawn(const GsDiffSide &side, const std::string &capture, const std::string &snapshot, std::uint64_t stop_after) {
    std::vector<std::string> args = {side.exe, capture, "--snapshot", snapshot};
    if (stop_after) args.insert(args.end(), {"--stop-after", std::to_string(stop_after)});
    std::vector<std::string> env;
    for (char **e = environ; *e; ++e) {
        const std::string var = *e;
        const std::string name = var.substr(0, var.find('='));
        const bool replaced = std::any_of(side.env.begin(), side.env.end(), [&](const std::string &v) { return v.substr(0, v.find('=')) == name; });
        if (!replaced) env.push_back(var);
    }
    env.insert(env.end(), side.env.begin(), side.env.end());
    std::vector<char *> argv, envp;
    for (std::string &a : args) argv.push_back(a.data());
    argv.push_back(nullptr);
    for (std::string &v : env) envp.push_back(v.data());
    envp.push_back(nullptr);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    // The children's own logs (SetGsCrt, GPU adapter) would bury the diff's.
    posix_spawn_file_actions_addopen(&actions, STDERR_FILENO, "/dev/null", O_WRONLY, 0);
    pid_t pid = -1;
    if (posix_spawn(&pid, side.exe.c_str(), &actions, nullptr, argv.data(), envp.data()) != 0) pid = -1;
    posix_spawn_file_actions_destroy(&actions);
    return pid;
}

bool finished(pid_t pid) {
    int status = 0;
    return pid > 0 && waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

struct Pair {
    Snapshot a, b;
};

bool run(const GsDiff &d, std::uint64_t stop_after, Pair &out) {
    const std::string fa = d.work_dir + "/a.snap", fb = d.work_dir + "/b.snap";
    const pid_t pa = spawn(d.a, d.capture, fa, stop_after), pb = spawn(d.b, d.capture, fb, stop_after);
    const bool ok_a = finished(pa), ok_b = finished(pb);
    if (!ok_a || !ok_b) {
        std::fprintf(stderr, "gs-replay diff: side %s failed at step %llu\n", ok_a ? "B" : "A", static_cast<unsigned long long>(stop_after));
        return false;
    }
    if (!gs::record::read_snapshot(fa, out.a) || !gs::record::read_snapshot(fb, out.b)) {
        std::fprintf(stderr, "gs-replay diff: cannot read the snapshots in %s\n", d.work_dir.c_str());
        return false;
    }
    return true;
}

// The scaled copies count only when both sides have one at the same scale (two GPU builds).
bool same(const Pair &p) {
    if (p.a.memory != p.b.memory) return false;
    return p.a.vram.size() != p.b.vram.size() || p.a.scale != p.b.scale || p.a.vram == p.b.vram;
}

const char *kind_name(Step k) {
    switch (k) {
    case Step::primitive: return "primitive";
    case Step::copy: return "local copy";
    case Step::image: return "upload";
    }
    return "?";
}

std::uint32_t bits(std::uint64_t v, int at, int n) { return static_cast<std::uint32_t>((v >> at) & ((1ull << n) - 1)); }

void print_state(const gs::State &s, Step kind) {
    using std::printf;
    const std::uint64_t attr = (s.prmodecont & 1u) ? s.prim : s.prmode;
    const int ctx = static_cast<int>(bits(attr, 9, 1));
    const gs::Context &c = s.ctx[ctx];
    static const char *kPrims[] = {"point", "line", "line strip", "triangle", "triangle strip", "triangle fan", "sprite", "?"};
    printf("  PRIM      %03llX  %s  IIP %u TME %u FGE %u ABE %u AA1 %u FST %u CTXT %u FIX %u\n", static_cast<unsigned long long>(s.prim & 0x7FFu),
           kPrims[s.prim & 7u], bits(attr, 3, 1), bits(attr, 4, 1), bits(attr, 5, 1), bits(attr, 6, 1), bits(attr, 7, 1), bits(attr, 8, 1), ctx, bits(attr, 10, 1));
    printf("  FRAME_%d   %016llX  FBP %03X FBW %u PSM %02X FBMSK %08X\n", ctx + 1, static_cast<unsigned long long>(c.frame), bits(c.frame, 0, 9), bits(c.frame, 16, 6),
           bits(c.frame, 24, 6), bits(c.frame, 32, 32));
    printf("  ZBUF_%d    %016llX  ZBP %03X PSM %02X ZMSK %u\n", ctx + 1, static_cast<unsigned long long>(c.zbuf), bits(c.zbuf, 0, 9), bits(c.zbuf, 24, 4) | 0x30u,
           bits(c.zbuf, 32, 1));
    printf("  TEX0_%d    %016llX  TBP0 %04X TBW %u PSM %02X TW %u TH %u TCC %u TFX %u CBP %04X CPSM %02X CSM %u CSA %u CLD %u\n", ctx + 1,
           static_cast<unsigned long long>(c.tex0), bits(c.tex0, 0, 14), bits(c.tex0, 14, 6), bits(c.tex0, 20, 6), bits(c.tex0, 26, 4), bits(c.tex0, 30, 4),
           bits(c.tex0, 34, 1), bits(c.tex0, 35, 2), bits(c.tex0, 37, 14), bits(c.tex0, 51, 4), bits(c.tex0, 55, 1), bits(c.tex0, 56, 5), bits(c.tex0, 61, 3));
    printf("  TEX1_%d    %016llX  CLAMP_%d %016llX\n", ctx + 1, static_cast<unsigned long long>(c.tex1), ctx + 1, static_cast<unsigned long long>(c.clamp));
    printf("  ALPHA_%d   %016llX  A %u B %u C %u D %u FIX %02X  PABE %u FBA %u\n", ctx + 1, static_cast<unsigned long long>(c.alpha), bits(c.alpha, 0, 2),
           bits(c.alpha, 2, 2), bits(c.alpha, 4, 2), bits(c.alpha, 6, 2), bits(c.alpha, 32, 8), bits(s.pabe, 0, 1), bits(c.fba, 0, 1));
    printf("  TEST_%d    %016llX  ATE %u ATST %u AREF %02X AFAIL %u DATE %u DATM %u ZTE %u ZTST %u\n", ctx + 1, static_cast<unsigned long long>(c.test),
           bits(c.test, 0, 1), bits(c.test, 1, 3), bits(c.test, 4, 8), bits(c.test, 12, 2), bits(c.test, 14, 1), bits(c.test, 15, 1), bits(c.test, 16, 1),
           bits(c.test, 17, 2));
    printf("  SCISSOR_%d %u,%u-%u,%u  XYOFFSET_%d %.4f,%.4f\n", ctx + 1, bits(c.scissor, 0, 11), bits(c.scissor, 32, 11), bits(c.scissor, 16, 11),
           bits(c.scissor, 48, 11), ctx + 1, bits(c.xyoffset, 0, 16) / 16.0, bits(c.xyoffset, 32, 16) / 16.0);
    printf("  TEXA %016llX  TEXCLUT %016llX  FOGCOL %06X  DTHE %u COLCLAMP %u  DIMX %016llX\n", static_cast<unsigned long long>(s.texa),
           static_cast<unsigned long long>(s.texclut), bits(s.fogcol, 0, 24), bits(s.dthe, 0, 1), bits(s.colclamp, 0, 1), static_cast<unsigned long long>(s.dimx));
    if (kind != Step::primitive) {
        printf("  BITBLTBUF %016llX  TRXPOS %016llX  TRXREG %016llX\n", static_cast<unsigned long long>(s.bitbltbuf), static_cast<unsigned long long>(s.trxpos),
               static_cast<unsigned long long>(s.trxreg));
        return;
    }
    const std::uint32_t p = static_cast<std::uint32_t>(s.prim) & 7u;
    const int n = p == 0 ? 1 : (p == 1 || p == 2 || p == 6) ? 2 : p == 7 ? 1 : 3;
    for (int i = 0; i < n; ++i) {
        const gs::Vertex &v = s.queue[i];
        printf("  v%d  x %.4f y %.4f z %08X  rgba %02X%02X%02X%02X  stq %g %g %g  uv %.4f %.4f  fog %02X\n", i, v.x / 16.0, v.y / 16.0, v.z, v.r, v.g, v.b,
               v.a, v.s, v.t, v.q, v.u / 16.0, v.v / 16.0, v.f);
    }
}

// The rectangle and format the step writes to: the draw's target in its scissor, or the transfer's.
struct Target {
    std::uint32_t bp, bw, psm, x0, y0, x1, y1;
    const char *what;
};

std::vector<Target> targets_of(const gs::State &s, Step kind) {
    if (kind != Step::primitive) {
        const std::uint64_t b = s.bitbltbuf, pos = s.trxpos, reg = s.trxreg;
        const std::uint32_t x = bits(pos, 32, 11), y = bits(pos, 48, 11), w = bits(reg, 0, 12), h = bits(reg, 32, 12);
        return {{bits(b, 32, 14), bits(b, 48, 6), bits(b, 56, 6), x, y, x + std::max(w, 1u) - 1, y + std::max(h, 1u) - 1, "transfer destination"}};
    }
    const std::uint64_t attr = (s.prmodecont & 1u) ? s.prim : s.prmode;
    const gs::Context &c = s.ctx[bits(attr, 9, 1)];
    const std::uint32_t x0 = bits(c.scissor, 0, 11), x1 = bits(c.scissor, 16, 11), y0 = bits(c.scissor, 32, 11), y1 = bits(c.scissor, 48, 11);
    std::vector<Target> t = {{bits(c.frame, 0, 9) * 32, bits(c.frame, 16, 6), bits(c.frame, 24, 6), x0, y0, x1, y1, "frame"}};
    if (bits(c.test, 16, 1) && !bits(c.zbuf, 32, 1)) t.push_back({bits(c.zbuf, 0, 9) * 32, bits(c.frame, 16, 6), bits(c.zbuf, 24, 4) | 0x30u, x0, y0, x1, y1, "z buffer"});
    return t;
}

void write_crop(const std::string &path, const std::vector<std::uint32_t> &px, std::uint32_t w, std::uint32_t h) {
    std::FILE *f = std::fopen(path.c_str(), "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%u %u\n255\n", w, h);
    for (std::uint32_t c : px) {
        const std::uint8_t rgb[3] = {static_cast<std::uint8_t>(c), static_cast<std::uint8_t>(c >> 8), static_cast<std::uint8_t>(c >> 16)};
        std::fwrite(rgb, 1, 3, f);
    }
    std::fclose(f);
}

std::vector<std::uint32_t> read_rect(const std::vector<std::uint8_t> &memory, const Target &t) {
    std::memcpy(gs::memory(), memory.data(), gs::kMemorySize);
    std::vector<std::uint32_t> px;
    for (std::uint32_t y = t.y0; y <= t.y1; ++y)
        for (std::uint32_t x = t.x0; x <= t.x1; ++x) px.push_back(gs::read_pixel(t.psm, t.bp, t.bw, x, y));
    return px;
}

void report(const GsDiff &d, const Pair &p, std::uint64_t steps) {
    std::printf("First differing step: %llu of %llu, a %s, frame %llu", static_cast<unsigned long long>(p.a.step), static_cast<unsigned long long>(steps),
                kind_name(p.a.kind), static_cast<unsigned long long>(p.a.frame));
    if (p.a.kind == Step::primitive) std::printf(", primitive %llu (as PS2_CAPTURE numbers them)", static_cast<unsigned long long>(p.a.primitives - 1));
    std::printf("\n");
    std::printf("GS state of that step (side A; B has the same input):\n");
    print_state(p.a.state, p.a.kind);
    std::size_t bytes = 0;
    for (std::size_t i = 0; i < p.a.memory.size(); ++i) bytes += p.a.memory[i] != p.b.memory[i];
    std::printf("Local memory at 1x: %zu bytes differ", bytes);
    if (p.a.vram.size() == p.b.vram.size() && p.a.scale == p.b.scale && !p.a.vram.empty()) {
        std::size_t words = 0;
        for (std::size_t i = 0; i < p.a.vram.size(); ++i) words += p.a.vram[i] != p.b.vram[i];
        std::printf("; scaled GPU copy: %zu words differ", words);
    }
    std::printf("\n");
    int n = 0;
    for (const Target &t : targets_of(p.a.state, p.a.kind)) {
        if (t.x1 < t.x0 || t.y1 < t.y0 || t.x1 - t.x0 >= 2048 || t.y1 - t.y0 >= 2048) continue;
        const std::vector<std::uint32_t> a = read_rect(p.a.memory, t), b = read_rect(p.b.memory, t);
        const std::uint32_t w = t.x1 - t.x0 + 1, h = t.y1 - t.y0 + 1;
        std::vector<std::uint32_t> mask(a.size(), 0);
        std::size_t differ = 0;
        int worst = 0;
        std::uint32_t bx0 = ~0u, by0 = ~0u, bx1 = 0, by1 = 0, first = ~0u;
        for (std::size_t i = 0; i < a.size(); ++i) {
            if (a[i] == b[i]) continue;
            ++differ;
            for (int ch = 0; ch < 32; ch += 8) worst = std::max(worst, std::abs(static_cast<int>((a[i] >> ch) & 0xFFu) - static_cast<int>((b[i] >> ch) & 0xFFu)));
            const std::uint32_t x = t.x0 + static_cast<std::uint32_t>(i % w), y = t.y0 + static_cast<std::uint32_t>(i / w);
            bx0 = std::min(bx0, x), by0 = std::min(by0, y), bx1 = std::max(bx1, x), by1 = std::max(by1, y);
            if (first == ~0u) first = static_cast<std::uint32_t>(i);
            mask[i] = 0xFFFFFFu;
        }
        std::printf("In the %s (BP %04X BW %u PSM %02X, %u,%u-%u,%u): %zu of %zu pixels differ", t.what, t.bp, t.bw, t.psm, t.x0, t.y0, t.x1, t.y1, differ, a.size());
        if (differ) {
            std::printf(", max %d per channel, box %u,%u-%u,%u; first at %u,%u: A %08X B %08X", worst, bx0, by0, bx1, by1, t.x0 + first % w, t.y0 + first / w, a[first],
                        b[first]);
            const std::string base = d.work_dir + "/" + (n ? "z" : "target");
            write_crop(base + "_a.ppm", a, w, h);
            write_crop(base + "_b.ppm", b, w, h);
            write_crop(base + "_diff.ppm", mask, w, h);
        }
        std::printf("\n");
        ++n;
    }
    std::printf("Pictures of the target (A, B, differing pixels in white) and the snapshots are in %s\n", d.work_dir.c_str());
}

}

int diff_gs(const GsDiff &d) {
    // Only read_pixel is needed here, so the GPU stays off in this process; the sides get the
    // variable as it was.
    const char *was = std::getenv("PS2_GS");
    const std::string saved = was ? was : "";
    setenv("PS2_GS", "cpu", 1);
    gs::init();
    if (was) setenv("PS2_GS", saved.c_str(), 1);
    else unsetenv("PS2_GS");
    Pair p;
    if (!run(d, 0, p)) return 1;
    if (p.a.steps != p.b.steps) {
        std::fprintf(stderr, "gs-replay diff: the sides count %llu and %llu steps; they did not replay the same input\n", static_cast<unsigned long long>(p.a.steps),
                     static_cast<unsigned long long>(p.b.steps));
        return 1;
    }
    const std::uint64_t steps = p.a.steps;
    if (same(p)) {
        std::printf("No difference: the same GS memory after all %llu steps\n", static_cast<unsigned long long>(steps));
        return 0;
    }
    std::uint64_t lo = 0, hi = steps, runs = 1;
    while (hi - lo > 1) {
        const std::uint64_t mid = lo + (hi - lo) / 2;
        if (!run(d, mid, p)) return 1;
        ++runs;
        (same(p) ? lo : hi) = mid;
        std::fprintf(stderr, "[diff] steps %llu-%llu\n", static_cast<unsigned long long>(lo), static_cast<unsigned long long>(hi));
    }
    if (!run(d, hi, p)) return 1;
    std::printf("%llu steps, %llu replays per side\n", static_cast<unsigned long long>(steps), static_cast<unsigned long long>(runs + 1));
    report(d, p, steps);
    return 2;
}

}
