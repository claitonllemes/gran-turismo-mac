// The bronze badges, one function for each object.
#pragma once
#include "shapes.hpp"

double bean(V p) {
    double d = ell(p, {.60, .82, .46});
    d = smax(d, p.z - .27, .22);
    double c = .13 * sin(p.y * 3.3), w = .115 * sqrt(max(0.05, 1 - p.y * p.y / .72));
    double g = len2((p.x - c) * 1.0, (p.z - .30) * .62) - w;
    return smax(d, -g, .10);
}
Hit coffee(V q) {
    Hit h{9, 0};
    V p = rx(q - V{0, -.20, 0}, -11);
    double r = len2(p.x, p.z), a = atan2(p.z, p.x), R = .74 + .26 * p.y - .10 * p.y * p.y - .10 * exp(-pow((p.y + .66) / .14, 2));
    double wall = max((r - R) * .95, max(p.y - .56, -.70 - p.y)), in = max((r - R + .085) * .95, .30 - p.y);
    add(h, smax(wall, -in, .035), 1);
    // The coffee: dark, with the light on its cream.
    double cream = len2(p.x + .10, p.z - .02) - .46 - .05 * sin(a * 3 + 1);
    bool lit = (cream > -.055 && cream < .02 && p.x < .22) || abs(len2(p.x + .16, (p.z + .12) * 1.1) - .20) < .028 * (1 + p.x);
    add(h, max(r - R + .07, abs(p.y - .37) - .02), lit ? 6 : -1);
    // A run of coffee down the side.
    double da = a - 1.95;
    double run = box2(da * R, p.y - .34, .050 + .018 * sin(p.y * 9), .26, .05);
    add(h, max(run, abs(r - R) - .018), -1);
    double plate = max(abs(p.y + .74 - .13 * pow(max(0.0, r - .55) / .65, 2)) - .035, r - 1.26);
    add(h, plate * .8, 2);
    add(h, bean(ry(rx(rz(p - V{.72, -.52, .66}, 62), -58), 10) * 3.4) / 3.4, 3);
    add(h, bean(rx(rz(p - V{.30, -.55, .92}, -35), -62) * 3.6) / 3.6, 4);
    double y = q.y - .90, t = std::clamp((y + .36) / .82, 0.0, 1.0), cx = .02 + .13 * sin(y * 6.4 + .3) * (.5 + t * .7), w = .095 * sin(M_PI * std::pow(t, .75)) + .004;
    add(h, max(max(abs(q.x - cx) * .7 - w * .7, abs(q.z) - .03), max(-.36 - y, y - .46)), 6);
    return h;
}
Hit tire(V q) {
    Hit h{9, 0};
    V p = ry(q - V{.02, .16, 0}, -38);
    p = rz(p, 7);
    double r = len2(p.x, p.y), a = atan2(p.y, p.x);
    double body = box2(r - .80, p.z, .24, .34, .13);
    body = max(body, -(len2(r - .86, p.z - .345) - .018));
    double lugs = 9;
    const int n = 15;
    for (int row = -1; row <= 1; row++) {
        double st = 2 * M_PI / n, aa = a + (row ? 0 : st / 2) + row * .02;
        aa -= st * round(aa / st);
        double t = aa * r, z = p.z - row * .245, tt = row ? t + .22 * z * row : t + .5 * z;
        lugs = min(lugs, box3({tt, r - 1.05, z}, {row ? .125 : .10, .085, row ? .115 : .10}, .02));
    }
    add(h, min(body, lugs), 1);
    double lip = box2(r - .555, p.z - .24, .035, .07, .02);
    add(h, lip, 2);
    double st = 2 * M_PI / 6, aa = a + .3;
    aa -= st * round(aa / st);
    double sx = r * cos(aa), sy = r * sin(aa), spoke = box3({sx - .33, sy, p.z - .20 + .12 * sx}, {.24, .055 + .05 * (1 - sx), .05}, .02);
    double hub = max(r - .15, abs(p.z - .20) - .06);
    hub = max(hub, -(max(r - .06, .2 - p.z)));
    add(h, smin(spoke, hub, .05), 2);
    add(h, max(r - .56, abs(p.z - .02) - .03), -1);
    // The ground: churned mud, higher where the tire pushes it.
    double n1 = noise(q.x * 5 + 3, q.z * 5 + 9) * .5 + noise(q.x * 13, q.z * 13) * .22, e = q.x * q.x / 1.55 + q.z * q.z / .7;
    double top = -.92 + .20 * exp(-pow((abs(q.x - .05) - .72) / .26, 2)) + .16 * (n1 - .3) - .25 * max(0.0, e - .8);
    add(h, max((q.y - top) * .55, -2.2 - q.y), 3);
    const double s[][4] = {{-1.18, -.42, .1, .085}, {-1.02, -.12, .2, .05}, {-1.27, -.13, 0, .035}, {1.12, -.35, .2, .075},
                           {1.23, -.08, .1, .045},  {1.03, -.02, .3, .03},  {-1.32, -.62, .1, .045}};
    for (auto &c : s) {
        V o = rz(q - V{c[0], c[1], c[2]}, c[0] > 0 ? 35 : -35);
        add(h, ell(o, {c[3], c[3] * 1.5, c[3]}) * .8 + .03 * (noise(q.x * 17, q.y * 17) - .5), 4);
    }
    return h;
}
Hit key(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q - V{.10, .08, 0}, 24), 26), 44);
    // Head up +y, blade down.
    double z = abs(p.z), head = box2(p.x, p.y - .66, .46 + .06 * (p.y - .66), .38, .22), hole = len2(p.x, p.y - .86) - .10;
    double hd = max(smax(head, z - .11, .05), -hole);
    add(h, max(hd, -max(box2(p.x, p.y - .52, .27, .13, .06), .082 - z)), 1);
    add(h, max(box2(p.x, p.y - .19, .29, .09, .03), z - .13), 2);
    const double W = .215, tooth[][3] = {{-.10, .09, .055}, {-.31, .13, .065}, {-.51, .08, .055}, {-.71, .135, .065}};  // y, depth, half width
    double bl = max(max(p.x - W, -p.x - W), max(p.y - .15, -1.04 - p.y));
    bl = max(bl, (-p.y - .98 + abs(p.x + .02) * .8) * .78);
    for (auto &t : tooth) {
        double inx = p.x - (W - t[1]);
        bl = max(bl, min(inx, t[2] + max(0.0, inx) * .55 - abs(p.y - t[0])));
    }
    double b3 = max(max(bl, z - .07), -max(box2(p.x + .085, p.y + .38, .036, .46, .03), .025 - z));
    add(h, b3 * .7, 3);
    V r = ry(p - V{.0, 1.16, 0}, 62);
    add(h, len2(len2(r.x, r.y) - .30, r.z) - .052, 4);
    return h;
}

Hit cone(V q) {
    Hit h{9, 0};
    V p = rx(q - V{0, -.05, 0}, -13);
    V c = ry(p, 34);
    double r = len2(p.x, p.z), R = .115 + .30 * (.98 - p.y);
    double body = max((r - R) * .93, max(p.y - 1.10, -.86 - p.y));
    body = max(body, -max(r - R + .07, .95 - p.y));
    auto near = [&](double y) { return abs(p.y - y) < .022; };
    bool band = near(.32) || near(.62) || near(-.32) || near(.03);
    add(h, smin(body, max((r - .72) * .9, abs(p.y + .82) - .05), .06), band ? -1 : 1);
    add(h, box3(c - V{0, -.95, 0}, {.88, .075, .88}, .05), 2);
    return h;
}
// One flag on its pole: the pole's middle at the origin, the cloth to the right. `id0` keeps two flags apart.
void cloth(Hit &h, V p, int id0, double W, double H, double low, double ph) {
    add(h, max(len2(p.x, p.z) - .050, max(p.y - 1.22, low - p.y)), id0);
    add(h, ell(p - V{0, 1.30, 0}, {.085, .12, .085}), id0);
    add(h, max(len2(p.x, p.z) - .068, abs(p.y - low) - .05), id0);
    double x = p.x - .03, t = std::clamp(x / W, 0.0, 1.0), f = (.05 + .19 * t) * sin(x * 4.3 + .55 * p.y + ph), sag = .085 * sin(x * 4.3 + ph + 1.1) * (.3 + t) - .10 * t,
           y = p.y - (1.12 - H) - sag;
    double edge = W + .025 * sin(p.y * 11) + .02 * sin(p.y * 27 + 1), d = max(abs(p.z - f) - .014, max(max(.02 - x, x - edge), abs(y) - H));
    int i = floor(x / (W / 5)), j = floor((y + H) / (H / 2));
    bool hem = x > edge - .045 || abs(y) > H - .035 || x < .07;
    add(h, d * .5, ((i + j) & 1) && !hem ? -1 : id0 + 1);
}
Hit flag(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q - V{-.86, 0, 0}, -8), 16), 12);
    cloth(h, p, 1, 1.72, .60, -1.32, .4);
    return h;
}
Hit pedals(V q) {
    Hit h{9, 0};
    V b = ry(rx(q, -7), 27);
    const struct {
        double x, y, w, t;
        int cols, rows;
    } P[3] = {{-1.04, -.24, .41, .58, 3, 4}, {-.02, -.24, .41, .58, 3, 4}, {.94, -.36, .31, .94, 2, 6}};
    for (int k = 0; k < 3; k++) {
        auto &d = P[k];
        V p = rx(b - V{d.x, d.y, .1}, -20);
        double sx = .245, sy = .265, hole = 9;
        for (int i = 0; i < d.cols; i++)
            for (int j = 0; j < d.rows; j++) hole = min(hole, len2(p.x - (i - (d.cols - 1) / 2.0) * sx, p.y - (j - (d.rows - 1) / 2.0) * sy) - .076);
        double pad = box3(p, {d.w, d.t, .10}, .09), tray = box3(p - V{0, 0, -.13}, {d.w - .05, d.t - .05, .05}, .04);
        add(h, max(pad, -max(hole, -p.z)), k + 1);
        add(h, tray, 4 + k);
        if (hole < .005 && p.z > -.09 && p.z < .06) h.id = -1;
        V a = b - V{d.x, d.y, 0};
        double top = d.t * .55;  // the arm, from behind the pad up to its pivot above the picture
        add(h, min(cap(a, {0, top - .3, -.26}, {.03, top + .50, -.58}, .105), cap(a, {.03, top + .50, -.58}, {.03, 2.6, -.62}, .115)), 10 + k);
        add(h, box3(rx(a - V{.02, top + .30, -.50}, -20), {.15, .06, .12}, .03), 13 + k);
    }
    return h;
}
Hit arch(V q) {
    Hit h{9, 0};
    V p = ry(rx(q, 5), 31);
    double y = p.y + 1.10, ax = abs(p.x), az = abs(p.z);
    const double W = .98, D = .50;
    auto slab = [&](double lo, double hi, double grow) { return box3(V{p.x, y - (lo + hi) / 2, p.z}, {W + grow, (hi - lo) / 2, D + grow}, .012); };
    // Openings: the great arch through the front, the smaller one through the sides.
    auto vault = [&](double u, double r, double spring) { return y > spring ? len2(u, y - spring) - r : abs(u) - r; };
    double great = vault(p.x, .36, 1.02), side = vault(p.z, .20, .72), body = max(slab(.0, 1.66, 0), -min(great, side));
    // The mouldings around the openings, cut as lines.
    bool line = false;
    if (az > D - .02 && abs(great - .075) < .013 && y > .02) line = true;
    if (ax > W - .02 && abs(side - .055) < .012 && y > .02) line = true;
    if (az > D - .02 && y < 1.02 && y > .96 && great > .0) line = line || abs(y - .985) < .013;
    // Carved panels on the piers: a frame and rough figures.
    double pan = box2(ax - .715, y - .56, .165, .33, .01);
    if (az > D - .02) {
        if (abs(pan) < .012) line = true;
        if (pan < -.03) {
            double n = noise(p.x * 15 + 7, y * 11) + .55 * noise(p.x * 31, y * 25);
            if (n > .86) line = true;
        }
    }
    double pn2 = box2(ax - .715, y - 1.27, .165, .12, .01);
    if (az > D - .02 && abs(pn2) < .012) line = true;
    if (ax > W - .02) {
        double a = box2(az - .345, y - .56, .085, .33, .01);
        if (abs(a) < .012) line = true;
        double c2 = box2(p.z, y - 1.27, .30, .12, .01);
        if (abs(c2) < .012) line = true;
    }
    add(h, body, line ? -1 : 1);
    add(h, slab(1.56, 1.62, .045), 2);
    add(h, slab(1.62, 1.80, .012), std::fmod(abs(p.x + p.z + 9), .085) < .030 && y > 1.65 && y < 1.77 ? -1 : 3);
    add(h, slab(1.80, 1.88, .085), 4);
    {
        double sh = 9;
        const double st = .245;
        double u = az > ax - (W - D) ? p.x : p.z, c0 = u - st * round(u / st);
        sh = len2(c0, y - 2.04) - .062;
        bool ring = abs(sh) < .012;
        add(h, slab(1.88, 2.20, .0), ring ? -1 : 5);
    }
    add(h, slab(2.20, 2.26, .04), 6);
    add(h, slab(-.09, .0, .09), 7);
    return h;
}
Hit oldcar(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{-.06, .02, .25}, -9), 27);
    // Radiator shell and its bars.
    double sh = smax(box2(p.x, p.y - .02, .36 + .04 * p.y, .66, .15), (p.y - .62 + abs(p.x) * .30) * .9, .10), z = p.z - .55;
    add(h, max(max(sh, abs(z) - .09), -max(sh + .085, -z)), 1);
    double bar = std::fmod(abs(p.x + 5), .095) - .047;
    add(h, max(max(sh + .08, abs(z) - .05), abs(bar) - .020), 2);
    add(h, max(sh + .07, abs(z + .05) - .02), -1);
    add(h, len(p - V{0, .76, .55}) - .07, 1);
    double hs = smax(box2(p.x, p.y - .04, .37 + .16 * (.5 - p.z) * .5, .60, .18), (p.y - .60 + abs(p.x) * .30) * .9, .12);
    double lv = std::fmod(abs(p.z + 5), .115) - .057;
    add(h, max(max(hs, abs(p.z + .10) - .60), -max(max(abs(lv) - .020, .30 - abs(p.x)), abs(p.y - .10) - .24)), 3);
    // Cabin and split windscreen.
    V c = p - V{0, .66, -1.05};
    double cab = box3(c, {.60, .46, .42}, .16);
    add(h, cab, 4);
    double win = max(box2(abs(c.x) - .27, c.y - .10, .225, .20, .05), abs(c.z - .42) - .03);
    add(h, win, -1);
    for (int s = -1; s <= 1; s += 2) {
        V l = p - V{s * .66, .17, .62};
        double lr = len2(l.x, l.y);
        add(h, smax(ell(l - V{0, 0, -.06}, {.27, .27, .33}), l.z - .06, .03), 5);
        double lens = max(lr - .205, abs(l.z - .06) - .02), rb = std::fmod(abs(l.x + 5), .085) - .042;
        add(h, lens, abs(rb) < .014 ? -1 : 95);
        add(h, max(abs(lr - .235) - .012, abs(l.z - .06) - .03), -1);
        add(h, cap(p, {s * .36, -.02, .50}, {s * .64, -.05, .56}, .04), 6);
        // Wing over the wheel.
        V w = p - V{s * .93, -.62, .30};
        double wr = len2(w.y, w.z * .92);
        double fen = max(abs(wr - .62) - .035, max(abs(w.x) - .27, -.10 - w.y + .25 * max(0.0, -w.z)));
        add(h, fen * .85, 7);
        add(h, max(max(wr - .60, abs(w.x) - .20), -w.z - .2), -1);
        double ty = box2(wr - .36, w.x, .14, .15, .06);
        double tr = std::fmod(abs(atan2(w.y, w.z) * 9 + 60), 1.0);
        ty = max(ty, -max(abs(tr - .5) * .1 - .012, .47 - wr));
        add(h, ty * .8, 8);
    }
    add(h, box3(p - V{0, -.66, .98}, {1.16, .055, .035}, .03), 9);
    for (int s = -1; s <= 1; s += 2) add(h, box3(p - V{s * .42, -.64, 1.0}, {.045, .16, .05}, .03), 10);
    add(h, max(p.y + 1.10, -1.16 - p.y), 11);
    if (h.id == 11 && (abs(p.x) > 1.55 || p.z > 1.35 || p.z < -.7)) h.d = max(h.d, .05), h.id = -1;
    return h;
}
Hit sheet(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q - V{-.12, .02, 0}, -8), 22), 9);
    add(h, box3(p, {.86, 1.16, .045}, .04), 1);
    V a = p - V{0, -.06, .06};
    double pap = box3(a, {.74, 1.0, .012}, .01);
    int id = 2;
    double row = (a.y - .52) / -.23;
    int k = floor(row + .5);
    double fy = abs(a.y - (.52 - k * .23));
    double end = k == 0 ? .10 : (k % 3 == 0 ? .05 : .42);
    if (k >= 0 && k <= 6 && fy < .036 && a.x > -.34 && a.x < end) id = -1;
    if (k >= 0 && k <= 6 && box2(a.x + .52, a.y - (.52 - k * .23), .065, .065) < 0 && box2(a.x + .52, a.y - (.52 - k * .23), .034, .034) > 0) id = -1;
    add(h, pap, id);
    add(h, box3(p - V{0, .98, .10}, {.40, .11, .07}, .04), 3);
    add(h, box3(p - V{0, 1.14, .08}, {.17, .12, .05}, .05), 3);
    add(h, cyl(p.x, p.y - 1.15, p.z - .13, .05, .02), -1);
    // The stopwatch, in front.
    V s = rz(p - V{.62, -.64, .30}, -20);
    double r = len2(s.x, s.y);
    double cs = cyl(s.x, s.y, s.z, .56, .11, .05);
    add(h, max(cs, -max(r - .46, .05 - s.z)), 4);
    bool ink = false;
    double an = atan2(s.x, s.y), st = M_PI / 6, aa = an - st * round(an / st);
    if (r > .35 && r < .42 && abs(aa * r) < .020) ink = true;
    if (seg(s.x, s.y, 0, 0, .16, .30) < .030 || r < .06 || seg(s.x, s.y, 0, 0, -.05, -.12) < .02) ink = true;
    add(h, max(r - .47, abs(s.z - .05) - .015), ink ? 96 : -1);
    add(h, box3(s - V{0, .62, 0}, {.075, .09, .06}, .02), 5);
    add(h, box3(s - V{0, .74, 0}, {.13, .055, .08}, .02), 6);
    V b = rz(s, 42);
    add(h, box3(b - V{0, .64, 0}, {.06, .07, .05}, .02), 5);
    return h;
}
Hit gauge(V q) {
    Hit h{9, 0};
    V p = q;
    double r = len2(p.x, p.y), z = p.z;  // seen straight on, by the player's choice
    double rim = box2(r - 1.22, z, .12, .20, .07);
    add(h, rim, 1);
    add(h, max(abs(r - 1.09) - .02, abs(z - .06) - .05), -1);
    add(h, cyl(p.x, p.y, z + .28, 1.12, .20, .08), 2);
    double an = atan2(p.x, p.y) * 180 / M_PI;
    bool ink = false;  // 0 up, clockwise
    double st = 22.5, near = round(an / st) * st, off = (an - near) * M_PI / 180 * r;
    bool big = (int(round(an / st)) & 1) == 0;
    if (abs(near) <= 114 && r > (big ? .74 : .84) && r < .99 && abs(off) < (big ? .038 : .020)) ink = true;
    if (an > 79) ink = an > 90 && r > .86 && r < .98 && an < 118;
    const double S = 1.12;
    double y = (p.y + .62) / S, x = p.x / S;
    if (min(dig3(x + .33, y), min(dig0(x, y), dig0(x - .33, y))) * S < .050) ink = true;
    add(h, max(r - 1.09, abs(z + .02) - .03), ink ? 97 : -1);
    double t = 78 * M_PI / 180, nx = p.x * sin(t) + p.y * cos(t), ny = p.x * cos(t) - p.y * sin(t);
    double nd = max(max(abs(ny) - .085 * (1 - (nx + .2) / 1.35), max(nx - .90, -.24 - nx)), abs(z - .13) - .025);
    add(h, nd * .8, 98);
    add(h, cyl(p.x, p.y, z - .15, .145, .06, .03), 3);
    return h;
}
Hit glass(V q) {
    Hit h{9, 0};
    V p = rz(rx(q, -9), -10);
    double r = len2(p.x, p.z), y = p.y, Y = abs(y);
    for (int s = -1; s <= 1; s += 2) {
        add(h, cyl(p.x, p.z, y - s * 1.24, 1.0, .095, .04), 1);
        add(h, cyl(p.x, p.z, y - s * 1.08, .84, .055, .03), 2);
    }
    for (int s = -1; s <= 1; s += 2) {
        double w = .055 + .040 * exp(-pow(y / .09, 2)) + .030 * exp(-pow((Y - .20) / .04, 2)) + .030 * exp(-pow((Y - .80) / .08, 2)) + .02 * exp(-pow((Y - .55) / .20, 2));
        add(h, max(len2(p.x - s * .84, p.z) - w, Y - 1.04) * .9, s > 0 ? 3 : 4);
    }
    double R = .055 + .56 * std::pow(std::clamp(sin(std::clamp(Y / 1.04, 0.0, 1.0) * M_PI * .78), 0.0, 1.0), .85), g = max((r - R) * .55, Y - 1.04), ax = abs(p.x);
    int id = -2;

    if (p.z > 0) {
        bool side = ax > R - .085;  // a gap between the sand and the glass
        if (y > .10 && y < .56 - .16 * exp(-pow(p.x / .16, 2)) + .02 * sin(p.x * 21) && !side) id = 93;
        if (y < 0 && y < -.44 - .75 * ax && !side && y > -.97) id = 93;
        if (y < .12 && y > -.46 && ax < .026) id = 94;
        if (Y > .40 && Y < .86 && y > 0 && y > .62 && p.x < -.24 && p.x > -.33 && !side) id = 94;
        if (y < -.24 && y > -.52 && p.x < -.20 && p.x > -.27 && !side) id = 94;
    }
    add(h, g, id);
    return h;
}
// A front-engined coupe of no maker in particular: wide grille, four round lamps, a blower through the bonnet.
Hit muscle(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{-.05, -.02, -.10}, -9), 24);
    double ax = abs(p.x), front = .62;
    // Body: the wings a little higher than the bonnet.
    double top = .02 + .07 * std::clamp((ax - .72) / .2, 0.0, 1.0) - .05 * std::clamp((p.z - .2) / .45, 0.0, 1.0);
    double body = smax(box3(p - V{0, -.22, -.75}, {1.14, .36, 1.37}, .08), p.y - top, .06);
    double wheel = len2(p.y + .62, p.z + .02);
    body = max(body, -max(wheel - .43, .60 - ax));
    double gr = box2(p.x, p.y + .235, 1.00, .165, .05);
    body = max(body, -max(gr, front - .10 - p.z));
    bool line = abs(ax - .37 - .10 * (front - p.z)) < .014 && p.y > -.06 && p.z < front - .04;
    add(h, body, line ? -1 : 1);
    add(h, max(gr, abs(p.z - front + .11) - .02), -1);
    for (double x : {.82, .53}) {
        double lr = len2(ax - x, p.y + .235);
        add(h, max(lr - .128, abs(p.z - front + .04) - .05), abs(lr - .088) < .013 ? -1 : 95);
    }
    {
        double bar = std::fmod(abs(p.y + 5.235 + .0375), .075) - .0375;
        add(h, max(max(box2(p.x, p.y + .235, .36, .125, .02), abs(p.z - front + .07) - .02), abs(bar) - .017), 96);
    }
    add(h, box3(p - V{0, -.49, front + .03}, {1.17, .062, .07}, .035), 9);
    {
        double low = max(box2(p.x, p.y + .62, .58, .045, .03), abs(p.z - front + .06) - .04);
        add(h, low, 10);
    }
    // Tyres.
    {
        V w{ax - .92, p.y + .66, p.z + .02};
        double wr = len2(w.y, w.z), ty = box2(wr - .27, w.x, .17, .23, .06), an = atan2(w.y, w.z) * 9;
        bool groove = wr > .38 && (abs(abs(w.x) - .085) < .016 || abs(an - round(an)) < .09);
        add(h, ty, groove ? -1 : 90);
        add(h, max(wr - .27, abs(w.x - .20) - .05), abs(wr - .235) < .022 || (wr > .09 && wr < .20 && abs(sin(atan2(w.y, w.z) * 2.5)) < .45) ? -1 : 92);
    }
    // Cabin.
    {
        V c = p - V{0, .30, -1.15};
        double t = std::clamp((c.y + .3) / .6, 0.0, 1.0), hw = .92 - .22 * t;
        double cab = smax(smax(ax - hw, abs(c.y) - .32, .10), max(c.z - .62 + .62 * t, -c.z - .8), .06) * .8;
        add(h, cab, 4);
        double win = max(max(ax - hw + .10, abs(c.y - .03) - .19), abs(c.z - .62 + .62 * t) - .05);
        add(h, win * .8, -1);
        double sd = max(max(abs(ax - hw) - .03, abs(c.y - .03) - .18), max(c.z - .40 + .62 * t, -c.z - .5));
        add(h, sd * .8, -1);
    }
    // Blower and its scoop.
    {
        V b = p - V{0, .16, -.10};
        double rib = std::fmod(abs(b.y + 5.05), .11) - .055;
        add(h, max(box3(b, {.30, .19, .36}, .05), -max(abs(rib) - .017, .27 - abs(b.x))), 12);
        V sc = p - V{0, .53, -.04};
        double m = 9;
        for (int i = -1; i <= 1; i++) m = min(m, len2(sc.x - i * .245, sc.y) - .100);
        double hat = box3(sc, {.42, .19, .40}, .09);
        add(h, max(hat, -max(m, .24 - sc.z)), 13);
        if (m < 0) add(h, max(m, abs(sc.z - .25) - .02), -1);
    }
    return h;
}
Hit turbo(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{.10, -.12, 0}, -8), -26);
    double r = len2(p.x, p.y), a = atan2(p.y, p.x);
    // The snail: a pipe that grows once round and leaves upwards on the right.
    double t = a / (2 * M_PI);
    t -= floor(t);
    t = 1 - t;  // 0 at the outlet, growing clockwise... to 1
    t = 1 - t;
    double R = .80 + .06 * t, w = .15 + .23 * t;
    add(h, (len2(r - R, p.z) - w) * .8, 1);
    {
        V o = p - V{.86, 0, 0};
        double pipe = max(len2(o.x, o.z) - .36, max(-o.y, o.y - .96));
        add(h, pipe, 1);
        double fl = cyl(o.x, o.z, o.y - 1.02, .47, .085, .02);
        add(h, fl, 2);
    }
    add(h, max(r - .74, abs(p.z + .02) - .16), 1);
    // Inlet and its wheel.
    add(h, max(max(r - .57, abs(p.z - .32) - .26), -max(r - .47, .10 - p.z)), 3);
    {
        double st = 2 * M_PI / 9, aa = a + r * 1.5;
        aa -= st * round(aa / st);
        bool blade = abs(aa) * r < .030 + .085 * r && r < .44 && r > .17;
        add(h, max(r - .47, abs(p.z - .30) - .02), blade ? 97 : -1);
        add(h, len(V{p.x, p.y, (p.z - .32) * .8}) - .125, 98);
    }
    // Centre section and the turbine side behind.
    add(h, max(r - .42, abs(p.z + .45) - .30), 5);
    {
        double rr = len2(r - .56, p.z + .92) - .27;
        add(h, rr, 6 + 1);
    }
    for (int i = 0; i < 6; i++) {
        double b = i * M_PI / 3 + .5;
        add(h, max(len2(p.x - .665 * cos(b), p.y - .665 * sin(b)) - .050, abs(p.z - .17) - .05), 8);
    }
    return h;
}
Hit keyring(V q) {  // a ring full of keys, one for each kind of car
    Hit h{9, 0};
    V p = ry(rx(q - V{0, .80, 0}, 4), 8);  // from the middle of the ring
    const double R = .52, turn = 48 * M_PI / 180;  // the ring stands across the keys and goes through their holes
    static const double KEY[][3] = {{36, 34, 1.06}, {12, 12, 1.20}, {-12, -11, 1.14}, {-36, -33, 1.02}};  // place on the ring, lean, length
    for (int i = 0; i < 4; i++) {
        const double a = KEY[i][0] * M_PI / 180;
        const V at{R * sin(a) * cos(turn), -R * cos(a), R * sin(a) * sin(turn)};
        V k = rz(p - at, -KEY[i][1]);  // from the middle of its hole
        const double z = abs(k.z), y = k.y + .15, L = KEY[i][2];
        // Heads of three makes: round, square and six-sided.
        const double six = max(abs(k.x) * .866 + abs(y) * .5, abs(y)) - .335;
        const double head = i % 3 == 0 ? len2(k.x, y) - .355 : i % 3 == 1 ? box2(k.x, y, .325, .325, .11) : six;
        const double hole = len2(k.x, k.y) - .145;
        int id = 20 + 6 * i;
        double d = max(smax(head, z - .075, .04), -hole);
        if (abs(head + .085) < .015 && y < -.02) id = -1;
        // The blade: a groove along it and teeth at one side.
        const double s = -y - .30, w = std::fmod(s * 4.2 + 3 + i * .4, 1.0), tooth = .085 * (abs(w - .5) * 2);
        const double blade = max(max(k.x - .150 + (s > .14 && s < L - .16 ? tooth : 0), -k.x - .150), max(-s - .05, s - L + .35 + .8 * abs(k.x)));
        if (s > .08 && s < L - .50 && abs(k.x + .060) < .020) id = -1;
        d = min(d, max(blade, z - .060) * .6);
        add(h, d * .9, id);
    }
    const V r = ry(p, 48);
    add(h, len2(len2(r.x, r.y) - R, r.z) - .058, 60);
    return h;
}
