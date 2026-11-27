#include "menu_draw.hpp"

#include <CoreGraphics/CoreGraphics.h>
#include <CoreText/CoreText.h>

#include <algorithm>
#include <cstring>

namespace menu::draw {

namespace {

// Outfit, the launcher's font (SIL Open Font License 1.1, launcher/assets/fonts/OFL.txt), embedded so the menu does not depend on the
// player's fonts. One file per weight the menu draws.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wc23-extensions"
const unsigned char kOutfitRegular[] = {
#embed "../launcher/assets/fonts/Outfit-Regular.ttf"
};
const unsigned char kOutfitMedium[] = {
#embed "../launcher/assets/fonts/Outfit-Medium.ttf"
};
const unsigned char kOutfitSemiBold[] = {
#embed "../launcher/assets/fonts/Outfit-SemiBold.ttf"
};
#pragma clang diagnostic pop

enum Weight { kRegular, kMedium, kSemiBold, kWeights };

// Loaded once; a face that does not load falls back to the system font.
struct Faces {
    CGFontRef face[kWeights] = {};
    Faces() {
        const unsigned char *data[kWeights] = {kOutfitRegular, kOutfitMedium, kOutfitSemiBold};
        const std::size_t size[kWeights] = {sizeof kOutfitRegular, sizeof kOutfitMedium, sizeof kOutfitSemiBold};
        for (int i = 0; i < kWeights; ++i) {
            CGDataProviderRef provider = CGDataProviderCreateWithData(nullptr, data[i], size[i], nullptr);
            face[i] = CGFontCreateWithDataProvider(provider);
            CGDataProviderRelease(provider);
        }
    }
};

CTFontRef font(Weight weight, double size) {
    static const Faces faces;
    if (CGFontRef face = faces.face[weight]) return CTFontCreateWithGraphicsFont(face, size, nullptr, nullptr);
    return CTFontCreateUIFontForLanguage(weight == kRegular ? kCTFontUIFontSystem : kCTFontUIFontEmphasizedSystem, size, nullptr);
}

struct Rgba {
    double r, g, b, a;
};

constexpr Rgba hex(std::uint32_t c, double a = 1.0) { return {((c >> 16) & 255) / 255.0, ((c >> 8) & 255) / 255.0, (c & 255) / 255.0, a}; }
constexpr Rgba with_alpha(Rgba c, double a) { return {c.r, c.g, c.b, a}; }

// The launcher's studio palette (launcher/src/theme.rs).
constexpr Rgba kPanel = hex(0xffffff), kPanel2 = hex(0xf2f2f2), kLine = hex(0xe4e4e4), kInk = hex(0x161616), kMuted = hex(0x7c7c7c),
               kAccent = hex(0xd52b1e), kAccentOnInk = hex(0xff6b5f), kWhite = hex(0xffffff), kSwitchOff = hex(0xd6d6d6);
// The notice banners: background, border and the dot's colour for ok, warn, error, info.
constexpr Rgba kNotes[4][3] = {
    {hex(0xeef7f1), hex(0xc4e3d1), hex(0x00c853)},
    {hex(0xfbf4e6), hex(0xead5a6), hex(0xff9100)},
    {hex(0xfcecec), hex(0xefc0c0), hex(0xc93030)},
    {hex(0xedf2fb), hex(0xc3d3ef), hex(0x2f63c0)},
};

void fill(CGContextRef ctx, Rgba c) { CGContextSetRGBFillColor(ctx, c.r, c.g, c.b, c.a); }

void round_rect(CGContextRef ctx, double x, double y, double w, double h, double radius, Rgba c) {
    radius = std::min({radius, w / 2, h / 2});
    CGPathRef path = CGPathCreateWithRoundedRect(CGRectMake(x, y, w, h), radius, radius, nullptr);
    fill(ctx, c);
    CGContextAddPath(ctx, path);
    CGContextFillPath(ctx);
    CGPathRelease(path);
}

void round_frame(CGContextRef ctx, double x, double y, double w, double h, double radius, double width, Rgba c) {
    const double half = width / 2;
    radius = std::min({radius, w / 2 - half, h / 2 - half});
    CGPathRef path = CGPathCreateWithRoundedRect(CGRectMake(x + half, y + half, w - width, h - width), radius, radius, nullptr);
    CGContextSetRGBStrokeColor(ctx, c.r, c.g, c.b, c.a);
    CGContextSetLineWidth(ctx, width);
    CGContextAddPath(ctx, path);
    CGContextStrokePath(ctx);
    CGPathRelease(path);
}

// A line of text, measured before it is placed.
class Text {
public:
    Text(const std::string &text, Weight weight, double size, Rgba color, double kern = 0) {
        font_ = font(weight, size);
        CFStringRef string = CFStringCreateWithBytes(nullptr, reinterpret_cast<const UInt8 *>(text.data()), static_cast<CFIndex>(text.size()),
                                                     kCFStringEncodingUTF8, false);
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        const CGFloat components[4] = {color.r, color.g, color.b, color.a};
        CGColorRef cg_color = CGColorCreate(space, components);
        CFNumberRef kerning = CFNumberCreate(nullptr, kCFNumberDoubleType, &kern);
        const void *keys[] = {kCTFontAttributeName, kCTForegroundColorAttributeName, kCTKernAttributeName};
        const void *values[] = {font_, cg_color, kerning};
        CFDictionaryRef attributes =
            CFDictionaryCreate(nullptr, keys, values, kern != 0 ? 3 : 2, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
        CFAttributedStringRef attributed = CFAttributedStringCreate(nullptr, string ? string : CFSTR(""), attributes);
        line_ = CTLineCreateWithAttributedString(attributed);
        width_ = CTLineGetTypographicBounds(line_, nullptr, nullptr, nullptr);
        if (kern != 0 && !text.empty()) width_ -= kern;  // no spacing after the last letter
        CFRelease(attributed);
        CFRelease(attributes);
        CFRelease(kerning);
        CGColorRelease(cg_color);
        CGColorSpaceRelease(space);
        if (string) CFRelease(string);
    }
    ~Text() {
        CFRelease(line_);
        CFRelease(font_);
    }
    Text(const Text &) = delete;
    Text &operator=(const Text &) = delete;

    double width() const { return width_; }

    // Draws the line with its capitals centred on `middle`.
    void draw(CGContextRef ctx, double x, double middle) const {
        CGContextSetTextPosition(ctx, x, middle + CTFontGetCapHeight(font_) / 2);
        CTLineDraw(line_, ctx);
    }

private:
    CTFontRef font_ = nullptr;
    CTLineRef line_ = nullptr;
    double width_ = 0;
};

// A chevron for a stepper, pointing left or right.
void chevron(CGContextRef ctx, double x, double middle, double size, bool right, double width, Rgba c) {
    const double reach = size * 0.5, depth = size * 0.3;
    CGContextSetRGBStrokeColor(ctx, c.r, c.g, c.b, c.a);
    CGContextSetLineWidth(ctx, width);
    CGContextSetLineCap(ctx, kCGLineCapRound);
    CGContextSetLineJoin(ctx, kCGLineJoinRound);
    const double tip = right ? x + depth : x - depth, back = x;
    CGContextMoveToPoint(ctx, back, middle - reach);
    CGContextAddLineToPoint(ctx, tip, middle);
    CGContextAddLineToPoint(ctx, back, middle + reach);
    CGContextStrokePath(ctx);
}

// A notice in the launcher's banner colours: a dot of the tone and the text, centred on `centre`.
void note(CGContextRef ctx, double u, double centre, double y, double h, const std::string &text, Tone tone, double size) {
    const Rgba *colors = kNotes[static_cast<int>(tone)];
    const Text line(text, kMedium, size, kInk);
    const double dot = 7 * u, pad = h * 0.55, w = pad + dot + 8 * u + line.width() + pad, x = centre - w / 2;
    round_rect(ctx, x, y, w, h, h / 2, colors[0]);
    round_frame(ctx, x, y, w, h, h / 2, std::max(1.0, u), colors[1]);
    fill(ctx, colors[2]);
    CGContextFillEllipseInRect(ctx, CGRectMake(x + pad, y + (h - dot) / 2, dot, dot));
    line.draw(ctx, x + pad + dot + 8 * u, y + h / 2);
}

// The panel's measures, in units of a 600-line picture.
constexpr double kPanelW = 560, kPadX = 28, kTop = 22, kTitleH = 32, kAfterTitle = 6, kSectionH = 24, kRowH = 30, kButtonsGap = 16, kButtonH = 40,
                 kHintsGap = 12, kHintsH = 26, kBottom = 18;

void panel(CGContextRef ctx, const View &view, double width, double height, double u) {
    int sections = 0;
    for (const Row &row : view.rows) sections += !row.section.empty();
    const double ph = (kTop + kTitleH + kAfterTitle + sections * kSectionH + static_cast<double>(view.rows.size()) * kRowH + kButtonsGap + kButtonH +
                       kHintsGap + kHintsH + kBottom) *
                      u;
    const double pw = std::min(kPanelW * u, width - 32 * u), px = (width - pw) / 2, py = std::max(0.0, (height - ph) / 2);
    const double left = px + kPadX * u, right = px + pw - kPadX * u;

    // The game dims behind a white panel with a soft shadow. The shadow's offset is in the unflipped space: negative goes down.
    fill(ctx, hex(0x000000, 0.55));
    CGContextFillRect(ctx, CGRectMake(0, 0, width, height));
    CGContextSaveGState(ctx);
    const CGFloat shadow[4] = {0, 0, 0, 0.35};
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGColorRef shadow_color = CGColorCreate(space, shadow);
    CGContextSetShadowWithColor(ctx, CGSizeMake(0, -10 * u), 36 * u, shadow_color);
    round_rect(ctx, px, py, pw, ph, 20 * u, kPanel);
    CGContextRestoreGState(ctx);
    CGColorRelease(shadow_color);
    CGColorSpaceRelease(space);

    double y = py + kTop * u;
    Text(view.title, kSemiBold, 26 * u, kInk).draw(ctx, left, y + kTitleH * u / 2);
    if (!view.brand.empty()) {
        const Text brand(view.brand, kSemiBold, 11 * u, kMuted, 1.2 * u);
        brand.draw(ctx, right - brand.width(), y + kTitleH * u / 2);
    }
    y += (kTitleH + kAfterTitle) * u;

    const double row_x = px + 16 * u, row_w = pw - 32 * u, inset = 12 * u;
    for (std::size_t i = 0; i < view.rows.size(); ++i) {
        const Row &row = view.rows[i];
        if (!row.section.empty()) {
            Text(row.section, kSemiBold, 11 * u, kMuted, 0.9 * u).draw(ctx, left, y + kSectionH * u - 8 * u);
            y += kSectionH * u;
        }
        const bool selected = static_cast<int>(i) == view.selected;
        const double h = kRowH * u - 2 * u, middle = y + h / 2;
        if (selected) round_rect(ctx, row_x, y, row_w, h, 9 * u, kInk);
        const Rgba text = selected ? (row.disabled ? with_alpha(kWhite, 0.5) : kWhite) : (row.disabled ? kMuted : kInk);
        const Rgba soft = selected ? with_alpha(kWhite, 0.6) : kMuted;
        Text(row.label, kRegular, 15 * u, text).draw(ctx, row_x + inset, middle);

        const double end = row_x + row_w - inset;
        double start = end;  // where the control begins, for the note before it
        switch (row.control) {
        case Control::stepper: {
            // < value >: the value centred in a fixed box, so the chevrons line up from row to row.
            const double box = 72 * u, arrow = 9 * u, gap = 6 * u;
            const double box_x = end - arrow * 0.3 - gap - box;
            const Text value(row.value, kMedium, 15 * u, text);
            value.draw(ctx, box_x + (box - value.width()) / 2, middle);
            const Rgba arrows = row.disabled ? soft : (selected ? with_alpha(kWhite, 0.75) : kMuted);
            chevron(ctx, box_x - gap, middle, arrow, false, 1.6 * u, arrows);
            chevron(ctx, end - arrow * 0.3, middle, arrow, true, 1.6 * u, arrows);
            start = box_x - gap - arrow * 0.3;
            break;
        }
        case Control::toggle: {
            const double sw = 36 * u, sh = 20 * u, knob = sh - 4 * u, sx = end - sw, sy = middle - sh / 2;
            const Rgba track = selected ? (row.on ? kWhite : with_alpha(kWhite, 0.28)) : (row.on ? kInk : kSwitchOff);
            const Rgba dot = selected && row.on ? kInk : kWhite;
            round_rect(ctx, sx, sy, sw, sh, sh / 2, row.disabled ? with_alpha(track, track.a * 0.5) : track);
            fill(ctx, dot);
            CGContextFillEllipseInRect(ctx, CGRectMake(row.on ? sx + sw - 2 * u - knob : sx + 2 * u, sy + 2 * u, knob, knob));
            start = sx;
            break;
        }
        case Control::text:
        case Control::accent: {
            const Rgba color = row.control == Control::accent && !row.disabled ? (selected ? kAccentOnInk : kAccent) : (selected ? text : kMuted);
            const Text value(row.value, kMedium, 15 * u, color);
            value.draw(ctx, end - value.width(), middle);
            start = end - value.width();
            break;
        }
        case Control::none: break;
        }
        if (!row.note.empty()) {
            const Text note_text(row.note, kRegular, 13 * u, soft);
            note_text.draw(ctx, start - 16 * u - note_text.width(), middle);
        }
        y += kRowH * u;
    }

    // Resume and Back to the launcher: pills, the chosen one in ink.
    y += (kButtonsGap - 2) * u;
    const double gap = 10 * u, bw = (right - left - gap) / 2, bh = kButtonH * u;
    for (int b = 0; b < 2; ++b) {
        const bool selected = view.selected == static_cast<int>(view.rows.size()) + b;
        const double bx = left + b * (bw + gap);
        round_rect(ctx, bx, y, bw, bh, bh / 2, selected ? kInk : kPanel2);
        const Text label(view.buttons[b], selected ? kSemiBold : kMedium, 15 * u, selected ? kWhite : kInk);
        label.draw(ctx, bx + (bw - label.width()) / 2, y + bh / 2);
    }
    y += bh + kHintsGap * u;

    // The keys along the bottom, or what a save or load just reported.
    const double hint_middle = y + kHintsH * u / 2;
    if (!view.toast.empty()) {
        note(ctx, u, px + pw / 2, y, kHintsH * u, view.toast, view.tone, 13 * u);
        return;
    }
    double total = 0;
    const double cap_pad = 6 * u, cap_h = 18 * u, after_cap = 6 * u, between = 18 * u;
    for (const auto &[key, action] : view.hints)
        total += Text(key, kMedium, 11 * u, kInk).width() + 2 * cap_pad + after_cap + Text(action, kRegular, 12 * u, kMuted).width() + between;
    double x = px + (pw - (total - between)) / 2;
    for (const auto &[key, action] : view.hints) {
        const Text cap(key, kMedium, 11 * u, kInk), what(action, kRegular, 12 * u, kMuted);
        const double cw = cap.width() + 2 * cap_pad;
        round_rect(ctx, x, hint_middle - cap_h / 2, cw, cap_h, 5 * u, kPanel2);
        round_frame(ctx, x, hint_middle - cap_h / 2, cw, cap_h, 5 * u, std::max(1.0, u), kLine);
        cap.draw(ctx, x + cap_pad, hint_middle);
        x += cw + after_cap;
        what.draw(ctx, x, hint_middle);
        x += what.width() + between;
    }
}

}

void render(const View &view, int width, int height, std::uint32_t *rgba) {
    std::memset(rgba, 0, static_cast<std::size_t>(width) * height * 4);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    // Bytes R, G, B, A in memory: R lands in the low byte of each 32-bit pixel.
    CGContextRef ctx = CGBitmapContextCreate(rgba, static_cast<std::size_t>(width), static_cast<std::size_t>(height), 8,
                                             static_cast<std::size_t>(width) * 4, space,
                                             static_cast<CGBitmapInfo>(kCGImageAlphaPremultipliedLast) | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    if (!ctx) return;
    // Top-left origin, y down, like the rest of the runner; the text matrix turns the glyphs back upright.
    CGContextTranslateCTM(ctx, 0, height);
    CGContextScaleCTM(ctx, 1, -1);
    CGContextSetTextMatrix(ctx, CGAffineTransformMakeScale(1, -1));
    CGContextSetShouldSmoothFonts(ctx, false);

    const double u = height / 600.0;
    if (view.panel) panel(ctx, view, width, height, u);
    else if (!view.toast.empty()) {
        const double h = 40 * u;
        CGContextSaveGState(ctx);
        const CGFloat shadow[4] = {0, 0, 0, 0.3};
        CGColorSpaceRef shadow_space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGColorRef shadow_color = CGColorCreate(shadow_space, shadow);
        CGContextSetShadowWithColor(ctx, CGSizeMake(0, -4 * u), 18 * u, shadow_color);
        // One layer, so the shadow falls from the whole banner and not from each piece of it.
        CGContextBeginTransparencyLayer(ctx, nullptr);
        note(ctx, u, width / 2.0, height - 32 * u - h, h, view.toast, view.tone, 15 * u);
        CGContextEndTransparencyLayer(ctx);
        CGContextRestoreGState(ctx);
        CGColorRelease(shadow_color);
        CGColorSpaceRelease(shadow_space);
    }
    CGContextRelease(ctx);

    // CoreGraphics leaves premultiplied colour; the overlay mixes straight colour over the game.
    auto *bytes = reinterpret_cast<std::uint8_t *>(rgba);
    for (std::size_t i = 0, n = static_cast<std::size_t>(width) * height; i < n; ++i, bytes += 4) {
        const unsigned a = bytes[3];
        if (a == 0 || a == 255) continue;
        for (int c = 0; c < 3; ++c) bytes[c] = static_cast<std::uint8_t>(std::min(255u, (bytes[c] * 255u + a / 2) / a));
    }
}

}
