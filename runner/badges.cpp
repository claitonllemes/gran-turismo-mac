#include "badges.hpp"

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstdlib>
#include <numbers>
#include <string>
#include <vector>

namespace menu::badges {

namespace {

// The value of `name` in a tag; empty when it has none.
std::string_view attribute(std::string_view tag, std::string_view name) {
    const std::string start = " " + std::string(name) + "=\"";
    const std::size_t at = tag.find(start);
    if (at == tag.npos) return {};
    tag.remove_prefix(at + start.size());
    return tag.substr(0, tag.find('"'));
}

// The next `<name ...>` from `rest`, which moves past it.
std::string_view tag(std::string_view &rest, std::string_view name) {
    const std::size_t at = rest.find("<" + std::string(name) + " ");
    if (at == rest.npos) return rest = {};
    const std::size_t end = rest.find('>', at);
    const std::string_view found = rest.substr(at, end - at);
    rest.remove_prefix(std::min(end, rest.size()));
    return found;
}

// "#EDEDED" or "#000".
std::array<CGFloat, 3> color(std::string_view text) {
    std::array<CGFloat, 3> out{};
    const bool brief = text.size() == 4;
    for (std::size_t i = 0; i < 3 && text.size() >= (brief ? 4u : 7u); ++i) {
        const std::string digits = brief ? std::string(2, text[1 + i]) : std::string(text.substr(1 + 2 * i, 2));
        out[i] = static_cast<CGFloat>(std::strtol(digits.c_str(), nullptr, 16)) / 255.0;
    }
    return out;
}

double number(std::string_view text) { return std::strtod(std::string(text).c_str(), nullptr); }

// Absolute M, L, C and z. The text ends at the attribute's quote, where strtod stops.
CGMutablePathRef path(std::string_view d) {
    CGMutablePathRef out = CGPathCreateMutable();
    const char *at = d.data(), *const end = at + d.size();
    char command = 0;
    while (at < end) {
        if (*at == ' ' || *at == ',') {
            ++at;
            continue;
        }
        if (std::isalpha(static_cast<unsigned char>(*at))) {
            command = *at++;
            if (command == 'z') CGPathCloseSubpath(out);
            continue;
        }
        double v[6] = {};
        const int count = command == 'C' ? 6 : command == 'M' || command == 'L' ? 2 : 0;
        if (!count) break;
        for (int i = 0; i < count; ++i) {
            while (at < end && (*at == ' ' || *at == ',')) ++at;
            char *stop = nullptr;
            v[i] = std::strtod(at, &stop);
            if (stop == at) return out;
            at = stop;
        }
        if (command == 'M') CGPathMoveToPoint(out, nullptr, v[0], v[1]);
        else if (command == 'L') CGPathAddLineToPoint(out, nullptr, v[0], v[1]);
        else CGPathAddCurveToPoint(out, nullptr, v[0], v[1], v[2], v[3], v[4], v[5]);
        if (command == 'M') command = 'L';
    }
    return out;
}

// The file, drawn with the context's units as its 256.
void paint(CGContextRef ctx, std::string_view svg, bool earned) {
    std::string_view rest = svg;
    const std::string_view line = tag(rest, "linearGradient");
    std::vector<CGFloat> colors, offsets;
    std::string_view stops = rest.substr(0, rest.find("</linearGradient>"));
    for (std::string_view stop; !(stop = tag(stops, "stop")).empty();) {
        const auto c = color(attribute(stop, "stop-color"));
        colors.insert(colors.end(), {c[0], c[1], c[2], 1.0});
        offsets.push_back(number(attribute(stop, "offset")));
    }
    rest = svg.substr(std::min(svg.find("</defs>"), svg.size()));
    const std::string_view plate = tag(rest, "path"), drawing = tag(rest, "path");
    if (plate.empty() || drawing.empty() || offsets.empty()) return;

    CGMutablePathRef shape = path(attribute(plate, "d")), object = path(attribute(drawing, "d"));
    const auto back = earned ? color(attribute(plate, "fill")) : color("#EDEDED");
    CGContextSetRGBFillColor(ctx, back[0], back[1], back[2], 1);
    CGContextAddPath(ctx, shape);
    CGContextFillPath(ctx);
    CGContextSaveGState(ctx);
    CGContextAddPath(ctx, shape);
    CGContextClip(ctx);
    CGContextAddPath(ctx, object);
    if (earned) {
        CGContextEOClip(ctx);
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGGradientRef gradient = CGGradientCreateWithColorComponents(space, colors.data(), offsets.data(), offsets.size());
        const CGPoint from = CGPointMake(number(attribute(line, "x1")), number(attribute(line, "y1"))),
                      to = CGPointMake(number(attribute(line, "x2")), number(attribute(line, "y2")));
        CGContextDrawLinearGradient(ctx, gradient, from, to, kCGGradientDrawsBeforeStartLocation | kCGGradientDrawsAfterEndLocation);
        CGGradientRelease(gradient);
        CGColorSpaceRelease(space);
    } else {
        const auto grey = color("#A9A9A9");
        CGContextSetRGBFillColor(ctx, grey[0], grey[1], grey[2], 1);
        CGContextEOFillPath(ctx);
    }
    CGContextRestoreGState(ctx);
    CGPathRelease(object);
    CGPathRelease(shape);
}

// A badge drawn once at its size on screen, top row first.
struct Kept {
    CGImageRef image = nullptr;
    int size = 0;
};

CGImageRef picture(const File &file, bool earned, int size) {
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef ctx = CGBitmapContextCreate(nullptr, static_cast<std::size_t>(size), static_cast<std::size_t>(size), 8, 0, space,
                                             static_cast<CGBitmapInfo>(kCGImageAlphaPremultipliedLast) | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    if (!ctx) return nullptr;
    CGContextTranslateCTM(ctx, 0, size);
    CGContextScaleCTM(ctx, size / 256.0, -size / 256.0);
    paint(ctx, file.svg, earned);
    CGImageRef image = CGBitmapContextCreateImage(ctx);
    CGContextRelease(ctx);
    return image;
}

}

void draw(CGContextRef ctx, std::string_view id, bool earned, double x, double y, double size, bool keep) {
    const File *const end = kFiles + kFileCount, *const file = std::find_if(kFiles, end, [&](const File &f) { return f.id == id; });
    if (file == end) return;
    CGContextSaveGState(ctx);
    if (!keep) {
        CGContextTranslateCTM(ctx, x, y);
        CGContextScaleCTM(ctx, size / 256.0, size / 256.0);
        paint(ctx, file->svg, earned);
    } else {
        static std::vector<Kept> kept(2 * kFileCount);
        Kept &k = kept[static_cast<std::size_t>(file - kFiles) * 2 + earned];
        const int pixels = std::max(1, static_cast<int>(std::lround(size)));
        if (k.size != pixels) {
            CGImageRelease(k.image);
            k = {picture(*file, earned, pixels), pixels};
        }
        // Whole pixels, so the picture is copied and not resampled; the context's y goes down and an image's goes up.
        CGContextTranslateCTM(ctx, std::round(x), std::round(y) + pixels);
        CGContextScaleCTM(ctx, 1, -1);
        if (k.image) CGContextDrawImage(ctx, CGRectMake(0, 0, pixels, pixels), k.image);
    }
    CGContextRestoreGState(ctx);
}

CGPathRef bar(double x, double y, double w, double h) {
    constexpr double kPower = 2.0 / 4.6;
    constexpr int kSteps = 48;  // in a quarter
    CGMutablePathRef out = CGPathCreateMutable();
    const double r = h / 2, straight = std::max(0.0, w / 2 - r);
    for (int i = 0; i < 4 * kSteps; ++i) {
        // Even steps of the curve's own angle leave its flat sides long and its corners fine.
        const double angle = std::numbers::pi * i / (2.0 * kSteps), c = std::cos(angle), s = std::sin(angle);
        const double px = std::copysign(std::pow(std::abs(c), kPower), c) * r, py = std::copysign(std::pow(std::abs(s), kPower), s) * r;
        const bool right = i < kSteps || i >= 3 * kSteps;
        const double cx = x + w / 2 + (right ? straight : -straight) + px, cy = y + r + py;
        if (i == 0) CGPathMoveToPoint(out, nullptr, cx, cy);
        else CGPathAddLineToPoint(out, nullptr, cx, cy);
    }
    CGPathCloseSubpath(out);
    return out;
}

}
