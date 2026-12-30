// The Legendary badges, one function for each object.
#pragma once
#include "bronze.hpp"
#include "gold.hpp"
#include "silver.hpp"
Hit trophy(V q) {
    Hit h{9, 0};
    // The laurels: two branches that close a ring around the cup.
    for (int i = 0; i < 10; i++) {
        double t = -1.36 + i * .290, s = 1 - .022 * i, ax = abs(q.x);
        int side = q.x > 0 ? 1 : 0;
        for (int j = -1; j <= 1; j += 2) {
            V l = rz(V{ax, q.y, q.z} - V{(1.19 + j * .085) * cos(t), (1.19 + j * .085) * sin(t) + .03, -.30 + .03 * j}, -(t * 180 / M_PI + 90 - j * 30));
            add(h, max(max(len2(l.x, l.y + .15) - .245 * s, len2(l.x, l.y - .15) - .245 * s), abs(l.z) - .03) * .8, 100 + 4 * i + (j > 0) * 2 + side);
        }
    }
    // The cup: a wide bowl with a lip and a star, two handles, a stem with a knot, a base in two steps.
    V p = rx(q - V{0, -.02, 0}, -9);
    double y = p.y, r = len2(p.x, p.z);
    {
        const double P[][2] = {{-.34, .16}, {-.24, .27}, {-.06, .46}, {.20, .58}, {.48, .62}, {.76, .66}};
        double R = curve(P, y), a = atan2(y - .27, p.x), l = len2(p.x, y - .27), az = atan2(p.x, p.z);
        double st = 2 * M_PI / 5, t = a - M_PI / 2;
        t -= st * round(t / st);
        bool star = l * cos(t) + l * abs(sin(t)) * 2.1 < .300;
        bool shine = abs(az + .86) < .060 && y > -.02 && y < .50;  // the dark reflection down the side
        add(h, max(r - R, max(y - .76, -.31 - y)) * .7, p.z > 0 && (star || shine) ? -1 : 91);
        add(h, max(r - .61, abs(y - .77) - .012), -1);
        add(h, len2(r - .655, y - .76) - .058, 2);
        add(h, ell(p - V{0, -.40, 0}, {.25, .095, .25}), 3);
        const double B[][2] = {{-.80, .42}, {-.70, .27}, {-.58, .175}, {-.46, .16}};
        add(h, max(r - curve(B, y), abs(y + .63) - .17) * .7, 4);
        add(h, cyl(p.x, p.z, y + .86, .50, .070, .02), 5);
        add(h, cyl(p.x, p.z, y + 1.02, .62, .095, .02), 6);
    }
    {
        double u = abs(p.x) - .66, v = y - .38, e = len2(u, v * .92);
        add(h, max(len2(e - .200, p.z) - .058, -u - .10) * .85, 8);
    }
    return h;
}
Hit summit(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{0, -.12, 0}, -10), 18);
    // The mountain: one tall peak and two shoulders, each a rough pyramid; the snow ends in a jagged line.
    {
        const double M[][6] = {{.02, .52, 0, .74, .25, 1}, {-.78, -.10, .30, .62, .25, 2}, {.80, .02, .22, .62, .25, 3}};  // x, top, z, slope, turn, id
        for (auto &m : M) {
            double x = p.x - m[0], z = (p.z - m[2]) * 1.7, a = atan2(x, z) + m[4], rr = len2(x, z), n = 5, st = 2 * M_PI / n;
            double f = a - st * round(a / st), k = round(a / st), down = m[1] - p.y;
            double face = rr * cos(f) - down * m[3] * .80;                                       // the flat faces of the pyramid
            double rough = .030 * sin(p.y * 9 + k * 2) * abs(sin(f * 2.5)) + .06 * (noise(rr * 5 + k * 7, p.y * 6) - .5);
            double d = max(face + rough, -.98 - .07 * abs(fmod(a * 2.3 + 9, 2.0) - 1) - p.y);  // it stands whole, on a broken edge
            bool snow = m[5] < 2 && abs(down - .52 - .13 * abs(fmod(a * 3.1 + 9, 2.0) - 1)) < .020;
            bool crack = down > .75 && abs(f - .20 * sin(p.y * 4 + k)) * rr < .014 * std::clamp((down - .75) * 4, 0.0, 1.0);
            // The shadow side, from the ridge that faces us to a ragged edge.
            double g = (a - st / 2) * rr, zig = abs(fmod(p.y * 2.6 + .5 * sin(p.y * 3 + m[5]) + m[5] * .3 + 9, 1.0) * 2 - 1);
            bool shade = k > 0 && k < 2 && g > 0 && down > .06 && g < min(.50 * down, .06 + .22 * zig + .10 * down) * std::clamp((p.y + 1.22) / .75, 0.0, 1.0);
            add(h, d * .42, snow || crack || shade ? -1 : 90 + int(m[5]));
        }
    }
    // The flag, planted and full of wind: a border, a star, shaded folds, a swallow tail, and the ties that hold it.
    {
        add(h, cap(p, {.02, .38, 0}, {.02, 1.46, 0}, .042), 20);
        add(h, len(p - V{.02, 1.50, 0}) - .072, 94);
        for (double y : {.82, 1.36}) add(h, cyl(p.x - .02, p.z, p.y - y, .066, .032, .01), 96);
        V f = ry(p - V{.09, 1.09, 0}, -18) * (1 / 1.18);
        double wave = .09 * sin(f.x * 6.4) * min(1.0, f.x * 2.5), x = f.x, y = f.y - .070 * sin(f.x * 6.0 + .3) + .03 * f.x;
        double e = max(box2(x - .52, y, .52, .33, .02), (x - .86 - .62 * abs(y)) * .85);
        double u = x - .43, v = y, l = len2(u, v), st = 2 * M_PI / 5, t = atan2(v, u) - M_PI / 2;
        t -= st * round(t / st);
        bool star = l * cos(t) + l * abs(sin(t)) * 2.1 < .205, border = abs(e + .062) < .011;
        auto fold = [&](double x0, double from, double to) {  // a wedge of shade, wide at the edge of the cloth
            double k = (y - from) / (to - from);
            return e < -.080 && k > 0 && k < 1 && abs(x - x0 - .05 * k) < .030 * (1 - k);
        };
        bool shade = fold(.17, .34, -.10) || fold(.68, -.34, .06) || fold(.13, -.34, -.12) || fold(.72, .34, .16);
        add(h, max(e, abs(f.z - wave) - .022) * .62, star || border || shade ? -1 : 98);
    }
    return h;
}
Hit suitcase(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q - V{.0, -.10, 0}, -13), 27), 0);
    const V half{1.08, .74, .34};
    double fz = p.z - half.z;
    // The case, its lid line, the stickers people put on it.
    {
        double d = box3(p, half, .10);
        int id = 1;
        if (abs(p.z - .02) < .014) id = -1;
        if (p.x > half.x - .12 && fz > -.12 && abs(p.x - half.x - fz) < .016) id = -1;  // the edge between the front and the side
        if (fz > -.02) {
            double x = p.x, y = p.y;
            // A globe.
            {
                double u = x + .40, v = y - .20, r = len2(u, v), w = u / sqrt(max(1 - v * v / .0784, .05));
                if (abs(r - .34) < .016) id = -1;
                if (r < .28) id = abs(v) < .014 || abs(abs(v) - .15) < .012 || abs(u) < .012 || abs(abs(w) - .155) < .014 ? 1 : -1;
            }
            // A stamp with mountains and a sun.
            {
                V s = rz({x - .36, y - .24, 0}, -9);
                double e = box2(s.x, s.y, .27, .20, .02);
                if (abs(e - .045) < .014) id = -1;
                if (e < 0) id = len2(s.x + .12, s.y - .08) < .055 || s.y < .10 - 1.1 * abs(s.x - .07) || s.y < -.02 - .9 * abs(s.x + .15) ? 1 : -1;
            }
            // A star in a round label.
            {
                double u = x - .36, v = y + .36, r = len2(u, v), st = 2 * M_PI / 5, t = atan2(v, u) - M_PI / 2 + .2;
                t -= st * round(t / st);
                if (r < .235) id = abs(r - .20) < .012 || r * cos(t) + r * abs(sin(t)) * 2.1 < .15 ? 1 : -1;
            }
            // A pennant.
            {
                V s = rz({x + .42, y + .42, 0}, 10);
                double e = max(abs(s.y) - .15 * (.30 - s.x) / .60, abs(s.x) - .30);
                if (abs(e - .035) < .013) id = -1;
                if (e < 0) id = s.x < -.19 && s.x > -.225 ? 1 : -1;
            }
        }
        add(h, d, id);
    }
    // Metal on the corners, two locks, and the handle.
    for (int s = -1; s <= 1; s += 2)
        for (int t = -1; t <= 1; t += 2) {
            V c = p - V{s * half.x, t * half.y, half.z};
            add(h, max(box3(p, half + V{.025, .025, .025}, .11), len2(c.x, c.y) - .235), 10 + s + 2 * t);
        }
    for (int s = -1; s <= 1; s += 2) {
        add(h, box3(p - V{s * .62, half.y + .01, .04}, {.105, .055, .15}, .02), 20 + s);
        add(h, box3(p - V{s * .27, half.y + .05, .0}, {.065, .075, .085}, .02), 24 + s);
    }
    {
        double u = max(abs(p.x) - .20, 0.0), v = p.y - half.y - .08;
        add(h, max(len2(len2(u, max(v, 0.0)) - .15, p.z) - .055, -v) * .9, 30);
    }
    return h;
}
Hit collection(V q) {  // a collection: the Le Mans car ahead, the 4x4 and the muscle car behind it, each from its own badge
    Hit h{9, 0};
    const double k = .62;
    const V g = rx(q, -14) - V{0, 0, 1.0};
    static const double CARS[][3] = {{0, 0, 0}, {.95, -.80, 2}, {.95, .80, 1}};  // how far behind the first, how far to its side, which car
    for (int i = 0; i < int(std::size(CARS)); i++) {
        const double b = CARS[i][0], s = CARS[i][1];
        const int kind = int(CARS[i][2]);
        const V at{s, 0, -b};
        const V p = ry((g - at) * (1 / k), -10);  // nearly from the front
        const double far = len(p - V{.2, 0, -.5}) - 2.3;  // a ball round the car: no need to look closer from outside it
        if (far > .3) {
            h.d = min(h.d, far * k);
            continue;
        }
        const Hit c = kind == 0 ? prototype(p) : kind == 1 ? muscle(p - V{0, .10, 0}) : offroader(p - V{0, .22, 0});
        // Every car keeps its own part numbers, so that a gap is cut round it.
        add(h, c.d * k * .9, c.id < 0 ? -1 : 100 * (i + 2) + c.id);
    }
    return h;
}
Hit diamond(V q) {  // a cut diamond: a flat table, a crown of sixteen triangles, and eight long faces that meet in the point
    const V p = ry(rx(q, -9), 8);
    static const auto CUT = [] {
        std::vector<std::array<double, 4>> f;  // a face: its normal and how far it is from the centre
        const auto ring = [&](double turn, double r0, double y0, double r1, double y1) {  // eight faces, each through (r0, y0) and (r1, y1), upwards
            const double l = len2(y1 - y0, r0 - r1), out = (y1 - y0) / l, up = (r0 - r1) / l;
            for (int i = 0; i < 8; i++) {
                const double a = (i + turn) * M_PI / 4;
                f.push_back({sin(a) * out, up, cos(a) * out, r0 * out + y0 * up});
            }
        };
        const double wide = 1.14, table = .74, side = cos(M_PI / 8), girdle = .28, top = .74, point = -1.22;  // side: the middle of an octagon's side
        f.push_back({0, 1, 0, top});
        ring(0, wide * side, girdle, table, top);
        ring(.5, wide, girdle, table * side, top);
        ring(0, 0, point, wide * side, girdle);
        return f;
    }();
    double d = -9, line = 9;
    size_t face = 0;
    for (size_t i = 0; i < CUT.size(); i++)
        if (const double e = p.x * CUT[i][0] + p.y * CUT[i][1] + p.z * CUT[i][2] - CUT[i][3]; e > d) d = e, face = i;
    const V n{CUT[face][0], CUT[face][1], CUT[face][2]};
    for (size_t i = 0; i < CUT.size(); i++) {  // how far the nearest edge of this face is
        if (i == face) continue;
        const V m{CUT[i][0], CUT[i][1], CUT[i][2]};
        const double c = dot(n, m), s = sqrt(max(1 - c * c, 1e-6));
        line = min(line, (CUT[i][3] - dot(p, m)) / s);
    }
    bool dark = line < .024;
    if (face >= 17) {  // the light that the stone sends back: a dark sliver down each long face
        const double a = atan2(n.x, n.z), side = p.x * cos(a) - p.z * sin(a), down = (.28 - p.y) / 1.5;
        dark |= side > .05 && side < .05 + .24 * (1 - 1.5 * down) && down > .09;
    }
    return {d, dark ? -1 : 90};
}
