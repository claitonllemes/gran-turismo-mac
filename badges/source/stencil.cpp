// stencil <achievement id>: models one object, lights it, cuts the light into a single flat colour and prints it as an SVG path (256 x 256).
// Part ids: over 0 is ink where the light reaches it, 90 to 199 always ink, from 200 on the last two digits count as above (one hundred for each object of a scene), -1 always empty, -2 glass (its edge only).
#include "looks.hpp"
int main(int argc, char **argv) {
    if (argc != 2 || !LOOKS.contains(argv[1])) {
        fprintf(stderr, "stencil <achievement id>\n");
        return 1;
    }
    const Look &L = LOOKS.at(argv[1]);
    const V light = norm(L.key), eye{0, .55, 5.2}, fw = norm(V{0, 0, 0} - eye), rt{1, 0, 0}, up{0, -fw.z, fw.y};
    const int N = 1024;
    std::vector<float> depth(N * N, 1e9f), ink(N * N, 0);
    std::vector<int> id(N * N, 0);
    std::vector<V> nrm(N * N, V{0, 0, 0});
    auto run = [&](auto fn) {
        std::vector<std::thread> t;
        const int k = 8;
        for (int i = 0; i < k; i++)
            t.emplace_back([&, i] {
                for (int y = i; y < N; y += k)
                    for (int x = 0; x < N; x++) fn(x, y);
            });
        for (auto &j : t) j.join();
    };
    run([&](int px, int py) {
        double wob = 2.6, X = px + wob * (noise(px / 46.0, py / 46.0) - .5) * 2 + .5 * (noise(px / 9.0 + 50, py / 9.0) - .5) * 2,
               Y = py + wob * (noise(px / 46.0 + 90, py / 46.0 + 40) - .5) * 2;
        double u = (X / N * 2 - 1) * L.half + L.cx, v = (1 - Y / N * 2) * L.half + L.cy;
        V d = norm(fw * 5.2 + rt * u + up * v);
        double t = 3;
        Hit h{9, 0};
        for (int i = 0; i < 260 && t < 8; i++) {
            h = L.f(eye + d * t);
            if (h.d < .0007) break;
            t += h.d * .72;
        }
        if (h.d > .004 || t >= 8) return;
        V p = eye + d * t;
        const double e = .0015;
        V n = norm(V{L.f(p + V{e, 0, 0}).d - L.f(p - V{e, 0, 0}).d, L.f(p + V{0, e, 0}).d - L.f(p - V{0, e, 0}).d, L.f(p + V{0, 0, e}).d - L.f(p - V{0, 0, e}).d});
        double sh = 1;
        for (double s = .03; s < 2.2;) {
            double q = L.f(p + n * .006 + light * s).d;
            sh = min(sh, 14 * q / s);
            if (sh < 0) {
                sh = 0;
                break;
            }
            s += max(.012, q * .7);
        }
        double ao = 0;
        for (int i = 1; i <= 4; i++) ao += (.05 * i - L.f(p + n * (.05 * i)).d) / (1 << i);
        double lit = max(0.0, dot(n, light)) * (1 - L.shadow + L.shadow * min(1.0, sh)) + .16 * max(0.0, n.z) + .10 - 1.6 * max(0.0, ao);
        depth[py * N + px] = t;
        id[py * N + px] = h.id;
        double edge = 1 + dot(n, d);
        bool rim = L.rim > 0 && edge > 1 - L.rim && dot(n, V{.55, -.6, 0}) > .1;
        nrm[py * N + px] = n;
        ink[py * N + px] = h.id == -2 ? edge > .66 : h.id > 0 && (lit > L.thr || rim || h.id == 6 || (h.id >= 90 && (h.id < 200 || h.id % 100 >= 90))) ? 1 : 0;
    });
    // A gap where one thing passes in front of another: cut from the one behind.
    std::vector<float> cut = ink;
    const int g = 11;
    run([&](int x, int y) {
        if (!id[y * N + x]) return;
        for (int j = -g; j <= g; j += 2)
            for (int i = -g; i <= g; i += 2) {
                int a = x + i, b = y + j;
                if (i * i + j * j > g * g || a < 0 || b < 0 || a >= N || b >= N) continue;
                if (id[b * N + a] > 0 && id[b * N + a] != id[y * N + x] &&
                    !(id[b * N + a] / 2 == 35 && id[y * N + x] / 2 == 35 && depth[y * N + x] - depth[b * N + a] < .11) /* 70 and 71 are one object, which may cross itself */ &&
                    depth[b * N + a] < depth[y * N + x] - .02) {
                    cut[y * N + x] = 0;
                    return;
                }
            }
        if (L.crease > 0) {
            const int c = 3;
            for (int j = -c; j <= c; j += 3)
                for (int i = -c; i <= c; i += 3) {
                    int a = x + i, b = y + j;
                    if (a < 0 || b < 0 || a >= N || b >= N || id[b * N + a] != id[y * N + x]) continue;
                    if (dot(nrm[b * N + a], nrm[y * N + x]) < L.crease) {
                        cut[y * N + x] = 0;
                        return;
                    }
                }
        }
    });
    // Blur, then trace the half level.
    std::vector<float> f = cut, tmp(N * N);
    const int R = 5;
    double k[2 * R + 1], ks = 0;
    for (int i = -R; i <= R; i++) ks += k[i + R] = exp(-i * i / 8.0);
    for (int pass = 0; pass < 2; pass++) {
        run([&](int x, int y) {
            double s = 0;
            for (int i = -R; i <= R; i++) {
                int a = pass ? x : std::clamp(x + i, 0, N - 1), b = pass ? std::clamp(y + i, 0, N - 1) : y;
                s += k[i + R] * f[b * N + a];
            }
            tmp[y * N + x] = s / ks;
        });
        f = tmp;
    }
    for (int i = 0; i < N; i++) f[i] = f[(N - 1) * N + i] = f[i * N] = f[i * N + N - 1] = 0;
    using Pt = std::array<double, 2>;
    std::map<long, std::pair<long, Pt>> next;
    auto F = [&](int x, int y) { return f[y * N + x] - .5; };
    auto edge = [&](int x, int y, int s) -> std::pair<long, Pt> {
        int x0 = x + (s == 1), y0 = y + (s == 2), vert = s & 1;
        double a = F(x0, y0), b = vert ? F(x0, y0 + 1) : F(x0 + 1, y0), t = a / (a - b);
        return {(long(y0) * N + x0) * 2 + vert, {x0 + (vert ? 0 : t), y0 + (vert ? t : 0)}};
    };
    for (int y = 0; y + 1 < N; y++)
        for (int x = 0; x + 1 < N; x++) {
            int c = (F(x, y) > 0) | (F(x + 1, y) > 0) << 1 | (F(x + 1, y + 1) > 0) << 2 | (F(x, y + 1) > 0) << 3;
            static const int T[16][4] = {{-1},       {3, 0, -1}, {0, 1, -1},   {3, 1, -1}, {1, 2, -1}, {3, 0, 1, 2}, {0, 2, -1}, {3, 2, -1},
                                         {2, 3, -1}, {2, 0, -1}, {0, 1, 2, 3}, {2, 1, -1}, {1, 3, -1}, {1, 0, -1},   {0, 3, -1}, {-1}};
            for (int i = 0; i < 4 && T[c][i] >= 0; i += 2) {
                auto a = edge(x, y, T[c][i]), b = edge(x, y, T[c][i + 1]);
                next[a.first] = {b.first, a.second};
            }
        }
    std::string out;
    const double S = 256.0 / N;
    while (!next.empty()) {
        std::vector<Pt> p;
        long s = next.begin()->first;
        for (auto it = next.find(s); it != next.end(); it = next.find(s)) {
            p.push_back(it->second.second);
            s = it->second.first;
            next.erase(it);
        }
        double A = 0;
        for (size_t i = 0; i < p.size(); i++) {
            auto &a = p[i], &b = p[(i + 1) % p.size()];
            A += a[0] * b[1] - a[1] * b[0];
        }
        if (abs(A) / 2 * S * S < 9 || p.size() < 8) continue;  // specks, light or dark
        std::vector<char> keep(p.size(), 0);
        std::vector<std::pair<int, int>> st{{0, int(p.size() / 2)}, {int(p.size() / 2), int(p.size())}};
        keep[0] = keep[p.size() / 2] = 1;
        while (!st.empty()) {
            auto [a, b] = st.back();
            st.pop_back();
            Pt P = p[a], Q = p[b % p.size()];
            double L2 = std::hypot(Q[0] - P[0], Q[1] - P[1]), m = 0;
            int w = -1;
            for (int i = a + 1; i < b; i++) {
                double e = L2 < 1e-9 ? std::hypot(p[i][0] - P[0], p[i][1] - P[1]) : abs((Q[0] - P[0]) * (P[1] - p[i][1]) - (P[0] - p[i][0]) * (Q[1] - P[1])) / L2;
                if (e > m) m = e, w = i;
            }
            if (m > .28) keep[w] = 1, st.push_back({a, w}), st.push_back({w, b});
        }
        bool first = true;
        char buf[48];
        for (size_t i = 0; i < p.size(); i++)
            if (keep[i]) {
                snprintf(buf, sizeof buf, "%c%.1f %.1f", first ? 'M' : 'L', p[i][0] * S, p[i][1] * S);
                out += buf;
                first = false;
            }
        out += 'z';
    }
    puts(out.c_str());
}
