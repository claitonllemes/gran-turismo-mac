// The gold badges, one function for each object.
#pragma once
#include "shapes.hpp"
// A flat line whose half width goes from ra to rb.
double taper(double x, double y, double ax, double ay, double ra, double bx, double by, double rb) {
    double vx = bx - ax, vy = by - ay, h = std::clamp(((x - ax) * vx + (y - ay) * vy) / (vx * vx + vy * vy), 0.0, 1.0);
    return len2(x - ax - vx * h, y - ay - vy * h) - (ra + (rb - ra) * h);
}
Hit helmet(V q) {
    Hit h{9, 0};
    V p = ry(rx(q, -7), 40);
    double az = atan2(p.x, p.z + .10), y = p.y, ax = abs(p.x);
    // The shell and the chin bar are one piece, cut flat at the neck.
    double d = smin(ell(p - V{0, .12, -.12}, {.90, .96, 1.06}), ell(p - V{0, -.44, .34}, {.66, .48, .78}), .30);
    d = smax(d, -.84 - y, .07);
    double yc = .13 + .05 * az * az, e = box2(az * .95, y - yc, 1.08, .30 - .05 * abs(az), .20);
    {
        int id = 1;
        if (y > .40 && (abs(ax - .19) < .014 || ax < .115)) id = -1;                              // the stripes over the crown
        double t = az - .30, sw = y - .60 + .10 * t * t;                                           // the painted sweep above the visor, and its thin twin
        if (t > 0 && abs(sw) < min(.085, min(.10 * t, .16 * (1.42 - t)))) id = -1;
        if (t > .30 && t < 1.25 && abs(sw - .135) < .012) id = -1;
        double lo = y + .40 - .20 * (az - .6);                                                     // the same idea along the jaw
        if (az > .55 && abs(lo) < min(.055, min(.12 * (az - .55), .16 * (1.60 - az)))) id = -1;
        if (az > .80 && az < 1.50 && abs(lo + .100) < .012) id = -1;
        if (abs(y + .66) < .013) id = -1;                                                          // the trim at the neck
        double vent = p.z > .4 ? box2(p.x, y + .44, .25, .080, .05) : 9;                           // the vent in the chin, with its frame
        if (vent < 0 && abs(y + .44) > .012 && abs(ax - .085) > .012) id = -1;
        if (abs(vent - .045) < .010) id = -1;
        add(h, d * .8, id);
    }
    // The padding that shows under the shell.
    add(h, smax(smin(ell(p - V{0, .12, -.12}, {.82, .96, .96}), ell(p - V{0, -.44, .34}, {.58, .52, .68}), .30), max(-.96 - y, y + .80), .05) * .8,
        abs(sin(az * 9)) < .10 ? -1 : 7);
    // The visor stands proud of the shell: a strip against the sun, dark glass with the light sliding over it, a tab to lift it.
    {
        double u = az + .55 * (y - yc), top = y - yc - .165 + .05 * abs(az);
        bool glint = (u > .06 && u < .30) || (u > .37 && u < .43);
        int id = 2;
        if (e < -.050) id = e < -.080 && top > .018 ? 92 : top > -.012 ? -1 : glint && e < -.085 ? 92 : -1;
        add(h, max(d - .035, e * .8) * .7, id);
        add(h, box3(ry(p - V{.30, -.155, 1.10}, -16), {.085, .032, .060}, .02), 94);
    }
    // The hinge: a plate, its screw, and the post for the neck strap below.
    {
        double u = p.z - .02, v = y - .20, r = len2(u, v);
        double plate = smin(r - .150, seg(u, v, 0, 0, .20, -.02) - .085, .06);
        add(h, max(plate, abs(p.x - .87) - .09), abs(r - .088) < .012 || (abs(v - .5 * u) < .013 && r < .065) ? -1 : 4);
        double b = len2(p.z + .30, y + .30);
        add(h, max(b - .070, abs(p.x - .82) - .10), b < .026 ? -1 : 5);
    }
    return h;
}
Hit crowned(V q) {
    Hit h{9, 0};
    // A slick on its wheel, standing.
    {
        V p = ry(q - V{0, -.44, 0}, -30);
        double r = len2(p.x, p.y), a = atan2(p.y, p.x), z = p.z;
        double body = box2(r - .66, z, .26, .42, .13);
        bool band = z > .3 && abs(r - .735) < .026 && abs(sin(a - .4)) > .42;
        add(h, body, band ? -1 : 1);
        add(h, box2(r - .485, z - .36, .035, .07, .02), 2);
        double st = 2 * M_PI / 7, aa = a - .2;
        aa -= st * round(aa / st);
        double sx = r * cos(aa), sy = r * sin(aa);
        add(h, box3({sx - .27, sy, z - .30 + .10 * sx}, {.22, .034 + .05 * abs(sx - .2), .04}, .015) * .9, 3);
        add(h, max(r - .115, abs(z - .33) - .06), r < .050 ? -1 : 4);
        add(h, max(r - .49, abs(z - .06) - .03), -1);
    }
    // The crown, a little askew on top of it.
    {
        V c = rx(rz(q - V{0, .26, 0}, 5), -14) * (1 / 1.36);
        double r = len2(c.x, c.z), a = atan2(c.x, c.z) + .16, y = c.y, st = 2 * M_PI / 5, aa = a - st * round(a / st);
        double R = .47 + .14 * y, top = .62 - .36 * pow(abs(aa) / (st / 2), .85);
        double wall = max(max(abs(r - R) - .032, y - top), .02 - y);
        bool gem = r > R && abs(aa) * 1.25 + abs(y - .30) < .105;
        add(h, wall * .55, gem ? -1 : r < R - .02 ? 11 : 10);
        double band = box2(r - .49, y - .08, .045, .085, .02), b2 = a - st / 2 * round(a / (st / 2));
        add(h, band, len2(b2 * .49, y - .08) < .030 ? -1 : 12);
        V t{r * sin(aa), y - .645, r * cos(aa) - .56};
        add(h, len(t) - .075, r > .1 && c.z < -.2 ? 11 : 10);
    }
    return h;
}
Hit nitrous(V q) {
    Hit h{9, 0};
    V p = rx(rz(q - V{0, 0, 1.0}, -46), -33);  // close to the eye and lying across the badge, the valve coming towards us
    double r = len2(p.x, p.z), y = p.y, a = atan2(p.x, p.z);
    // The bottle, its name along it, and the two straps that hold it.
    {
        double top = .26, d = y > top ? ell({p.x, y - top, p.z}, {.56, .36, .56}) : r - .56;
        d = smax(d, -1.42 - y, .12);
        double u = -(y + .56), v = a * .56, l = 9;  // u runs from the valve to the foot
        if (p.z > 0) {
            l = min(min(seg(u, v, -.44, -.23, -.44, .23), seg(u, v, -.44, .23, -.14, -.23)), seg(u, v, -.14, -.23, -.14, .23)) - .046;
            double x2 = u - .05, y2 = v + .16;
            double two = min(min(abs(len2(x2, y2 - .055) - .060) + (y2 < .055 && x2 < .025 ? .2 : 0), seg(x2, y2, .055, .025, -.06, -.115)), seg(x2, y2, -.06, -.115, .075, -.115));
            l = min(l, two - .026);
            l = min(l, abs(box2(u - .37, v, .150, .23, .150)) - .046);
        }
        add(h, d * .9, l < 0 ? -1 : 1);
        for (double s : {.20, -1.24}) add(h, box2(r - .575, y - s, .035, .075, .015), 2);
    }
    // Neck, valve and the wheel that opens it.
    add(h, max(r - .20, abs(y - .66) - .10), 3);
    add(h, box3(p - V{0, .85, 0}, {.20, .13, .20}, .04), 4);
    add(h, max(r - .065, abs(y - 1.02) - .10), 5);
    {
        double st = 2 * M_PI / 5, aa = a - st * round(a / st), hole = len2(r * cos(aa) - .185, r * sin(aa)) - .050;
        double w = box2(r, y - 1.14, .30 + .022 * cos(10 * a), .065, .03);
        add(h, w * .8, y > 1.14 && (hole < 0 || abs(r - .085) < .012) ? -1 : 7);
    }
    // The outlet, and a small gauge across from it.
    {
        V n = p - V{.34, .85, 0};
        double rn = len2(n.y, n.z);
        add(h, max(rn - .095, abs(n.x) - .17), 8);
        add(h, max(rn - .130, abs(n.x - .10) - .055), 9);
        V g = rx(p - V{-.36, .85, .06}, 40);
        double rg = len2(g.x, g.y);
        add(h, max(rg - .175, abs(g.z) - .06), g.z > 0 && (abs(rg - .125) < .013 || seg(g.x, g.y, 0, 0, .05, .07) < .014) ? -1 : 10);
    }
    // The gas rushing out, in two billows.
    {
        auto puff = [&](double x, double y0, double z, double r0) { return len(p - V{x, y0, z}) - r0; };
        double a1 = smin(smin(puff(.60, .85, 0, .095), puff(.73, .78, 0, .13), .05), smin(puff(.90, .62, .06, .19), puff(1.00, .36, .08, .20), .05), .05);
        double a2 = smin(smin(puff(1.10, .50, -.16, .17), puff(1.24, .28, -.16, .20), .05), smin(puff(1.22, .0, -.12, .20), puff(1.04, -.08, -.08, .15), .05), .05);
        add(h, a1 * .9, 20);
        add(h, a2 * .9, 21);
    }
    return h;
}
Hit rallylamps(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{0, .12, 0}, -7), 30);
    for (int s = -1; s <= 1; s += 2) {
        V c = p - V{s * .72, .14, 0};
        int k = (s > 0) * 10;
        double r = len2(c.x, c.y), z = c.z;
        // The can behind, with its cooling fins, and the ring in front.
        double back = std::clamp((-z - .30) / .55, 0.0, 1.0), can = max(r - .60 * sqrt(max(1 - back * back, .02)), abs(z + .42) - .42);
        add(h, can * .6, z < -.12 && z > -.34 && abs(z + .23) > .085 ? -1 : 1 + k);
        add(h, box2(r - .625, z - .06, .055, .12, .035), 2 + k);
        // The lens: ribs, the cap over the bulb, and specks of mud.
        double bow = sqrt(max(1 - c.y * c.y / .40, .02)), w = c.x / bow, rib = abs(w - .145 * round(w / .145)) * bow, mud = 9;  // the ribs bow with the glass
        for (int i = 0; i < 6; i++) {
            double u = c.x - (h2(i, 21 + s) - .5) * .95, v = c.y - .05 - (h2(i, 31 + s) - .5) * .80, t = atan2(v, u);
            mud = min(mud, len2(u, v) - (.028 + .050 * h2(i, 41 + s)) * (.7 + .6 * noise(2 * cos(t) + i, 2 * sin(t) + 5)));
        }
        bool ln = r > .20 ? rib < .012 || abs(c.y) < .012 || r > .545 : r > .165 || r < .045;
        add(h, max(max(len(c - V{0, 0, -1.30}) - 1.44, r - .58), -z), ln || mud < 0 ? -1 : 90);
        // The mud caked at the bottom, over the ring.
        double m = (c.y + .40 - .20 * c.x * s - .34 * (noise(c.x * 7 + 20 * s, 3) - .5)) * .7;
        m = max(m, r - .69 - .10 * (noise(c.x * 6 + 9, c.y * 6 + 4 * s) - .5));
        add(h, smax(m, abs(z - .13) - .11, .05) * .7, 93);
        add(h, box3(c - V{0, -.76, -.14}, {.18, .16, .12}, .03), 3 + k);
        add(h, box3(c - V{0, .70, .02}, {.085, .055, .10}, .02), 4 + k);
    }
    add(h, cap(p, {-1.16, -.88, -.10}, {1.12, -.88, -.10}, .125), 30);
    const double m[][4] = {{-.06, .98, .1, .075}, {.12, .80, .1, .040}, {-1.24, .84, .1, .055}, {1.30, .92, .1, .050}};
    for (auto &c : m) {
        V o = p - V{c[0], c[1], c[2]};
        add(h, ell(o, {c[3] * 1.4, c[3], c[3]}) * .7 + .05 * (noise(p.x * 13, p.y * 13) - .5), 31);
    }
    return h;
}
Hit kabuto(V q) {
    Hit h{9, 0};
    V p = rx(q - V{0, -.22, 0}, -5);  // square to us
    double y = p.y, az = atan2(p.x, p.z), aa = abs(az), ax = abs(p.x), r = len2(p.x, p.z);
    // The bowl, in ridged plates, with its rim and the knob on top.
    {
        double st = M_PI / 6, l = az - st * round(az / st);
        add(h, max(ell(p - V{0, .20, -.04}, {.72, .74, .78}), .16 - y) * .85, abs(l) * r < .014 && r > .17 ? -1 : 1);
        add(h, box2(r - .72, y - .20, .050, .065, .02), 2);
        add(h, ell(p - V{0, .95, -.04}, {.15, .08, .15}), 3);
    }
    // The peak over the eyes.
    {
        double t = std::clamp((r - .66) / .34, 0.0, 1.0);
        add(h, max(max(abs(y - .15 + .13 * t + .10 * ax * ax) - .035, r - 1.02 + .16 * ax), .30 - p.z) * .7, 4);
    }
    // The neck guard: four lames, each wider than the one above, open at the face.
    for (int i = 0; i < 4; i++) {
        double st = M_PI / 11, l = az - st * round(az / st), y0 = .10 - i * .225, R = .76 + .125 * i + .34 * (y0 - y);
        add(h, max(max(abs(r - R) - .036, abs(y - y0 + .10) - .125), (.50 + .02 * i - aa) * r * .8) * .8,
            abs(l) * r < .015 && abs(y - y0 + .15) < .045 || r < R - .02 ? -1 : 10 + i);  // the marks are its lacing
    }
    // The turned-back plates at the temples.
    for (int s = -1; s <= 1; s += 2) {
        V f = ry(p - V{s * .84, .02, .44}, s * -36);
        double e = box2(f.x, f.y, .22, .22, .09);
        add(h, max(e, abs(f.z) - .04), abs(e + .065) < .013 ? -1 : 20 + (s > 0));
    }
    // The crest: two horns, thicker in the middle, and the sun between them.
    {
        double d = 9, z = p.z - .80, lx = 0, ly = 0, lw = 0;
        for (int i = 0; i <= 32; i++) {  // short pieces along a curve
            double t = i / 32.0, m = 1 - t, X = 3 * m * m * t * .62 + 3 * m * t * t * 1.02 + t * t * t * .74 + m * m * m * .06,
                   Y = m * m * m * .38 + 3 * m * m * t * .36 + 3 * m * t * t * .86 + t * t * t * 1.56;
            double w = .012 + .135 * pow(m, .55) * (.55 + .45 * min(1.0, t * 3.5));
            if (i) d = smin(d, taper(ax, y, lx, ly, lw, X, Y, w), .012);
            lx = X, ly = Y, lw = w;
        }
        add(h, smax(d, abs(z) - .060, .10) * .8, 95);
        double c = len2(p.x, y - .46);
        add(h, max(c - .20, abs(z - .08) - .05), abs(c - .135) < .013 ? -1 : 32);
    }
    // Nobody inside: only the cord that ties it, hanging from the temples to a bow.
    {
        const V k{0, -.68, .56};
        for (int s = -1; s <= 1; s += 2) {
            V a{s * .60, -.12, .50}, m{s * .42, -.46, .60};
            add(h, smin(cap(p, a, m, .050), cap(p, m, k, .050), .10), 40);
            V l = rz(p - k - V{s * .19, .02, .03}, s * -16);
            add(h, max(ell(l, {.20, .115, .07}), -ell(l - V{s * .02, 0, 0}, {.105, .045, .2})) * .7, 42);
            add(h, max(taper(p.x, p.y, k.x + s * .03, k.y, .040, k.x + s * .17, k.y - .31, .075), abs(p.z - k.z - .02) - .045) * .8, 44);
        }
        add(h, ell(p - k - V{0, 0, .06}, {.085, .095, .08}), 46);
    }
    return h;
}
Hit alarm(V q) {
    Hit h{9, 0};
    V p = ry(rx(q - V{0, -.16, 0}, -5), 20);
    double r = len2(p.x, p.y), z = p.z, a = atan2(p.x, p.y);
    add(h, box2(r, z + .06, .86, .30, .10), 1);
    add(h, box2(r - .82, z - .24, .070, .075, .04), 2);
    // The dial, light, at three in the morning.
    {
        double st = M_PI / 6, k = round(a / st), l = (a - st * k) * r;
        bool q4 = int(k + 12) % 3 == 0;
        bool ln = r > (q4 ? .52 : .59) && r < .69 && abs(l) < (q4 ? .034 : .016);
        double hands = min(taper(p.x, p.y, 0, -.08, .035, 0, .47, .024), taper(p.x, p.y, -.06, 0, .042, .34, 0, .036));
        add(h, max(r - .77, abs(z - .22) - .02), ln || hands < 0 || r < .075 ? -1 : 90);
    }
    // Bells, hammer and handle on top, two feet below.
    for (int s = -1; s <= 1; s += 2) {
        V b = rz(p - V{s * .56, .94, -.04}, s * 33);
        double d = max(ell(b, {.42, .36, .42}), -b.y);
        add(h, max(d, -ell(b - V{0, -.02, 0}, {.37, .30, .37})) * .8, abs(b.y - .065) < .012 ? -1 : 5 + (s > 0) * 2);
        add(h, ell(b - V{0, .37, 0}, {.075, .06, .075}), 6 + (s > 0) * 2 + 20);
        add(h, cap(b, {0, -.24, 0}, {0, .1, 0}, .055), 40);
        add(h, cap(p, {s * .50, -.70, -.02}, {s * .70, -1.06, .04}, .085), 9);
        add(h, len(p - V{s * .70, -1.07, .04}) - .115, 11);
    }
    add(h, cap(p, {0, .82, -.04}, {0, 1.12, -.04}, .032), 12);
    add(h, box3(p - V{0, 1.14, -.04}, {.125, .075, .075}, .03), 13);
    {
        V c = p - V{0, 1.02, -.22};
        double t = len2(c.x / 1.0, c.y / 1.15);
        add(h, max(len2(t - .40, c.z) - .045, -c.y + .1) * .8, 14);
    }
    return h;
}
Hit owl(V q) {
    Hit h{9, 0};
    const double k = 1.66;  // only the head, filling the badge
    V c = rx(q, -4) * (1 / k);
    double ax = abs(c.x), sx = c.x > 0 ? 1 : -1, a = atan2(ax, -c.y);  // a: from the chin, up each side
    // The skull and the cheeks, ending in ragged feathers below, and the tufts.
    double d = smin(ell(c - V{0, .0, 0}, {.72, .49, .50}), ell(c - V{0, -.30, .02}, {.56, .46, .46}), .16);
    d += .060 * (1 - abs(cos(a * 5.5))) * std::clamp((-.05 - c.y) / .25, 0.0, 1.0);
    for (double j : {0.0, 1.0}) d = smin(d, max(taper(ax, c.y, .34, .28, .14, .64 - .04 * j, .70 - .10 * j, .012), abs(c.z - .06 + .04 * j) - .10 + .10 * max(c.y - .3, 0.0)), .07);
    int id = 10;
    if (c.z > 0) {
        double ex = ax - .275, ey = c.y + .02, r = len2(ex, ey), t = atan2(ey, ex);
        if (r < .270) id = r > .243 ? -1 : r > .118 ? 92 : len2(c.x - sx * .275 + .042, c.y - .030) < .038 ? 92 : -1;  // eyes that will not close
        double br = c.y - .235 - .50 * (ax - .10);
        if (id == 10 && ax < .54 && abs(br) < .016 * std::clamp((.58 - ax) / .2, 0.0, 1.0)) id = -1;  // the brow
        // Short feathers around the eyes, and a few marks on the forehead.
        double st = M_PI / 11, l = (t - st * round(t / st)) * r;
        if (id == 10 && br < -.05 && r > .305 && r < .372 && ax > .20 && abs(l) < .014 * std::clamp((.382 - r) / .05, 0.0, 1.0)) id = -1;
        for (int i = 0; i < 2; i++)
            if (abs(ax - .085 * i) < .015 * std::clamp((c.y - .27 - .045 * i) / .05, 0.0, 1.0) && c.y < .37 + .045 * i) id = -1;
    }
    add(h, d * .7 * k, id);
    V b = rx(c - V{0, -.19, .50}, 14);
    add(h, smax(ell(b, {.092, .17, .14}), b.y - .12, .03) * .8 * k, 97);
    return h;
}
Hit fuel(V q) {  // a fuel gauge, its needle at the half
    Hit h{9, 0};
    V p = ry(rx(q - V{0, -.42, 0}, -7), 20);
    // A half moon with a short foot: the case, its rim, and the dark face inside.
    const auto moon = [&](double r) { return p.y > 0 ? len2(p.x, p.y) - r : box2(p.x, p.y, r, .52 - (1.30 - r), .16); };
    add(h, smax(moon(1.30), abs(p.z + .22) - .26, .06), 10);
    add(h, smax(max(moon(1.30), -moon(1.14)), abs(p.z - .16) - .10, .05), 12);
    // On the face: eight steps, the first four full; E and F.
    const double r = len2(p.x, p.y), a = atan2(p.y, -p.x) / M_PI * 8;  // 0 at E, 8 at F
    int id = -1;
    if (p.y > 0 && a > 0 && a < 8) {
        const double u = (a - floor(a) - .5) * r * M_PI / 8, step = box2(u, r - .90, .145, .125, .03);
        if (step < 0 && (a < 4 || step > -.034)) id = 95;
    }
    const double ex = p.x + .49, fx = p.x - .49, y = p.y - .17, w = .036;
    if (min(min(seg(ex, y, -.08, -.13, -.08, .13), seg(ex, y, -.08, .13, .08, .13)), min(seg(ex, y, -.08, 0, .05, 0), seg(ex, y, -.08, -.13, .08, -.13))) < w) id = 95;
    if (min(min(seg(fx, y, -.07, -.13, -.07, .13), seg(fx, y, -.07, .13, .09, .13)), seg(fx, y, -.07, 0, .06, 0)) < w) id = 95;
    add(h, max(moon(1.16), abs(p.z - .12) - .02), id);
    // The needle, straight up, and its hub.
    const double n = std::clamp(p.y / .70, 0.0, 1.0);
    add(h, max(box2(p.x, p.y - .33, .075 - .045 * n, .38, .02), abs(p.z - .22) - .03) * .8, 96);
    add(h, cyl(p.x, p.y + .02, p.z - .22, .17, .08, .04), 98);
    return h;
}
Hit prototype(V q) {  // a closed Le Mans car, its lights on: the bubble, the wide wheel arches and the wing
    Hit h{9, 0};
    V p = ry(rx(q - V{-.04, .02, .0}, -13), 25);  // the nose is at +z
    const double ax = abs(p.x);
    // The body: a flat nose between two wheel arches, a deck behind.
    double body = smax(box3(p - V{0, -.36, -.45}, {.98, .20, 1.45}, .14), p.y + .20 + .24 * std::clamp((p.z + .1) / 1.1, 0.0, 1.0), .08);
    body = smin(body, ell(V{ax - .76, p.y + .32, p.z - .36}, {.31, .37, .72}), .07);
    body = smin(body, ell(V{ax - .76, p.y + .26, p.z + 1.25}, {.30, .40, .62}), .10);
    int id = 10;
    if (p.z > .55 && p.y > -.40) {
        // Behind each clear cover, two lamps.
        const double lx = ax - .76, ly = p.y + .235;
        if (box2(lx, ly, .215, .105, .09) < 0) id = min(len2(lx - .095, ly), len2(lx + .095, ly)) < .070 ? 95 : -1;
    }
    if (p.z > .3 && box2(ax - .25, p.z - .62, .10, .17, .05) < 0 && p.y > -.45) id = -1;  // the ducts on the nose
    if (p.z > .8 && box2(p.x, p.y + .455, .40, .042, .03) < 0) id = -1;                      // the mouth
    add(h, body * .8, id);
    // The bubble: windscreen, side windows, and the one wiper.
    const V c = p - V{0, -.10, -.50};
    const double bubble = smax(ell(c, {.55, .56, .92}), -c.y - .15, .04);
    int glass = 12;
    if (c.y > .13 && c.y < .425) {
        const double post = c.z - .36 + .9 * (c.y - .13);  // the post leans back
        if (post > .06 && ax < .50) glass = abs(p.x - .02 - .55 * (c.y - .13)) < .018 && c.y < .36 ? 12 : -1;
        if (post < -.05 && c.z > -.30) glass = -1;
    }
    add(h, bubble * .8, glass);
    // The splitter, and the dark under the car.
    add(h, box3(p - V{0, -.59, .84}, {1.04, .040, .30}, .03), 20);
    for (int s = -1; s <= 1; s += 2) {
        // Tires, in the arches' cut.
        add(h, cyl(p.y + .44, p.z - .34, p.x - s * .80, .33, .19, .05), 24);
        add(h, cyl(p.y + .40, p.z + 1.25, p.x - s * .80, .37, .20, .05), 26);
        // Mirrors.
        add(h, cap(p, {s * .46, .10, -.10}, {s * .66, .17, -.06}, .022), 30);
        add(h, box3(p - V{s * .70, .18, -.06}, {.085, .055, .05}, .04), 30);
        // The wing's ends and posts.
        add(h, box3(p - V{s * .98, .40, -1.66}, {.050, .23, .29}, .04), 42);
        add(h, box3(p - V{s * .40, .20, -1.66}, {.050, .30, .12}, .03), 44);
    }
    add(h, box3(rx(p - V{0, .50, -1.66}, 8), {.96, .055, .24}, .04), 40);
    return h;
}
