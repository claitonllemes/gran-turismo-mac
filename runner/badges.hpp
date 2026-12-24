#pragma once

// The achievements' badges (#377): badges/earned/*.svg compiled in, turned into CoreGraphics paths and drawn. The files hold only what badges/source/make.py
// writes: two paths (the squircle and the drawing), one clip and one linear gradient. A badge not earned is the same drawing in make.py's two greys.

#include <CoreGraphics/CoreGraphics.h>

#include <string_view>

namespace menu::badges {

// Draws a badge in the square at x, y of a context whose origin is at the top left. Nothing for an id with no badge. `keep` keeps the picture for the next time
// it is drawn at this size: the list draws 41 of them at each key.
void draw(CGContextRef ctx, std::string_view id, bool earned, double x, double y, double size, bool keep);

// A bar with the badges' own curve at its ends (a superellipse, n = 4.6). The caller releases it.
CGPathRef bar(double x, double y, double w, double h);

// One file, in the table CMakeLists.txt writes.
struct File {
    std::string_view id, svg;
};
extern const File kFiles[];
extern const unsigned kFileCount;

}
