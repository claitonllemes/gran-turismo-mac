// The silver badges, one function for each object.
#pragma once
#include "shapes.hpp"
Hit keyseal(V q) {
    Hit h{9, 0};
    V p = ry(rx(q, -8), 14);
    // The ring both hang from. It goes into the key's hole from behind and comes out in front, on the right.
    {
        V c = p - V{-.06, 1.03, .06};
        double r = len2(c.x, c.y), z = .20 * std::tanh((c.x + .10) / .07);
        add(h, len2(r - .275, c.z - (c.y < 0 ? z : .20 * std::tanh(c.x / .16))) * .5 - .024, 1);
    }
    // A remote key: moulded case with two buttons and a trim line, a steel collar, a blade cut on both sides.
    {
        V k = rz(p - V{-.12, .84, .06}, 27) * (1 / 1.16);
        double y = k.y, x = k.x, z = k.z;
        double w = .245 + .075 * std::clamp((-y - .05) / .45, 0.0, 1.0) - .05 * std::clamp((-y - .62) / .25, 0.0, 1.0);
        double d = smax(smax(abs(x) - w, max(y - .02, -.86 - y), .10), abs(z) - .110, .05);
        d = max(d, .085 - len2(x, y + .125));
        bool ln = false;
        if (z > .02) {
            ln = abs(smax(abs(x) - w, max(y - .02, -.86 - y), .10) + .058) < .011 && y < -.17;
            for (int b = 0; b < 2; b++) {
                double e = box2(x, y + .33 + b * .25, .135, .088, .05);
                if (abs(e) < .013) ln = true;
            }
            double lx = x, ly = y + .33;
            if (box2(lx, ly + .020, .046, .030, .005) < 0 || (abs(len2(lx, ly - .012) - .032) < .011 && ly > .01)) ln = true;
            if (abs(abs(x) - .0) < .055 && abs(y + .58) < .012) ln = true;
        }
        add(h, d * .9, ln ? -1 : 2);
        add(h, box3(k - V{0, -.90, 0}, {.150, .055, .085}, .02), 3);
        double cut = 0;
        {
            double u = (-y - 1.0) / .62;
            if (u > 0 && u < 1) {
                double t = u * 6;
                cut = .040 * (.5 + .5 * cos(floor(t) * 2.4 + 1)) + .012;
            }
        }
        double tip = std::clamp((-y - 1.60) / .16, 0.0, 1.0);
        double bl = max(max(abs(x) - .118 + cut + .10 * tip, abs(z) - .035), max(y + .92, -1.76 - y));
        add(h, bl * .8, abs(x + .0) < .018 && y > -1.56 && z > 0 ? -1 : 4);
    }
    // Two links of chain, one seen flat and one on its edge.
    {
        V c = rz(p - V{.255, .755, .26}, -38);
        add(h, len2(cap({c.x, c.y, 0}, {0, .065, 0}, {0, -.065, 0}, .085), c.z) - .032, 40);
        add(h, cap(c, {0, -.16, .06}, {0, -.30, .06}, .042), 41);
    }
    // The seal: a scalloped rosette with a tick, over two ribbon tails that spread, each with its end cut in a V. It swings the other way from the key.
    {
        V c = rz(p - V{.62, -.12, .20}, -12);
        double r = len2(c.x, c.y), an = atan2(c.x, c.y);
        add(h, len2(len2(c.x, c.y - .51) - .085, c.z) - .034, 43);
        double rim = .435 + .030 * cos(an * 14);
        bool ln = abs(r - .325) < .014;
        if (min(cap({c.x, c.y, 0}, {-.150, .000, 0}, {-.045, -.115, 0}, .040), cap({c.x, c.y, 0}, {-.045, -.115, 0}, {.175, .135, 0}, .040)) < 0) ln = true;
        add(h, max(r - rim, abs(c.z) - .055) * .8, ln ? -1 : 97);
        for (int s = -1; s <= 1; s += 2) {
            V t = rz(c - V{s * .19, -.55, s > 0 ? -.08 : -.16}, s * -17);
            double notch = .13 * (1 - abs(t.x) / .15);
            add(h, max(max(abs(t.x) - .150, abs(t.z) - .02), max(t.y - .30, -.32 + notch - t.y)) * .8, s > 0 ? 95 : 94);
        }
    }
    return h;
}
Hit compass(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q - V{0, -.13, 0}, -14), 18), 0);
    double r = len2(p.x, p.y), z = p.z, a = atan2(p.x, p.y);
    add(h, box2(r - 1.06, z, .115, .19, .06), 1);
    add(h, cyl(p.x, p.y, z + .10, 1.06, .10, .02), 2);
    add(h, max(abs(len2(p.x, p.y - 1.42) - .20) - .055, abs(z) - .055), 3);
    add(h, cyl(p.x, z, p.y - 1.22, .105, .075, .02), 4);
    // The card: marks round the edge and a rose of eight points, half lit.
    bool ink = false;
    double st = M_PI / 18, off = a - st * round(a / st);
    int k = int(round(a / st) + 36) % 36;
    bool big = k % 9 == 0;
    if (r > (big ? .76 : .83) && r < .92 && abs(off) * r < (big ? .040 : .021)) ink = true;
    for (int pass = 0; pass < 2; pass++) {
        double s4 = M_PI / 2, b = a + (pass ? s4 / 2 : 0);
        b -= s4 * round(b / s4);
        double x = r * sin(b), y = r * cos(b), L = pass ? .42 : .66, wd = pass ? .11 : .15, e = y < wd ? wd - abs(wd - y) * 0 : wd * (L - y) / (L - wd);
        if (y > abs(x) * .9 && y < L && abs(x) < e) {
            ink = x < 0 || abs(x) > e - .022;
            if (abs(x) < .010) ink = false;
        }
    }
    add(h, max(r - .95, abs(z - .01) - .02), ink ? 97 : -1);
    // The needle, turned away from north.
    double t = .62, nx = p.x * sin(t) + p.y * cos(t), ny = p.x * cos(t) - p.y * sin(t), nd = max(abs(ny) - .135 * (1 - abs(nx) / .86), abs(z - .12) - .025) * .8;
    add(h, nd, nx > 0 ? 98 : (abs(ny) > .135 * (1 - abs(nx) / .86) - .035 ? 98 : -1));
    add(h, cyl(p.x, p.y, z - .15, .085, .04, .02), 99);
    return h;
}
Hit worldcup(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{0, -.05, 0}, -7), 22);
    double r = len2(p.x, p.z), y = p.y;
    add(h, cyl(p.x, p.z, y + 1.18, .56, .15, .03), 1);
    add(h, box3(ry(p, -22) - V{0, -1.18, .55}, {.24, .075, .03}, .02), -1);
    add(h, cyl(p.x, p.z, y + .985, .46, .045, .02), 2);
    double t = std::clamp((y + .94) / .62, 0.0, 1.0), stem = .10 + .26 * pow(1 - t, 3);
    add(h, max(r - stem, abs(y + .63) - .32) * .8, 3);
    add(h, ell(p - V{0, -.62, 0}, {.17, .075, .17}), 4);
    double b = std::clamp((y + .36) / .62, 0.0, 1.0), R = .16 + .52 * pow(b, .55);
    double bowl = max(max(abs(r - R) - .035, abs(y + .05) - .31), -9.0) * .7;
    add(h, bowl, 5);
    add(h, max(abs(r - .70) - .045, abs(y - .27) - .035), 6);
    for (int s = -1; s <= 1; s += 2) {
        V e = p;
        e.x *= s;
        double d = min(min(cap(e, {.66, .22, 0}, {1.00, .26, 0}, .058), cap(e, {1.00, .26, 0}, {.96, -.06, 0}, .058)), cap(e, {.96, -.06, 0}, {.42, -.28, 0}, .058));
        add(h, d, 7);
    }
    // The globe, resting in the bowl.
    V g = rz(p - V{0, .68, 0}, 18);
    double gr = len(g);
    double la = asin(std::clamp(g.y / max(gr, .01), -1.0, 1.0)), lo = atan2(g.x, g.z);
    double c = max(cos(la), .05), s1 = M_PI / 6, dl = abs(lo - s1 * round(lo / s1)) * c, s2 = M_PI / 6, dp = abs(la - s2 * round(la / s2));
    add(h, gr - .60, min(dl, dp) * .60 < .014 ? -1 : 8);
    return h;
}
Hit signpost(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{0, -.02, 0}, -4), 12);
    double y = p.y;
    double gr = noise(atan2(p.x, p.z) * 5 + 9, y * 1.3);
    add(h, max(len2(p.x, p.z) - .115 - .010 * noise(y * 5, 3), max(y - 1.22, -2.2 - y)) * .8, gr > .73 ? -1 : 1);
    auto board = [&](double cy, double tilt, double turn, int dir, double L, double H, int id) {
        V b = rz(ry(p - V{0, cy, .16}, turn), tilt);
        double x = b.x * dir, tip = L - abs(b.y) * .95;
        double tail = -L * .74 + .05 * noise(b.y * 14, id) + (abs(b.y) < H * .35 ? .035 : 0);
        double d = max(max(abs(b.y) - H + .018 * noise(x * 6, id + 4), abs(b.z) - .045), max(x - tip, tail - x));
        bool ln = false;
        if (b.z > .03) {
            double g = b.y * 13 + .8 * noise(x * 2.2, id * 3), n = noise(x * 2.6 + id * 7, floor(g) * 3.1);
            if (abs(g - round(g)) < .10 && n > .55) ln = true;
            if (len2(x - .06, abs(b.y) - H * .5) < .028) ln = true;
        }
        add(h, d * .8, ln ? -1 : id);
    };
    board(.84, 5, -14, 1, .98, .19, 2);
    board(.33, -6, 12, -1, 1.02, .19, 3);
    board(-.18, 4, -10, 1, .84, .17, 4);
    return h;
}
Hit wheel(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q, -10), 20), 8);
    double x = p.x, y = p.y, ax = abs(x);
    // The rim: flat on top and bottom, open grips on the sides.
    double pr = box2(x, y, 1.12, .84, .52), rim = len2(pr, p.z - .10 * ax) - .145;
    bool seam = abs(y - .30) < .016 || abs(y + .38) < .016;
    add(h, rim * .9, ax > .80 && seam ? -1 : ax > .8 && y < .30 && y > -.38 ? 2 : 1);
    double plate = max(smin(box2(x, y + .02, .56, .44, .14), box2(x, y - .05, 1.02, .15, .05), .12), abs(p.z) - .07);
    bool ln = false;
    double scr = box2(x, y - .20, .27, .125, .03);
    if (p.z > .04) {
        if (scr < 0) ln = !(abs(y - .20 - (x + .05) * 0) < .02 && x > -.19 && x < .10) && !(abs(y - .255) < .013 && x > -.19 && x < .19);
        for (double bx : {.40, .43})
            for (double by : {.20, -.04})
                if (abs(len2(ax - bx, y - by) - .055) < .018) ln = true;
        for (double bx : {.0, .22})
            if (abs(len2(ax - bx, y + .22) - .078) < .020 || (abs(ax - bx) < .012 && y > -.22 && y < -.15)) ln = true;
        for (int i = 0; i < 3; i++)
            if (len2(ax - .72 - i * .085, y - .05) < .026) ln = true;
    }
    add(h, plate, ln ? -1 : 3);
    {
        double lights = 9;
        for (int i = -3; i <= 3; i++) lights = min(lights, len(V{x - i * .115, y - .505, p.z - .04}) - .038);
        add(h, lights, 95);
    }
    for (int s = -1; s <= 1; s += 2) add(h, box3(rz(p - V{s * .74, -.18, -.13}, s * 14), {.13, .20, .02}, .02), 5);
    return h;
}
Hit lucky(V q) {
    Hit h{9, 0};
    V p = ry(rx(q, -6), 14);
    double sx = p.x > 0 ? 1 : -1;
    // A beckoning cat, seated: body, thighs, head with ears, one paw up and folded forward.
    {
        double b = ell(p - V{0, -.52, 0}, {.56, .66, .46});
        b = smin(b, ell(p - V{sx * .40, -.90, .16}, {.30, .27, .36}), .10);
        b = max(b, -1.16 - p.y);
        add(h, b * .8, 1);
    }
    for (int s = -1; s <= 1; s += 2) {
        V f = p - V{s * .27, -1.06, .50};
        bool toe = f.z > .05 && abs(abs(f.x) - .055) < .012 && f.y > -.04;
        add(h, max(ell(f, {.175, .125, .20}), -1.16 - p.y) * .8, toe ? -1 : 2 + (s > 0));
    }
    {
        V c = p - V{0, .36, .06};
        double d = ell(c, {.60, .475, .46});
        V e = rz(V{abs(c.x), c.y, c.z} - V{.385, .44, -.02}, 24);
        double ear = smax(max(abs(e.x) * .88 + e.y * .46 - .165, -.26 - e.y), abs(e.z) - .075, .05);
        bool in = e.z > .02 && abs(e.x) * .88 + e.y * .46 < .085 && e.y > -.10 && e.y < .16;
        d = smin(d, ear, .05);
        int id = in ? -1 : 10;
        if (c.z > 0) {
            double x = abs(c.x), y = c.y;
            auto arc = [](double u, double v, double r, double w, double t) { return abs(len2(u, v) - r) < t && v > w; };
            if (arc(x - .235, y - .005, .105, .02, .020)) id = -1;                                                                     // eyes, closed and smiling
            if (max(abs(c.x) * .8 + (-.115 - y) * -.0 - .042 - (y + .115) * .6, max(y + .085, -.140 - y)) < 0) id = -1;                 // nose
            if (abs(len2(x - .070, y + .165) - .070) < .014 && y < -.170) id = -1;
            if (x < .011 && y < -.135 && y > -.175) id = -1;      // mouth
            for (int i = 0; i < 3; i++) {
                double u = x - .33, v = y + .09 + i * .070 - (x - .33) * (.22 - i * .20);
                if (u > 0 && u < .19 && abs(v) < .0125) id = -1;
            }  // whiskers
            for (int i = -1; i <= 1; i++)
                if (abs(c.x - i * .075) < .013 && y > .27 + abs(i) * .02 && y < .39 - abs(i) * .02) id = -1;    // marks on the brow
        }
        add(h, d * .75, id);
    }
    // The raised arm on the right, the paw bent over; the other arm holds a coin.
    {
        double a = smin(cap(p, {.44, -.42, .12}, {.74, .04, .14}, .165), cap(p, {.74, .04, .14}, {.80, .52, .12}, .150), .08);
        a = smin(a, ell(p - V{.79, .64, .20}, {.195, .185, .235}), .08);
        V f = p - V{.79, .60, .40};
        bool toe = f.z > -.10 && abs(abs(f.x) - .058) < .013 && f.y < -.01 && f.y > -.12;
        add(h, a * .8, toe ? -1 : 20);
    }
    {
        double d = smin(cap(p, {-.46, -.36, .16}, {-.42, -.62, .42}, .145), ell(p - V{-.33, -.66, .52}, {.17, .135, .14}), .06);
        add(h, d * .8, 21);
    }
    {
        V c = rz(p - V{.05, -.70, .56}, -12);
        double r = len({c.x / .27, c.y / .38, 0}), e = (r - 1) * .27;
        bool ln = abs(r - .80) < .045;
        for (int i = -1; i <= 1; i++)
            if (abs(c.y - i * .115) < .016 && abs(c.x) < .115) ln = true;
        if (abs(c.x) < .015 && abs(c.y) < .19) ln = true;
        add(h, max(e, abs(c.z) - .04) * .7, ln ? -1 : 97);
    }
    // Collar and bell.
    {
        V c = p - V{0, -.10, .06};
        double r = len({c.x / .48, 0, c.z / .42});
        add(h, len2((r - 1) * .42, c.y + .0) - .050, 30);
        V b = p - V{.0, -.20, .54};
        double d = len(b) - .115;
        add(h, d, abs(b.y) < .013 || (len2(b.x, b.y + .045) < .024) || (abs(b.x) < .011 && b.y < -.045) ? -1 : 98);
    }
    return h;
}
Hit shield(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q, -5), 20), 4);
    double y = p.y, ax = abs(p.x);
    // An old steel road shield, bent and shot at.
    static const double W[9][2] = {{-.98, .0}, {-.90, .20}, {-.68, .52}, {-.36, .75}, {.0, .84}, {.30, .81}, {.52, .745}, {.66, .77}, {.78, .82}},
                        T[5][2] = {{.0, .80}, {.26, .70}, {.48, .675}, {.66, .715}, {.80, .79}};
    double bend = .07 * p.x * p.x + .09 * std::clamp((p.x + p.y - .95) / .5, 0.0, 1.0), z = p.z + bend, d = max(ax - curve(W, y), y - curve(T, ax));
    if (y < -.98) d = max(d, -.98 - y);
    bool ln = abs(d + .070) < .013;
    const double S = 1.75;
    double u = p.x, v = y + .16, six = min(dig9(-(u + .30) / S, -v / S), dig9(-(u - .30) / S, -v / S)) * S;
    if (six < .068) ln = true;
    if (y < .60 && abs(y - .37) < .013 && d < -.070) ln = true;
    for (int i = 0; i < 5; i++)
        if (box2(u + .40 - i * .20, y - .485, .058, .045, .01) < 0) ln = true;                       // the band and its worn lettering
    for (auto &b : {V{.56, .12, .040}, V{-.62, .20, .034}, V{.10, -.72, .036}}) {
        double r = len2(p.x - b.x, y - b.y);
        if (r < b.z) ln = true;
    }
    add(h, max(d * .6, abs(z) - .030) * .8, ln ? -1 : 1);
    return h;
}
Hit colosseum(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{0, .02, -.35}, -17), 18);
    double ex = p.x, ez = p.z * 1.22, r = len2(ex, ez), a = atan2(ex, ez), y = p.y + .74;
    // The outer wall stands on one side and has come down on the other.
    double fall = std::clamp((a - .50) / .22, 0.0, 1.0), step = floor(fall * 3.99) / 3, H = 1.46 - .56 * step + (step > 0 && step < 1 ? .05 * noise(a * 30, 1) : 0);
    if (a < -1.9 || a > 2.2) H = 1.05;
    const int n = 26;
    double st = 2 * M_PI / n, o = (a - st * round(a / st)) * 1.35;
    bool ink = true, front = r > 1.33;
    if (front) {
        for (int f = 0; f < 3; f++) {
            double b = .06 + f * .37, u = abs(o), v = y - b;
            double ar = v > .19 ? len2(u, v - .19) - .085 : max(u - .085, -v);
            if (ar < 0) ink = false;
            if (abs(y - (f + 1) * .37 - .00) < .014) ink = false;
        }
        if (y > 1.13 && max(abs(o) - .040, abs(y - 1.27) - .045) < 0) ink = false;
        if (abs(y - 1.40) < .011) ink = false;
    }
    add(h, max(max(abs(r - 1.24) - .12, y - H), -y) * .62, ink ? 1 : -1);
    {
        double i2 = std::fmod(abs(y + 5), .13) < .035;
        add(h, max(max(abs(r - .92) - .10, y - .82 - .10 * noise(a * 9, 4)), -y) * .62, i2 ? -1 : 2);
    }
    add(h, max(r - 1.62, abs(y + .05) - .045) * .62, 3);
    return h;
}
Hit offroader(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{.06, .10, -.2}, -10), 32);
    double ax = abs(p.x), y = p.y, F = .72;
    // A plain box of a 4x4 standing whole on its tyres: body, flat wings, cabin.
    double body = box3(p - V{0, -.08, -.62}, {.70, .29, 1.34}, .07);
    double arch = min(len2(y + .50, p.z - .22), len2(y + .50, p.z + 1.36)) - .50;
    body = max(body, -max(arch, .50 - ax));
    add(h, body, ax > .68 && abs(p.z + .42) < .012 && y > -.30 ? -1 : 1);
    for (double wz : {.22, -1.36}) {
        double r = len2(y + .50, p.z - wz);
        add(h, max(max(abs(r - .56) - .045, abs(ax - .76) - .16), -.42 - y), 8);
    }
    {
        double d = box2(p.x, y + .06, .34, .165, .05);
        bool slot = abs(std::fmod(abs(y + .06 + 1.0), .10) - .05) < .024 && box2(p.x, y + .06, .29, .125, .0) < 0;
        add(h, max(d, abs(p.z - F) - .03), slot ? -1 : 96);
    }
    {
        double lr = len2(ax - .53, y + .06);
        add(h, max(lr - .150, abs(p.z - F) - .06), abs(lr - .105) < .014 ? -1 : 95);
    }
    add(h, box3(p - V{0, -.39, F + .08}, {.84, .095, .12}, .04), 9);
    for (int s = -1; s <= 1; s += 2) add(h, box3(p - V{s * .30, -.39, F + .20}, {.050, .075, .06}, .02), 12);
    for (double wz : {.22, -1.36}) {  // big tyres, blocks round the edge, a steel wheel with round holes
        V w{ax - .80, y + .55, p.z - wz};
        double wr = len2(w.y, w.z), st = 2 * M_PI / 14, a = atan2(w.y, w.z);
        a -= st * round(a / st);
        double tyre = box2(wr - .30, w.x, .17, .18, .06);
        tyre = max(tyre, -max(.415 - wr, .030 - abs(a) * wr));
        double b = atan2(w.y, w.z), s5 = 2 * M_PI / 6;
        b -= s5 * round(b / s5);
        add(h, tyre * .8, 90);
        add(h, max(wr - .265, abs(w.x - .16) - .05), abs(wr - .245) < .018 || len2(wr - .155, b * wr) < .038 ? -1 : 92);
        add(h, max(wr - .075, abs(w.x - .20) - .05), 93);
    }
    {
        V c = p - V{0, .46, -1.00};
        double t = std::clamp((c.y + .27) / .54, 0.0, 1.0), hw = .66 - .05 * t, fr = c.z - .56 + .14 * t;
        double cab = max(max(ax - hw, abs(c.y) - .30), max(fr, -c.z - .84)) * .9;
        bool g = box2(p.x, c.y + .01, hw - .085, .195, .03) < 0 && abs(fr) < .05;
        bool sg = (ax > hw - .06) && (box2(c.z - .16, c.y + .01, .25, .185, .03) < 0 || box2(c.z + .46, c.y + .01, .27, .185, .03) < 0);
        add(h, cab, g || sg ? -1 : 4);
    }
    add(h, box3(p - V{0, .775, -1.06}, {.66, .040, .62}, .03), 5);
    return h;
}
Hit teacup(V q) {
    Hit h{9, 0};
    V p = rx(q - V{.06, -.20, 0}, -13);
    double r = len2(p.x, p.z), y = p.y;
    // Wide and low on a foot, with the handle and the tag of the bag: nothing like the coffee's straight cup.
    double t = std::clamp((y + .62) / 1.02, 0.0, 1.0), R = .26 + .66 * pow(t, .50) + .05 * pow(t, 8);
    double wall = max(r - R, max(y - .40, -.62 - y)), in = max(r - R + .06, .22 - y);
    bool ln = abs(y - .28) < .012 && r > R - .03;
    add(h, smax(wall * .75, -in * .75, .02), ln ? -1 : 1);
    double tea = len2(p.x + .16, p.z + .04) - .42;
    add(h, max(r - R + .05, abs(y - .27) - .02), abs(tea) < .022 && p.x < .10 ? 6 : -1);
    add(h, cyl(p.x, p.z, y + .66, .30, .06, .03), 2);
    {
        double pl = max(abs(y + .74 - .16 * pow(max(0.0, r - .55) / .70, 2)) - .032, r - 1.24);
        add(h, pl * .8, abs(r - 1.08) < .014 && y > -.72 ? -1 : 3);
    }
    {
        V e = p - V{.98, .02, 0};
        double d = len2(len2(e.x * .95, e.y * .82) - .23, e.z) - .056;
        add(h, max(d, -(e.x + .12)), 4);
    }
    // The string over the rim and its tag.
    {
        add(h, min(cap(p, {-.36, .42, .80}, {-.40, -.02, .86}, .016), cap(p, {-.30, .30, .55}, {-.36, .42, .80}, .016)), -1);
        V g = rz(p - V{-.41, -.17, .86}, 6);
        double tg = max(max(abs(g.x) - .125, abs(g.y) - .155), max((abs(g.x) + g.y) * .7071 - .155, abs(g.z) - .03));
        add(h, tg, len2(g.x, g.y - .095) < .024 || (abs(g.y + .02) < .012 && abs(g.x) < .07) || (abs(g.y + .075) < .012 && abs(g.x) < .07) ? -1 : 95);
    }
    // Two threads of steam.
    for (int s = 0; s < 2; s++) {
        double yy = q.y - (s ? .80 : .86), T = std::clamp((yy + .36) / .82, 0.0, 1.0), cx = (s ? .30 : -.06) + .10 * sin(yy * 6.8 + s * .5),
               w = (s ? .055 : .070) * sin(M_PI * pow(T, .75)) + .004;
        add(h, max(max(abs(q.x - cx) * .7 - w * .7, abs(q.z) - .03), max(-.36 - yy, yy - (s ? .34 : .46))), 6);
    }
    return h;
}
Hit pretzel(V q) {
    Hit h{9, 0};
    V p = rz(rx(q - V{0, -.02, 0}, -24), 7);
    // One rope of dough: from an end, round the twist, a loop, the thick belly, and back the same way.
    static const double P[17][4] = {{-.60, -.60, .30, .085}, {-.36, -.38, .24, .115}, {.0, -.13, .17, .125},  {.13, .06, .0, .125},    {.0, .25, -.13, .130},
                                    {-.34, .56, -.04, .140}, {-.74, .74, .0, .150},   {-1.10, .46, .0, .165}, {-1.10, -.06, .0, .190}, {-.78, -.52, .0, .225},
                                    {-.40, -.74, .0, .255},  {.0, -.81, .0, .265},    {.40, -.74, .0, .255},  {.78, -.52, .0, .225},   {1.10, -.06, .0, .190},
                                    {1.10, .46, .0, .165},   {.74, .74, .0, .150}};
    static const double Q[5][4] = {{.34, .56, -.04, .140}, {.0, .25, .13, .130}, {-.13, .06, .0, .125}, {.0, -.13, -.13, .125}, {.36, -.38, .24, .115}};
    static const double E[4] = {.60, -.60, .30, .085};
    auto pt = [&](int i) -> const double * { return i < 17 ? P[i] : i < 22 ? Q[i - 17] : E; };
    const int n = 23, M = 5;
    double best = 9;
    int bi = 0;
    double bt = 0;
    V bo{0, 0, 0};
    V a{pt(0)[0], pt(0)[1], pt(0)[2]};
    double wa = pt(0)[3];
    for (int i = 0; i + 1 < n; i++)
        for (int k = 1; k <= M; k++) {
            double t = double(k) / M, c[4];
            const double *A = pt(max(i - 1, 0)), *B = pt(i), *C = pt(i + 1), *D = pt(min(i + 2, n - 1));
            for (int j = 0; j < 4; j++)
                c[j] = .5 * (2 * B[j] + (C[j] - A[j]) * t + (2 * A[j] - 5 * B[j] + 4 * C[j] - D[j]) * t * t + (3 * B[j] - A[j] - 3 * C[j] + D[j]) * t * t * t);
            V b{c[0], c[1], c[2]}, pa = p - a, ba = b - a;
            double u = std::clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
            V of = pa - ba * u;
            double d = len(of) - (wa + (c[3] - wa) * u);
            int part = i < 4 ? 1 : i < 11 ? 70 : i < 20 ? 71 : 4;  // the seams fall where the rope is hidden, and on the flat of the belly
            if (d < best) best = d, bi = part, bt = i + (k - 1 + u) / M, bo = of;
            a = b;
            wa = c[3];
        }
    // The baker's cut along the belly, and coarse salt sitting on the crust.
    bool ln = false;
    if (bt > 9.2 && bt < 12.8 && bo.z > 0) {
        double m = 1 - pow((bt - 11) / 1.75, 2), e = bo.y - .03, w = .085 * m;
        if (abs(abs(e) - w) < .014 && m > 0) ln = true;
    }
    add(h, best * .85, ln ? -1 : bi);
    static const double S[10][2] = {{6.55, .02}, {7.05, -.03}, {7.60, .03}, {8.15, -.03}, {8.65, .03}, {13.35, .03}, {13.85, -.03}, {14.40, .03}, {14.95, -.03}, {15.45, .02}};
    for (int i = 0; i < 10; i++) {
        int k = int(S[i][0]);
        double t = S[i][0] - k, c[4];
        const double *A = pt(k - 1), *B = pt(k), *C = pt(k + 1), *D = pt(k + 2);
        for (int j = 0; j < 4; j++) c[j] = .5 * (2 * B[j] + (C[j] - A[j]) * t + (2 * A[j] - 5 * B[j] + 4 * C[j] - D[j]) * t * t + (3 * B[j] - A[j] - 3 * C[j] + D[j]) * t * t * t);
        V g = p - V{c[0] + S[i][1], c[1] + S[i][1], c[2] + c[3]};
        if (len(g) > .2) continue;
        g = rz(g, i * 41);
        add(h, box3(g, {.042, .030, .03}, .008), -1);
    }
    return h;
}
Hit robot(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{.30, 0, 0}, -8), 14);
    add(h, cyl(p.x, p.z, p.y + 1.26, .56, .09, .03), 1);
    add(h, cyl(p.x, p.z, p.y + 1.04, .40, .14, .04), 2);
    const V A{.0, -.72, 0}, B{.38, .34, 0}, C{-.62, .82, 0}, D{-1.02, .30, 0};
    add(h, box3(p - V{0, -.80, 0}, {.27, .20, .20}, .05), 3);
    auto joint = [&](V c, double R, double hz, int id) {
        V e = p - c;
        double d = cyl(e.x, e.y, e.z, R, hz, .03);
        bool ring = e.z > 0 && (abs(len2(e.x, e.y) - R * .62) < .016 || len2(e.x, e.y) < R * .20);
        add(h, d, ring ? -1 : id);
    };
    auto arm = [&](V a, V b, double w0, double w1, double hz, int id) {
        V ba = b - a, pa = p - a;
        double L = len(ba), t = (pa.x * ba.x + pa.y * ba.y) / L, u = (pa.x * ba.y - pa.y * ba.x) / L, k = std::clamp(t / L, 0.0, 1.0), w = w0 + (w1 - w0) * k;
        double d = max(max(abs(u) - w, abs(p.z) - hz), max(-t, t - L));
        bool slot = p.z > hz - .03 && box2(t - L * .5, u, L * .24, w * .34, .03) < 0;
        add(h, d * .85, slot ? -1 : id);
    };
    arm(A, B, .25, .17, .13, 4);
    arm(B, C, .19, .12, .15, 5);
    arm(C, D, .115, .10, .11, 6 + 1);
    joint(A, .32, .24, 8);
    joint(B, .27, .23, 9);
    joint(C, .19, .19, 10);
    // The hand holds a gear.
    {
        V e = p - V{-1.10, .185, 0};
        add(h, box3(rz(e, -38), {.22, .055, .15}, .02), 11);
    }
    {
        V e = p - V{-1.17, -.30, 0};
        double gr = len2(e.x, e.y), ga = atan2(e.y, e.x), st = 2 * M_PI / 10, o = (ga - st * round(ga / st)) * gr;
        double g = min(gr - .30, max(abs(o) - .055, gr - .385));
        g = max(max(g, abs(e.z) - .09), .125 - gr);
        add(h, g, 12);
        for (int s = -1; s <= 1; s += 2) add(h, min(cap(e, {s * .20, .46, 0}, {s * .44, .22, 0}, .055), cap(e, {s * .44, .22, 0}, {s * .40, .02, 0}, .055)), 13);
    }
    add(h, min(cap(p, {.24, -.66, -.20}, {.62, -.05, -.24}, .045), cap(p, {.62, -.05, -.24}, {.50, .44, -.20}, .045)), 14);
    return h;
}
Hit feather(V q) {
    Hit h{9, 0};
    V p = rz(q, -38);
    double y = p.y, bend = .16 * (y * y - .5), x = p.x + bend, t = (y + .78) / 1.98;
    int id = -1;  // t: 0 at the lowest barb, 1 at the tip
    double shaft = .040 * (1 - .75 * std::clamp(t, 0.0, 1.0));
    if (y > -1.42 && t < .97 && abs(x) < shaft) id = 98;
    if (t > 0 && t < 1) {
        double w = (x < 0 ? .40 : .30) * pow(sin(M_PI * pow(t, .62)), .62) * (1 + .05 * noise(t * 26, x < 0 ? 2 : 8));
        double ax = abs(x), rise = y - ax * 1.25; // barbs sweep up from the shaft
        if (ax > shaft + .018 && ax < w) {
            id = 98;
            double b = rise * 13;
            if (abs(b - round(b)) < .055 && ax > w * .30) id = -1;
            const double cutL[4] = {-.56, -.05, .42, -9}, cutR[4] = {-.34, .22, .60, -9};
            const double *c = x < 0 ? cutL : cutR;
            for (int i = 0; i < 3; i++) {
                double dd = rise - c[i] + .02 * sin(ax * 30);
                if (dd > 0 && dd < (ax - w * .22) * .34) id = -1;
            }
        }
    }
    if (y < -.70 && y > -1.02) {
        double k = (y + 1.02) / .32;
        double n = noise(x * 16 + 3, y * 9 + abs(x) * 9);
        if (abs(x) > .05 && abs(x) < .26 * k + .03 && n > .50) id = 98;
    }
    add(h, abs(p.z) - .02, id);
    return h;
}
Hit mirror(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q - V{0, .52, 0}, -6), -20), -5);
    double f = box2(p.x, p.y - .06 * (1 - p.x * p.x), 1.16, .36, .24);
    add(h, max(f, abs(p.z) - .10) * .9, 1);
    bool ink = false;
    double in = f + .10;
    if (in < -.03) {
        double s = p.x + p.y * .7;
        if ((s > -.62 && s < -.38) || (s > -.28 && s < -.20)) ink = true;  // the glass shows the road behind
        double t = (.02 - p.y) / .30, c = .42;
        if (t > 0 && abs(p.x - c - .10 * t) < .03 + .20 * t && !(abs(p.x - c - .10 * t) < .022 * (1 + t) && std::fmod(t * 3.2, 1.0) < .55)) ink = true;
        if (abs(p.y - .035) < .011 && p.x > .06) ink = true;
    }
    add(h, max(in, abs(p.z - .10) - .02), ink ? 97 : -1);
    add(h, cap(p, {.0, .30, -.12}, {.0, .95, -.35}, .085), 2);
    add(h, box3(p - V{0, .97, -.35}, {.26, .07, .12}, .04), 3);
    // Two cords and the heart.
    V e = q - V{-.02, -.70, .16};
    add(h, min(cap(q, {-.16, .78, .16}, {-.02, -.26, .16}, .022), cap(q, {.12, .80, .16}, {-.02, -.26, .16}, .022)), 95);
    add(h, max(abs(len2(e.x, e.y - .43) - .062) - .022, abs(e.z) - .03), 96);
    V k = ry(rz(e, 9), 16);
    double hx = abs(k.x), hy = k.y;
    double hd = min(len2(hx - .215, hy - .135) - .255, 9.0);
    {
        double wd = .46 * std::clamp((hy + .47) / .56, 0.0, 1.0);
        hd = min(hd, max((hx - wd) * .75, max(hy - .10, -.47 - hy)));
    }
    double dep = max(hd, abs(k.z) - .10);
    dep = smax(hd, abs(k.z) - .13, .13);
    add(h, dep * .8, 9);
    return h;
}
Hit odometer(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q, -13), 22), 3);
    double x = p.x, y = p.y, z = p.z;
    // The odometer taken out of the dashboard: five number drums on one shaft, held by a metal frame.
    const double R = .74, W = .40;
    int k = std::clamp(int(round(x / W)), -2, 2);
    double lx = x - k * W, r = len2(y, z), v = atan2(y, z);
    static const int now[5] = {9, 0, 0, 0, 0};
    double roll = k == 2 ? .16 : .02;
    {
        const double st = 2 * M_PI / 8;
        double u = v / st + roll;
        int n = int(round(u));
        double yy = (u - n) * st * R, s = 1.18;
        int d = ((now[k + 2] - n) % 10 + 10) % 10;
        bool ln = false;
        if (d == 0 || d == 1 || d == 3 || d == 4 || d == 8 || d == 9) {
            double e = d == 9 ? dig9(lx / s, yy / s) : digit(d, lx / s, yy / s);
            ln = e * s < .036;
        }
        add(h, box2(abs(lx), r - R + .10, W / 2 - .014, .10, .02), ln ? -1 : 10 + k);
    }
    add(h, cyl(y, z, x, .60, 1.0, .02), -1);
    {
        double out = box3(p - V{0, 0, .42}, {1.24, .64, .33}, .08), in = box2(x, y, 1.01, .37, .04);
        double lip = box3(p - V{0, 0, .78}, {1.24, .64, .05}, .06);
        bool sc = false;
        for (int a = -1; a <= 1; a += 2)
            for (int b = -1; b <= 1; b += 2) {
                double e = len2(x - a * 1.125, y - b * .53);
                if (e < .042) sc = true;
            }
        add(h, max(min(out, lip), -in), sc ? -1 : 1);
    }
    add(h, cyl(y, z - .42, x, .10, 1.42, .02), 3);
    return h;
}
Hit oiljug(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q - V{0, -.0, 0}, -12), -24), -4);
    double x = p.x, y = p.y, z = p.z;
    // A plastic jug of engine oil, left open: sloped shoulder, a handle through it, oil run down the front.
    double top = .46 + .20 * std::clamp((x + .60) / .70, 0.0, 1.0) - .0;
    double hw = .72, d = smax(smax(abs(x) - hw, max(y - top, -1.10 - y), .14), abs(z) - .25, .12);
    {
        V g = rz(V{x + .40, y - .14, 0}, 14);
        double hole = box2(g.x, g.y, .125, .25, .12);
        d = smax(d, -hole, .05);
        add(h, max(hole - .03, abs(z - .12) - .04), -1);
    }
    // Label with a drop of oil on it, ribs at the foot, and the run of oil from the mouth.
    bool ln = false;
    if (z > .1) {
        double lb = box2(x + .10, y + .53, .46, .37, .05);
        if (abs(lb) < .014) ln = true;
        double u = x + .12, w = y + .60, dr = len2(u, w) - .135;
        {
            double t = std::clamp((w - .02) / .30, 0.0, 1.0);
            if (w > .02 && w < .30) dr = min(dr, abs(u) - .133 * (1 - t) * (1 - .25 * t));
        }
        if (dr < 0) ln = true;
        double run = 9;
        auto drip = [&](double cx, double lo, double w0) {
            double cw = w0 + .012 * sin(y * 9 + cx * 20);
            run = min(run, y > lo ? abs(x - cx) - cw : len2(x - cx, (y - lo) * .8) - w0 * 1.12);
        };
        drip(.24, .12, .038);
        drip(.36, -.46, .046);
        drip(.47, .24, .034);
        if (y > .40) run = min(run, box2(x - .35, y - .56, .160, .075, .05));
        if (run < 0) ln = true;
    }
    add(h, d * .8, ln ? -1 : 1);
    // Mouth: a threaded neck, open, with the rim wet.
    {
        double r = len2(x - .30, z);
        add(h, max(r - .185, max(y - .90, .50 - y)), abs(y - .70) < .013 || abs(y - .78) < .013 ? -1 : 2);
        add(h, max(abs(r - .185) - .035, abs(y - .90) - .045), 3);
        add(h, max(r - .150, abs(y - .92) - .01), -1);
    }
    return h;
}
Hit limit(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q, -5), 20), -4);
    double r = len2(p.x, p.y);
    // A round speed limit sign, bent at one edge: a raised rim, a black ring, the number.
    double bend = .06 * p.x * p.x + .12 * std::clamp((p.x * -.6 + p.y * .8 - .62) / .4, 0.0, 1.0), z = p.z + bend;
    bool ln = r > .74 && r < .86;
    const double s = 1.22;
    for (int i = 0; i < 3; i++) {
        double u = (p.x - (i - 1) * .425) / s, v = p.y / s;
        if ((i ? dig0(u, v) : dig4(u + .01, v)) * s < .056) ln = true;
    }
    for (int i = -1; i <= 1; i += 2)
        if (len2(p.x, p.y - i * .56) < .040) ln = true;
    double e = r - 1.02 - .012 * noise(atan2(p.x, p.y) * 4 + 9, 2);
    add(h, max(e, abs(z) - .035) * .8, ln ? -1 : 1);
    return h;
}
Hit dna(V q) {
    Hit h{9, 0};
    V p = rz(ry(rx(q, -8), 0), -24);
    const double R = .50, W = 3.3;
    double y = p.y;
    if (abs(y) > 1.75) return {abs(y) - 1.70, 0};
    for (int s = 0; s < 2; s++) {
        double a = y * W + s * M_PI * .86;
        double d = len2(p.x - R * cos(a), p.z - R * sin(a)) - .135;
        add(h, max(d * .52, abs(y) - 1.36), 97 + s);
    }
    double st = .235;
    for (int k = -1; k <= 1; k++) {
        double yy = st * (round(y / st) + k);
        if (abs(yy) > 1.3) continue;
        double a = yy * W, b = a + M_PI * .86;
        V A{R * cos(a), yy, R * sin(a)}, B{R * cos(b), yy, R * sin(b)};
        int i = int(round(y / st)) + k + 40;
        if (abs(A.x - B.x) > .34) add(h, cap(p, A, B, .052), 10 + i);
    }
    return h;
}
Hit tortoise(V q) {
    Hit h{9, 0};
    V p = ry(rx(q, -5), -24);  // walking to the right, its head a little nearer to us
    // The shell: a tall dome cut flat below, its plates parted by grooves, and on its side a racing number.
    V c = p - V{-.16, -.12, 0};
    {
        double dome = smax(ell(c, {.98, .86, .74}), -.02 - c.y, .06);
        V n = c - V{-.02, .37, 0};
        double r = len2(n.x, n.y), a = atan2(n.x, n.y);
        bool side = c.z > 0, ln = side && abs(r - .335) < .020;
        if (side && dig1((n.x + .01) / 1.02, n.y / 1.02) * 1.02 < .058) ln = true;
        if (side && r > .335)
            for (double t : {-2.02, -1.12, -.38, .38, 1.12, 2.02})
                if (abs(sin(a - t)) * r < .018 && cos(a - t) > 0) ln = true;
        add(h, dome * .8, ln ? -1 : 90);
    }
    {   // The rim, in plates of its own.
        V r = c - V{0, -.05, 0};
        double k = len({r.x / 1.06, 0, r.z / .82}), d = box2((k - 1) * .82 + .07, r.y, .10, .085, .06);
        double a = atan2(r.z / .82, r.x / 1.06), s = M_PI / 8;
        bool ln = abs(a - s * round(a / s)) < .022 && k > .97;
        add(h, d * .7, ln ? -1 : 92);
    }
    // Neck and head, stretched forward and up: a beak of a mouth and one eye.
    {
        double d = smin(cap(p, {.62, -.28, .06}, {1.06, .10, .08}, .165), ell(p - V{1.20, .24, .08}, {.275, .205, .20}), .10);
        V e = p - V{1.22, .30, .08};
        bool ln = e.z > 0 && len2(e.x, e.y) < .050;
        if (e.z > 0 && e.x > .02 && abs(e.y + .115 - .22 * e.x) < .013) ln = true;
        if (e.z > 0 && p.x < 1.0 && p.x > .80)
            for (double t : {.86, .97})
                if (abs(p.x - t + (p.y - .02) * .55) < .012) ln = true;
        add(h, d * .8, ln ? -1 : 20);
    }
    // Four stout legs in mid step, with nails, and a tail.
    const double L[4][3] = {{.62, .20, .46}, {-.66, -.16, .46}, {.34, -.10, -.44}, {-.40, .16, -.44}};
    for (int i = 0; i < 4; i++) {
        double x = L[i][0], s = L[i][1], z = L[i][2];
        double d = smin(cap(p, {x, -.30, z * .9}, {x + s, -.74, z}, .185), ell(p - V{x + s + .05, -.84, z}, {.235, .12, .20}), .08);
        d = max(d, -.90 - p.y);
        bool ln = false;
        for (int k = 0; k < 3; k++)
            if (p.y < -.79 && p.x > x + s + .02 && abs(p.x - x - s - .07 - k * .085) < .014) ln = true;
        add(h, d * .8, ln ? -1 : 30 + 2 * i);
    }
    add(h, cap(p, {-1.02, -.24, 0}, {-1.30, -.36, .02}, .055) * .8, 40);
    return h;
}
Hit startlights(V q) {
    Hit h{9, 0};
    V p = ry(rx(q, -5), 16);
    // The starting lights of a drag strip: a post on a foot, three pairs of lamps dark and the last one, green, lit.
    add(h, box3(p - V{0, .02, 0}, {.13, 1.38, .12}, .03), 2);
    add(h, box3(p - V{0, -1.42, .02}, {.60, .10, .36}, .04), 4);
    for (int i = 0; i < 4; i++)
        for (int s = -1; s <= 1; s += 2) {
            const double R = .27;
            bool lit = i == 3;
            V c = p - V{s * .46, 1.08 - i * .60, .08};
            double r = len2(c.x, c.y);
            // The lamp's can: a thick ring around the lens. Hoods were tried and looked like eyelids.
            bool dark = c.z > .10 && (lit ? abs(r - .195) < .016 : r < .178);
            add(h, cyl(c.x, c.y, c.z, R, .15, .03), dark ? -1 : 90 + 2 * i);
            if (lit)  // the light, in rays off the outer side
                for (int k = 0; k < 3; k++) {
                    double t = (58 + k * 34) * M_PI / 180;
                    V u{s * sin(t), cos(t), 0};
                    add(h, cap(c, u * .42, u * .62, .042), 98);
                }
        }
    return h;
}
Hit glove(V q) {  // a racing glove, closed in a fist
    Hit h{9, 0};
    V p = rz(ry(rx(q, -6), 24), -5);
    // The hand behind the fingers.
    add(h, smax(box3(p - V{.02, .20, -.16}, {.66, .60, .34}, .26), -9, .01), 10);
    // Four fingers, bent over the palm: two joints that show, the tip tucked in.
    for (int i = 0; i < 4; i++) {
        const double x = -.485 + .325 * i, top = .74 + (i == 0 ? -.08 : i == 3 ? -.12 : i == 1 ? .02 : 0), r = i == 3 ? .150 : .168;
        double d = cap(p, {x, top - .06, -.20}, {x, top, .20}, r);
        d = smin(d, cap(p, {x, top, .20}, {x * .97, top - .44, .34}, r), .05);
        d = smin(d, cap(p, {x * .97, top - .44, .34}, {x * .95, top - .56, .12}, r), .05);
        // Air holes, as in a driver's glove.
        const double u = p.x - x, v = p.y - top + .19;
        add(h, d, p.z > .3 && min(len2(u, v - .075), len2(u, v + .075)) < .034 ? -1 : 20 + 2 * i);
    }
    // The thumb, across the fingers.
    double t = smin(cap(p, {-.62, -.30, .10}, {-.56, .02, .42}, .20), cap(p, {-.56, .02, .42}, {.12, .10, .60}, .172), .10);
    add(h, t, 40);
    // The wrist and the cuff, with its strap.
    add(h, box3(p - V{.0, -.46, -.10}, {.50, .22, .30}, .20), 12);
    const double w = .56 + .10 * std::clamp((-.58 - p.y) / .5, 0.0, 1.0);
    add(h, max(box2(p.x, p.z + .08, w, .36, .28), abs(p.y + .86) - .30) * .9, 14);
    add(h, max(box2(p.x, p.z + .08, w + .05, .41, .30), abs(p.y + .80) - .115) * .9, 16);
    add(h, box3(p - V{.26, -.80, .36}, {.20, .15, .05}, .04), 18);
    return h;
}
Hit parkmeter(V q) {  // a parking meter, its time run out
    Hit h{9, 0};
    V p = ry(rx(q, -4), 24);
    const V c = p - V{0, .42, 0};
    // The head: a round top over a body that narrows to the neck.
    const double half = .60 - .16 * std::clamp((-.10 - c.y) / .62, 0.0, 1.0), flat = c.y > 0 ? len2(c.x, c.y) - .60 : max(abs(c.x) - half, -.72 - c.y);
    const double head = smax(flat, abs(c.z) - .27, .10);
    int id = 10;
    if (c.z > .12) {
        // The window: a scale, and the needle down at zero.
        const double r = len2(c.x, c.y - .02), a = atan2(c.y - .02, c.x), u = a / M_PI * 6;
        if (c.y > .02 && r < .45) {
            id = -1;
            if (r > .30 && r < .39 && abs(u - round(u)) * r < .045 && u > .3 && u < 5.7) id = 95;
            if (seg(c.x, c.y, 0, .06, .30, .13) < .030 || r < .10) id = 95;
        }
        // "P", and the slot for the coin.
        const double x = (c.x + .03) / 1.12, y = (c.y + .30) / 1.12;
        const double bowl = x < .03 ? min(seg(x, y, -.10, .17, .03, .17), seg(x, y, -.10, -.01, .03, -.01)) : abs(len2(x - .03, y - .08) - .09);
        if (min(seg(x, y, -.10, .17, -.10, -.17), bowl) < .042) id = -1;
        if (box2(c.x, c.y + .60, .17, .026, .02) < 0) id = -1;
    }
    add(h, head * .8, id);
    // Its brow, the neck, the collar and the post.
    add(h, smax(max(abs(len2(c.x, c.y) - .61) - .045, -c.y + .02), abs(c.z - .20) - .16, .03) * .8, 12);
    add(h, cyl(p.x, p.z, p.y + .40, .25, .10, .04), 14);
    add(h, cyl(p.x, p.z, p.y + 1.30, .145, .85, .02), 16);
    add(h, cyl(p.x, p.z, p.y + 1.18, .30, .07, .03), 18);
    return h;
}
