// Software renderer of the in-game menu (implementation of menu_draw.hpp): draws the panel, option rows, notices and key hints
// into an RGBA buffer with CoreGraphics and CoreText, using the embedded Outfit font. render() is the entry point.

#include "menu_draw.hpp"

#include "badges.hpp"

#include <CoreGraphics/CoreGraphics.h>
#include <CoreText/CoreText.h>

#include <algorithm>
#include <cmath>
#include <cstring>
#include <vector>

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
constexpr Rgba kBackdrop = hex(0xf1f1f1), kPanel = hex(0xffffff), kLine = hex(0xe4e4e4), kInk = hex(0x161616), kMuted = hex(0x7c7c7c), kAccent = hex(0xd52b1e),
               kAccentOnInk = hex(0xff6b5f), kWhite = hex(0xffffff), kSwitchOff = hex(0xd6d6d6);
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
        CFStringRef string = CFStringCreateWithBytes(nullptr, reinterpret_cast<const UInt8 *>(text.data()), static_cast<CFIndex>(text.size()), kCFStringEncodingUTF8, false);
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        const CGFloat components[4] = {color.r, color.g, color.b, color.a};
        CGColorRef cg_color = CGColorCreate(space, components);
        CFNumberRef kerning = CFNumberCreate(nullptr, kCFNumberDoubleType, &kern);
        const void *keys[] = {kCTFontAttributeName, kCTForegroundColorAttributeName, kCTKernAttributeName};
        const void *values[] = {font_, cg_color, kerning};
        CFDictionaryRef attributes = CFDictionaryCreate(nullptr, keys, values, kern != 0 ? 3 : 2, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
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

// A chevron pointing up or down: more rows above or below the card.
void chevron_up(CGContextRef ctx, double x, double middle, double size, bool up, double width, Rgba c) {
    const double reach = size * 0.5, depth = size * 0.3;
    CGContextSetRGBStrokeColor(ctx, c.r, c.g, c.b, c.a);
    CGContextSetLineWidth(ctx, width);
    CGContextSetLineCap(ctx, kCGLineCapRound);
    CGContextSetLineJoin(ctx, kCGLineJoinRound);
    const double tip = up ? middle - depth : middle + depth;
    CGContextMoveToPoint(ctx, x - reach, middle);
    CGContextAddLineToPoint(ctx, x, tip);
    CGContextAddLineToPoint(ctx, x + reach, middle);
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

// Up to `max_lines` lines of `text` broken to fit `width`, the last one cut with an ellipsis when the text runs longer.
std::vector<CTLineRef> wrap(const std::string &text, Weight weight, double size, Rgba color, double width, int max_lines) {
    std::vector<CTLineRef> lines;
    if (text.empty()) return lines;
    CTFontRef face = font(weight, size);
    CFStringRef string = CFStringCreateWithBytes(nullptr, reinterpret_cast<const UInt8 *>(text.data()), static_cast<CFIndex>(text.size()), kCFStringEncodingUTF8, false);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    const CGFloat components[4] = {color.r, color.g, color.b, color.a};
    CGColorRef cg_color = CGColorCreate(space, components);
    const void *keys[] = {kCTFontAttributeName, kCTForegroundColorAttributeName};
    const void *values[] = {face, cg_color};
    CFDictionaryRef attributes = CFDictionaryCreate(nullptr, keys, values, 2, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFAttributedStringRef attributed = CFAttributedStringCreate(nullptr, string ? string : CFSTR(""), attributes);
    CTTypesetterRef typesetter = CTTypesetterCreateWithAttributedString(attributed);
    const CFIndex length = CFAttributedStringGetLength(attributed);
    for (CFIndex at = 0; at < length && static_cast<int>(lines.size()) < max_lines;) {
        const bool last = static_cast<int>(lines.size()) == max_lines - 1;
        const CFIndex count = last ? length - at : CTTypesetterSuggestLineBreak(typesetter, at, width);
        CTLineRef line = CTTypesetterCreateLine(typesetter, CFRangeMake(at, std::max<CFIndex>(1, count)));
        if (last && CTLineGetTypographicBounds(line, nullptr, nullptr, nullptr) > width) {
            CFAttributedStringRef dots = CFAttributedStringCreate(nullptr, CFSTR("…"), attributes);
            CTLineRef ellipsis = CTLineCreateWithAttributedString(dots);
            CTLineRef cut = CTLineCreateTruncatedLine(line, width, kCTLineTruncationEnd, ellipsis);
            CFRelease(ellipsis);
            CFRelease(dots);
            if (cut) CFRelease(line), line = cut;
        }
        lines.push_back(line);
        at += std::max<CFIndex>(1, count);
    }
    CFRelease(typesetter);
    CFRelease(attributed);
    CFRelease(attributes);
    CGColorRelease(cg_color);
    CGColorSpaceRelease(space);
    if (string) CFRelease(string);
    CFRelease(face);
    return lines;
}

// Key caps and what they do, centred on `centre`.
void keys(CGContextRef ctx, double u, double centre, double middle, const std::vector<std::pair<std::string, std::string>> &list) {
    const double cap_pad = 6 * u, cap_h = 18 * u, after_cap = 6 * u, between = 18 * u;
    double total = 0;
    for (const auto &[key, action] : list) total += Text(key, kMedium, 11 * u, kInk).width() + 2 * cap_pad + after_cap + Text(action, kRegular, 12 * u, kMuted).width() + between;
    double x = centre - (total - between) / 2;
    for (const auto &[key, action] : list) {
        const Text cap(key, kMedium, 11 * u, kInk), what(action, kRegular, 12 * u, kMuted);
        const double cw = cap.width() + 2 * cap_pad;
        round_rect(ctx, x, middle - cap_h / 2, cw, cap_h, 5 * u, kPanel);
        round_frame(ctx, x, middle - cap_h / 2, cw, cap_h, 5 * u, std::max(1.0, u), kLine);
        cap.draw(ctx, x + cap_pad, middle);
        x += cw + after_cap;
        what.draw(ctx, x, middle);
        x += what.width() + between;
    }
}

// One option row: the label on the left, its control on the right; the chosen one on a near-black pill.
void option(CGContextRef ctx, double u, const Row &row, bool selected, double x, double y, double w, double h) {
    const double inset = 12 * u, middle = y + h / 2;
    if (selected) round_rect(ctx, x, y, w, h, 9 * u, kInk);
    const Rgba text = selected ? (row.disabled ? with_alpha(kWhite, 0.5) : kWhite) : (row.disabled ? kMuted : kInk);
    const Rgba soft = selected ? with_alpha(kWhite, 0.6) : kMuted;
    Text(row.label, kRegular, 15 * u, text).draw(ctx, x + inset, middle);

    const double end = x + w - inset;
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
}

// The notice of an achievement (#377): a white bar that ends at `right`, with the badge's curve at its ends.
void earned_bar(CGContextRef ctx, double u, double right, double y, const Earned &earned) {
    const double h = 66 * u, side = 48 * u, inset = (h - side) / 2, gap = 14 * u;
    const Text name(earned.name, kSemiBold, 20 * u, kInk), detail(earned.detail, kRegular, 13 * u, kMuted);
    const double w = inset + side + gap + std::max(name.width(), detail.width()) + 26 * u, x = right - w;
    CGPathRef shape = badges::bar(x, y, w, h);
    fill(ctx, kPanel);
    CGContextAddPath(ctx, shape);
    CGContextFillPath(ctx);
    CGPathRelease(shape);
    badges::draw(ctx, earned.badge, true, x + inset, y + inset, side, false);
    name.draw(ctx, x + inset + side + gap, y + h * 0.37);
    detail.draw(ctx, x + inset + side + gap, y + h * 0.70);
}

// The badges' grid, inside the given space; the chosen one has a ring.
void badge_grid(CGContextRef ctx, double u, const View &view, double x, double y, double w, double h) {
    const int count = static_cast<int>(view.badges.size()), columns = badge_columns(count), rows = (count + columns - 1) / columns;
    const double across = w / columns, down = h / rows, size = std::floor(std::min(across, down) - 9 * u), ring = 3.5 * u;
    for (int i = 0; i < count; ++i) {
        const double bx = std::round(x + (i % columns + 0.5) * across - size / 2), by = std::round(y + (i / columns + 0.5) * down - size / 2);
        if (i == view.badge) {
            CGPathRef around = badges::bar(bx - ring, by - ring, size + 2 * ring, size + 2 * ring);
            CGContextSetRGBStrokeColor(ctx, kAccent.r, kAccent.g, kAccent.b, 1);
            CGContextSetLineWidth(ctx, 2 * u);
            CGContextAddPath(ctx, around);
            CGContextStrokePath(ctx);
            CGPathRelease(around);
        }
        badges::draw(ctx, view.badges[static_cast<std::size_t>(i)].id, view.badges[static_cast<std::size_t>(i)].earned, bx, by, size, true);
    }
}

// The panel's measures, in units of a 600-line picture. The size is fixed, so switching sections does not move anything.
constexpr double kPanelW = 820, kPanelH = 500, kPad = 14, kInset = 10, kSidebarW = 204, kFooterH = 46, kItemH = 38, kItemGap = 4, kRowH = 34, kCardHeader = 62, kHintH = 66;

void panel(CGContextRef ctx, const View &view, double width, double height, double u) {
    const double pw = std::min(kPanelW * u, width - 40 * u), ph = std::min(kPanelH * u, height - 24 * u);
    const double px = (width - pw) / 2, py = (height - ph) / 2;

    // The game dims behind the launcher's grey window with a soft shadow. The shadow's offset is in the unflipped space: negative goes down.
    fill(ctx, hex(0x000000, 0.55));
    CGContextFillRect(ctx, CGRectMake(0, 0, width, height));
    CGContextSaveGState(ctx);
    const CGFloat shadow[4] = {0, 0, 0, 0.4};
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGColorRef shadow_color = CGColorCreate(space, shadow);
    CGContextSetShadowWithColor(ctx, CGSizeMake(0, -12 * u), 40 * u, shadow_color);
    round_rect(ctx, px, py, pw, ph, 22 * u, kBackdrop);
    CGContextRestoreGState(ctx);
    CGColorRelease(shadow_color);
    CGColorSpaceRelease(space);

    // The sidebar, as in the launcher: a white card with a thin edge holding the game's name, the title and the sections.
    const double sx = px + kInset * u, sy = py + kInset * u, sw = kSidebarW * u, sh = ph - 2 * kInset * u;
    round_rect(ctx, sx, sy, sw, sh, 16 * u, kPanel);
    round_frame(ctx, sx, sy, sw, sh, 16 * u, std::max(1.0, u), kLine);
    const double item_x = sx + 12 * u, item_w = sw - 24 * u, text_x = item_x + 12 * u;
    if (!view.brand.empty()) Text(view.brand, kSemiBold, 10.5 * u, kMuted, 1.1 * u).draw(ctx, text_x, sy + 28 * u);
    Text(view.title, kSemiBold, 26 * u, kInk).draw(ctx, text_x, sy + 56 * u);
    for (std::size_t i = 0; i < view.sections.size(); ++i) {
        const double iy = sy + 86 * u + static_cast<double>(i) * (kItemH + kItemGap) * u;
        const bool chosen = static_cast<int>(i) == view.section;
        if (chosen) round_rect(ctx, item_x, iy, item_w, kItemH * u, 9 * u, kInk);
        Text(view.sections[i], chosen ? kMedium : kRegular, 15 * u, chosen ? kWhite : kMuted).draw(ctx, text_x, iy + kItemH * u / 2);
    }

    // The chosen section's options, straight on the grey backdrop like the launcher's screens.
    const double cx = sx + sw + 14 * u, cy = py + kPad * u, cw = px + pw - kPad * u - cx, ch = ph - kPad * u - kFooterH * u;
    if (view.section >= 0 && view.section < static_cast<int>(view.sections.size())) Text(view.sections[view.section], kSemiBold, 20 * u, kInk).draw(ctx, cx + 12 * u, cy + 26 * u);
    if (!view.count.empty()) {
        const Text count_text(view.count, kMedium, 15 * u, kMuted);
        count_text.draw(ctx, cx + cw - 12 * u - count_text.width(), cy + 26 * u);
    }

    // The rows, scrolled so the chosen one stays in view when a section holds more than the space.
    const double rows_top = cy + kCardHeader * u - 8 * u, rows_h = ch - (kCardHeader - 8) * u - kHintH * u - 6 * u;
    const int count = static_cast<int>(view.rows.size()), visible = std::max(1, static_cast<int>(rows_h / (kRowH * u)));
    if (!view.badges.empty()) {
        // On a white card: the badges not earned are nearly the backdrop's grey.
        const double top = rows_top + count * kRowH * u + 6 * u, space = rows_top + rows_h - top;
        round_rect(ctx, cx, top, cw, space, 14 * u, kPanel);
        round_frame(ctx, cx, top, cw, space, 14 * u, std::max(1.0, u), kLine);
        badge_grid(ctx, u, view, cx + 10 * u, top + 5 * u, cw - 20 * u, space - 10 * u);
    }
    const int first = std::clamp(view.selected - visible + 1, 0, std::max(0, count - visible));
    for (int i = first; i < count && i < first + visible; ++i) option(ctx, u, view.rows[i], i == view.selected, cx, rows_top + (i - first) * kRowH * u, cw, kRowH * u - 2 * u);
    if (first > 0) chevron_up(ctx, cx + cw - 20 * u, cy + 26 * u, 9 * u, true, 1.6 * u, kMuted);
    if (first + visible < count) chevron_up(ctx, cx + cw - 20 * u, cy + 26 * u + (first > 0 ? 10 * u : 0), 9 * u, false, 1.6 * u, kMuted);

    // What the chosen option does.
    const double hint_y = cy + ch - kHintH * u;
    fill(ctx, kLine);
    CGContextFillRect(ctx, CGRectMake(cx + 12 * u, hint_y, cw - 24 * u, std::max(1.0, u)));
    double hint_line = hint_y + 26 * u;
    if (!view.hint_title.empty()) {
        const Text name(view.hint_title, kSemiBold, 15 * u, kInk), level(view.hint_level, kRegular, 13 * u, kMuted), side(view.hint_side, kRegular, 13 * u, kMuted);
        const double middle = hint_y + 17 * u;
        name.draw(ctx, cx + 12 * u, middle);
        level.draw(ctx, cx + 12 * u + name.width() + 10 * u, middle);
        side.draw(ctx, cx + cw - 12 * u - side.width(), middle);
        hint_line = hint_y + 42 * u;
    }
    const std::vector<CTLineRef> lines = wrap(view.hint, kRegular, 13 * u, kMuted, cw - 24 * u, 2);
    for (std::size_t i = 0; i < lines.size(); ++i) {
        CGContextSetTextPosition(ctx, cx + 12 * u, hint_line + static_cast<double>(i) * 19 * u);
        CTLineDraw(lines[i], ctx);
        CFRelease(lines[i]);
    }

    // The keys along the bottom, or what a save or load just reported.
    // Centred under the options, beside the sidebar.
    const double footer_middle = py + ph - kFooterH * u / 2, footer_centre = cx + cw / 2;
    if (!view.toast.empty()) note(ctx, u, footer_centre, footer_middle - 14 * u, 28 * u, view.toast, view.tone, 13 * u);
    else keys(ctx, u, footer_centre, footer_middle, view.keys);
}


// The wait card (#225): the launcher's white card with its thin edge on black, the game's name, the title, a paragraph, the time spent and a banner.
void notice_card(CGContextRef ctx, const View &view, double width, double height, double u) {
    const double cw = std::min(600 * u, width - 40 * u), ch = std::min(290 * u, height - 24 * u);
    const double cx = (width - cw) / 2, cy = (height - ch) / 2, pad = 34 * u;
    round_rect(ctx, cx, cy, cw, ch, 22 * u, kPanel);
    round_frame(ctx, cx, cy, cw, ch, 22 * u, std::max(1.0, u), kLine);
    if (!view.brand.empty()) Text(view.brand, kSemiBold, 10.5 * u, kMuted, 1.1 * u).draw(ctx, cx + pad, cy + 42 * u);
    Text(view.title, kSemiBold, 26 * u, kInk).draw(ctx, cx + pad, cy + 80 * u);
    const std::vector<CTLineRef> lines = wrap(view.body, kRegular, 15 * u, kInk, cw - 2 * pad, 5);
    for (std::size_t i = 0; i < lines.size(); ++i) {
        CGContextSetTextPosition(ctx, cx + pad, cy + 118 * u + static_cast<double>(i) * 22 * u);
        CTLineDraw(lines[i], ctx);
        CFRelease(lines[i]);
    }
    if (!view.detail.empty()) Text(view.detail, kMedium, 13 * u, kMuted).draw(ctx, cx + pad, cy + ch - 84 * u);
    fill(ctx, kLine);
    CGContextFillRect(ctx, CGRectMake(cx + pad, cy + ch - 66 * u, cw - 2 * pad, std::max(1.0, u)));
    if (!view.toast.empty()) note(ctx, u, cx + cw / 2, cy + ch - 52 * u, 28 * u, view.toast, view.tone, 13 * u);
}

}

int badge_columns(int count) {
    int columns = 9;
    while (columns * 5 < count) ++columns;
    return columns;
}

void render(const View &view, int width, int height, std::uint32_t *rgba) {
    std::memset(rgba, 0, static_cast<std::size_t>(width) * height * 4);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    // Bytes R, G, B, A in memory: R lands in the low byte of each 32-bit pixel.
    CGContextRef ctx = CGBitmapContextCreate(rgba, static_cast<std::size_t>(width), static_cast<std::size_t>(height), 8, static_cast<std::size_t>(width) * 4, space,
                                             static_cast<CGBitmapInfo>(kCGImageAlphaPremultipliedLast) | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    if (!ctx) return;
    // Top-left origin, y down, like the rest of the runner; the text matrix turns the glyphs back upright.
    CGContextTranslateCTM(ctx, 0, height);
    CGContextScaleCTM(ctx, 1, -1);
    CGContextSetTextMatrix(ctx, CGAffineTransformMakeScale(1, -1));
    CGContextSetShouldSmoothFonts(ctx, false);

    const double u = height / 600.0;
    int top = 0, bottom = height;  // the rows that may hold something: a message over the running game draws only a strip of the picture
    if (view.notice) {
        // Opaque black behind the card, so the picture is the same wherever it is drawn.
        fill(ctx, hex(0x000000));
        CGContextFillRect(ctx, CGRectMake(0, 0, width, height));
        notice_card(ctx, view, width, height, u);
    } else if (view.panel) panel(ctx, view, width, height, u);
    else if (!view.toast.empty() || !view.earned.badge.empty()) {
        const double h = 40 * u;
        if (view.toast.empty()) bottom = std::min(height, static_cast<int>(160 * u));
        else top = std::max(0, static_cast<int>(height - 130 * u));
        CGContextSaveGState(ctx);
        CGContextClipToRect(ctx, CGRectMake(0, top, width, bottom - top));
        const CGFloat shadow[4] = {0, 0, 0, 0.3};
        CGColorSpaceRef shadow_space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGColorRef shadow_color = CGColorCreate(shadow_space, shadow);
        CGContextSetShadowWithColor(ctx, CGSizeMake(0, -4 * u), 18 * u, shadow_color);
        // One layer, so the shadow falls from the whole banner and not from each piece of it.
        CGContextBeginTransparencyLayer(ctx, nullptr);
        if (!view.toast.empty()) note(ctx, u, width / 2.0, height - 32 * u - h, h, view.toast, view.tone, 15 * u);
        else earned_bar(ctx, u, width - 24 * u, 56 * u, view.earned);  // under the line where GT Mode has the car, the credits and the date
        CGContextEndTransparencyLayer(ctx);
        CGContextRestoreGState(ctx);
        CGColorRelease(shadow_color);
        CGColorSpaceRelease(shadow_space);
    }
    CGContextRelease(ctx);

    // CoreGraphics leaves premultiplied colour; the overlay mixes straight colour over the game.
    auto *bytes = reinterpret_cast<std::uint8_t *>(rgba) + static_cast<std::size_t>(width) * top * 4;
    for (std::size_t i = 0, n = static_cast<std::size_t>(width) * (bottom - top); i < n; ++i, bytes += 4) {
        const unsigned a = bytes[3];
        if (a == 0 || a == 255) continue;
        for (int c = 0; c < 3; ++c) bytes[c] = static_cast<std::uint8_t>(std::min(255u, (bytes[c] * 255u + a / 2) / a));
    }
}

}
