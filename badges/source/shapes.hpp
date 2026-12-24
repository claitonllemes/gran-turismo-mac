// The solids and small helpers every badge is modelled with: vectors, distances to shapes, noise, digits.
#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <map>
#include <string>
#include <thread>
#include <vector>
using std::max, std::min, std::abs;
struct V {
    double x, y, z;
};
V operator+(V a, V b) { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
V operator-(V a, V b) { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
V operator*(V a, double s) { return {a.x * s, a.y * s, a.z * s}; }
double dot(V a, V b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
double len(V a) { return std::sqrt(dot(a, a)); }
V norm(V a) { return a * (1 / len(a)); }
double len2(double x, double y) { return std::hypot(x, y); }
V rx(V p, double d) {
    double t = d * M_PI / 180, c = cos(t), s = sin(t);
    return {p.x, c * p.y - s * p.z, s * p.y + c * p.z};
}
V ry(V p, double d) {
    double t = d * M_PI / 180, c = cos(t), s = sin(t);
    return {c * p.x + s * p.z, p.y, -s * p.x + c * p.z};
}
V rz(V p, double d) {
    double t = d * M_PI / 180, c = cos(t), s = sin(t);
    return {c * p.x - s * p.y, s * p.x + c * p.y, p.z};
}
double smin(double a, double b, double k) {
    double h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k / 4;
}
double smax(double a, double b, double k) { return -smin(-a, -b, k); }
double box2(double x, double y, double hx, double hy, double r = 0) {
    double a = abs(x) - hx + r, b = abs(y) - hy + r;
    return len2(max(a, 0.0), max(b, 0.0)) + min(max(a, b), 0.0) - r;
}
double box3(V p, V h, double r) {
    V q{abs(p.x) - h.x + r, abs(p.y) - h.y + r, abs(p.z) - h.z + r};
    return len({max(q.x, 0.0), max(q.y, 0.0), max(q.z, 0.0)}) + min(max(q.x, max(q.y, q.z)), 0.0) - r;
}
double ell(V p, V r) {
    double a = len({p.x / r.x, p.y / r.y, p.z / r.z}), b = len({p.x / r.x / r.x, p.y / r.y / r.y, p.z / r.z / r.z});
    return b < 1e-9 ? -min(r.x, min(r.y, r.z)) : a * (a - 1) / b;
}
double h2(int x, int y) {
    unsigned n = x * 374761393u + y * 668265263u;
    n = (n ^ (n >> 13)) * 1274126177u;
    return ((n ^ (n >> 16)) & 0xffff) / 65535.0;
}
double noise(double x, double y) {
    int i = floor(x), j = floor(y);
    double u = x - i, v = y - j;
    u = u * u * (3 - 2 * u), v = v * v * (3 - 2 * v);
    return (h2(i, j) * (1 - u) + h2(i + 1, j) * u) * (1 - v) + (h2(i, j + 1) * (1 - u) + h2(i + 1, j + 1) * u) * v;
}
struct Hit {
    double d;
    int id;
};  // id < 0: always empty (the dark inside of a thing)
double cap(V p, V a, V b, double r) {
    V pa = p - a, ba = b - a;
    double h = std::clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return len(pa - ba * h) - r;
}
double cyl(double a, double b, double c, double r, double hh, double e = 0) { return box2(len2(a, b), c, r, hh, e); }  // axis along c
double seg(double x, double y, double ax, double ay, double bx, double by) {
    double vx = bx - ax, vy = by - ay, h = std::clamp(((x - ax) * vx + (y - ay) * vy) / (vx * vx + vy * vy), 0.0, 1.0);
    return len2(x - ax - vx * h, y - ay - vy * h);
}
double dig0(double x, double y) { return abs(box2(x, y, .10, .19, .10)); }
double dig3(double x, double y) {
    return min(min(min(seg(x, y, -.10, .19, .09, .19), seg(x, y, .09, .19, -.01, .05)), abs(len2(x + .005, y + .07) - .115) + (x < 0 && y > -.10 ? .2 : 0)), 9.0);
}
double dig1(double x, double y) { return min(seg(x, y, .02, .19, .02, -.19), seg(x, y, .02, .19, -.07, .11)); }
double dig8(double x, double y) { return min(abs(len2(x, y - .10) - .085), abs(len2(x, y + .085) - .105)); }
double dig9(double x, double y) { return min(abs(len2(x, y - .09) - .10), min(seg(x, y, .10, .09, .09, -.05), seg(x, y, .09, -.05, .0, -.19))); }
double dig4(double x, double y) { return min(min(seg(x, y, .04, .19, -.11, -.07), seg(x, y, -.11, -.07, .12, -.07)), seg(x, y, .05, .03, .05, -.19)); }
double digit(int d, double x, double y) { return d == 0 ? dig0(x, y) : d == 1 ? dig1(x, y) : d == 3 ? dig3(x, y) : d == 4 ? dig4(x, y) : d == 8 ? dig8(x, y) : dig9(x, y); }
// A smooth line through points, for outlines drawn from the side.
template <size_t N>
double curve(const double (&P)[N][2], double x) {
    if (x <= P[0][0]) return P[0][1];
    if (x >= P[N - 1][0]) return P[N - 1][1];
    size_t i = 0;
    while (x > P[i + 1][0]) i++;
    auto m = [&](size_t k) { return k == 0 || k == N - 1 ? 0.0 : (P[k + 1][1] - P[k - 1][1]) / (P[k + 1][0] - P[k - 1][0]); };
    double h = P[i + 1][0] - P[i][0], t = (x - P[i][0]) / h, a = t * t, b = a * t;
    return (2 * b - 3 * a + 1) * P[i][1] + (b - 2 * a + t) * h * m(i) + (3 * a - 2 * b) * P[i + 1][1] + (b - a) * h * m(i + 1);
}
// Joins a part to the object: the nearest one wins. A gap is cut wherever one id passes in front of another.
void add(Hit &h, double d, int id) {
    if (d < h.d) h = {d, id};
}
