// gs-replay --metal prototype: the schedules a recorded frame is encoded in: `direct` (one render pass per census pass) and
// `reordered` (renaming, dependency order and, for small targets redrawn whole, atlas groups).
// Part of hwproto; what the proto*.mm files share is in proto_state.hpp (#293).

#include "proto_state.hpp"

namespace ps2::gs::hwproto::detail {

// Every pass on its own, in the order the GS drew them.
std::vector<Group> direct(const Frame &f) {
    std::vector<Group> out;
    for (std::size_t i = 0; i < f.p.size(); ++i) {
        const Pass &p = f.p[i];
        Group g;
        g.color = p.color, g.z = p.z, g.r = p.r, g.w = p.w;
        g.x0 = p.x0, g.y0 = p.y0, g.x1 = p.x1, g.y1 = p.y1;
        g.passes.push_back(static_cast<int>(i));
        out.push_back(g);
    }
    return out;
}

// The census model with renaming: a pass joins the latest earlier group of its target when nothing
// between them both depends on that group and is depended on by the pass (read after write, write
// after write; overwriting what was read is fine, the reader keeps its own version). Then groups run
// in an order that keeps every dependency, earliest first.
bool dep(const Pages &w, const Pages &r, const Pages &w2) { return w.meets(r) || w.meets(w2); }

// A pass that redraws the whole of a small target (at most one 64x64 area) with no Z: with frame
// lookahead each version can take a slot of an atlas, so such passes need not follow each other.
bool atlas_pass(const Pass &p) {
    const Target &t = g_targets[static_cast<std::size_t>(p.color)];
    const int cols = static_cast<int>(std::min(t.bw * 64, std::max(64u, (static_cast<std::uint32_t>(t.cols) + 63u) & ~63u)));
    const int rows = static_cast<int>(std::max(32u, (static_cast<std::uint32_t>(t.rows) + 31u) & ~31u));
    return t.kind == kColor32 && p.z < 0 && cols * rows <= 64 * 64 && p.x0 <= 0 && p.y0 <= 0 && p.x1 >= cols - 1 && p.y1 >= rows - 1;
}

std::vector<Group> reordered(const Frame &f, bool &cycle, bool atlas) {
    const std::size_t n = f.p.size();
    std::vector<Group> groups;
    std::vector<int> group_of(n, -1);
    for (std::size_t j = 0; j < n; ++j) {
        const Pass &pj = f.p[j];
        int found = -1;
        for (int g = static_cast<int>(groups.size()) - 1; g >= 0; --g)
            if (groups[g].color == pj.color) {
                found = g;
                break;
            }
        bool merged = false;
        if (found >= 0 && (groups[found].z < 0 || pj.z < 0 || groups[found].z == pj.z)) {
            Group &g = groups[found];
            Pages reach_w, after_r, after_w;
            const int first = g.passes.front();
            for (std::size_t k = static_cast<std::size_t>(first); k < j; ++k) {
                const Pass &pk = f.p[k];
                if (group_of[k] == found) {
                    reach_w |= pk.w;
                    continue;
                }
                if (dep(reach_w, pk.r, pk.w)) {
                    reach_w |= pk.w;
                    after_r |= pk.r;
                    after_w |= pk.w;
                }
            }
            // Joining g moves pj before the events that must follow g: it may not read what they
            // write, nor overwrite what they read (they read g's version, which is pj's texture).
            const bool slots = atlas && atlas_pass(pj) && atlas_pass(f.p[static_cast<std::size_t>(first)]);
            if (!dep(after_w, pj.r, slots ? Pages{} : pj.w) && (slots || !after_r.meets(pj.w)) && !pj.r.meets(g.w)) {
                if (slots) g.atlas = true;
                g.r |= pj.r;
                g.w |= pj.w;
                if (g.z < 0) g.z = pj.z;
                g.x0 = std::min(g.x0, pj.x0), g.y0 = std::min(g.y0, pj.y0), g.x1 = std::max(g.x1, pj.x1), g.y1 = std::max(g.y1, pj.y1);
                g.passes.push_back(static_cast<int>(j));
                group_of[j] = found;
                merged = true;
            }
        }
        if (!merged) {
            Group g;
            g.color = pj.color, g.z = pj.z, g.r = pj.r, g.w = pj.w;
            g.x0 = pj.x0, g.y0 = pj.y0, g.x1 = pj.x1, g.y1 = pj.y1;
            g.passes.push_back(static_cast<int>(j));
            group_of[j] = static_cast<int>(groups.size());
            groups.push_back(g);
        }
    }
    // Order: Kahn's algorithm over the groups, smallest first pass first.
    const std::size_t m = groups.size();
    std::vector<std::vector<int>> next(m);
    std::vector<int> in(m, 0);
    for (std::size_t i = 0; i < n; ++i)
        for (std::size_t j = i + 1; j < n; ++j) {
            const int gi = group_of[i], gj = group_of[j];
            if (gi == gj) continue;
            const Pass &a = f.p[i], &b = f.p[j];
            // Z buffers are not renamed: a pass writing Z keeps its place after earlier readers.
            const bool war_z = a.r.meets(b.wz);
            if (dep(a.w, b.r, b.w) || war_z) {
                next[gi].push_back(gj);
                ++in[gj];
            }
        }
    std::priority_queue<std::pair<int, int>, std::vector<std::pair<int, int>>, std::greater<>> ready;
    for (std::size_t g = 0; g < m; ++g)
        if (!in[g]) ready.push({groups[g].passes.front(), static_cast<int>(g)});
    std::vector<Group> out;
    while (!ready.empty()) {
        const int g = ready.top().second;
        ready.pop();
        out.push_back(groups[g]);
        for (int h : next[g])
            if (--in[h] == 0) ready.push({groups[h].passes.front(), h});
    }
    cycle = out.size() != m;
    if (cycle) {
        out = groups;
        std::sort(out.begin(), out.end(), [](const Group &a, const Group &b) { return a.passes.front() < b.passes.front(); });
    }
    return out;
}

}  // namespace ps2::gs::hwproto::detail
