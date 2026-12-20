//! The release image: a bento grid drawn by GPUI and captured, for the GitHub release notes of a
//! version. Neutral greys and white cards; the one warm gradient marks only what matters most (in
//! 0.5.0, HDR and the bloom glow). The biggest news gets the biggest card, each feature has a vector
//! picture (curves, bars, pixels) and its number, and no game frames are used. It is not part of the
//! launcher and is not built with it; the image itself is never committed (it waits in
//! `GT4-dev/release-<version>/` until the release is published).
//! The look every release keeps is written down in `docs/building.md` (Release).
//!
//! ```text
//! tools/release-image.sh <out.png>
//! ```
//!
//! GPUI's `Window::render_to_image` is not built for macOS in this GPUI release, so the script
//! opens this example's window and captures it with `screencapture -l`. The window is 1600 x 900
//! points; the image is that at the display's scale (2x on Retina). The pictures are inline SVG
//! (gradients, dashes and clips come from resvg); every text is a GPUI text in Outfit.

use std::{sync::Arc, time::Duration};

use gpui::{
    AnyElement, App, Bounds, Context, Div, FontWeight, Hsla, Image, ImageFormat, Render,
    WindowBounds, WindowOptions, div, img, point, prelude::*, px, rgb, size,
};

const W: f32 = 1600.;
const H: f32 = 900.;
// The grid: 12 columns by 6 rows inside a margin, one gap between cards.
const M: f32 = 44.;
const G: f32 = 16.;
const CW: f32 = (W - 2. * M - 11. * G) / 12.;
const RH: f32 = (H - 2. * M - 5. * G) / 6.;
const PAD: f32 = 30.;
const RADIUS: f32 = 28.;

// Neutral palette.
const PAGE: u32 = 0xf5f5f7;
const CARD: u32 = 0xffffff;
const INK: u32 = 0x1d1d1f;
const GREY: u32 = 0x6e6e73;
const HAIR: u32 = 0xe8e8ed;
const NIGHT: u32 = 0x0c0c0e;
// The accent gradient, warm to hot; used only for the highlights.
const HOT: u32 = 0xff375f;
const WARM: u32 = 0xff9f0a;
const BRIGHT: u32 = 0xffd66b;

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn cols(n: f32) -> f32 {
    n * CW + (n - 1.) * G
}
fn rows(n: f32) -> f32 {
    n * RH + (n - 1.) * G
}

/// A card at column `col`, row `row`, `cs` columns by `rs` rows.
fn card(col: f32, row: f32, cs: f32, rs: f32) -> Div {
    div()
        .absolute()
        .left(px(M + col * (CW + G)))
        .top(px(M + row * (RH + G)))
        .w(px(cols(cs)))
        .h(px(rows(rs)))
        .rounded(px(RADIUS))
        .bg(c(CARD))
        .p(px(PAD))
        .flex()
        .flex_col()
        .overflow_hidden()
}

fn text(s: &str, size_px: f32, line: f32, weight: FontWeight, colour: Hsla) -> Div {
    div()
        .text_size(px(size_px))
        .line_height(px(line))
        .font_weight(weight)
        .text_color(colour)
        .child(s.to_string())
}

/// The small label above a title.
fn eyebrow(s: &str, colour: Hsla) -> Div {
    text(s, 14., 18., FontWeight::MEDIUM, colour)
}

/// Eyebrow, title and caption of a small card.
fn copy(kicker: &str, title: &str, caption: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .child(eyebrow(kicker, c(GREY)))
        .child(
            div()
                .mt(px(6.))
                .child(text(title, 26., 30., FontWeight::SEMIBOLD, c(INK))),
        )
        .child(
            div()
                .mt(px(6.))
                .child(text(caption, 15., 20., FontWeight::NORMAL, c(GREY))),
        )
}

/// A value and what it measures, side by side on one baseline.
fn stat(value: &str, what: &str, value_colour: Hsla, what_colour: Hsla) -> Div {
    div()
        .flex()
        .items_end()
        .gap(px(10.))
        .child(text(value, 30., 30., FontWeight::SEMIBOLD, value_colour))
        .child(
            div()
                .pb(px(3.))
                .child(text(what, 14., 16., FontWeight::NORMAL, what_colour)),
        )
}

/// An inline SVG picture, `w` x `h` points, its user space in points too.
fn svg(w: f32, h: f32, body: &str) -> AnyElement {
    let doc = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' viewBox='0 0 {w} {h}' \
         fill='none'>{body}</svg>"
    );
    img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        doc.into_bytes(),
    )))
    .w(px(w))
    .h(px(h))
    .flex_none()
    .into_any_element()
}

/// One of the launcher's Lucide icons (`assets/icons/`, ISC licence), in `colour`, `s` points.
fn icon(file: &str, colour: &str, s: f32) -> AnyElement {
    let doc = file.replace("currentColor", colour);
    img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        doc.into_bytes(),
    )))
    .size(px(s))
    .flex_none()
    .into_any_element()
}

const GAUGE: &str = include_str!("../assets/icons/gauge.svg");
const CHECK: &str = include_str!("../assets/icons/check.svg");
const BUG: &str = include_str!("../assets/icons/bug.svg");

/// HDR: brightness across a scene, as bars. What sits under paper white stays grey; what rises
/// above it takes the gradient, up to five times as bright.
fn hdr_chart(w: f32, h: f32) -> AnyElement {
    const LEVELS: [f32; 28] = [
        0.10, 0.13, 0.16, 0.12, 0.17, 0.14, 0.11, 0.15, 0.18, 0.24, 0.33, 0.22, 0.46, 0.74, 1.0,
        0.83, 0.52, 0.3, 0.2, 0.16, 0.23, 0.36, 0.58, 0.44, 0.27, 0.18, 0.14, 0.11,
    ];
    let paper = 0.2;
    let gap = 6.;
    let n = LEVELS.len() as f32;
    let bw = (w - (n - 1.) * gap) / n;
    let top = 8.;
    let span = h - top;
    let y_of = |v: f32| h - v * span;
    let mut body = format!(
        "<defs><linearGradient id='g' gradientUnits='userSpaceOnUse' x1='0' y1='{h}' x2='0' y2='{top}'>\
         <stop offset='0' stop-color='#3a3a3d'/><stop offset='{paper}' stop-color='#3a3a3d'/>\
         <stop offset='{paper}' stop-color='#{HOT:06x}'/><stop offset='0.6' stop-color='#{WARM:06x}'/>\
         <stop offset='1' stop-color='#{BRIGHT:06x}'/></linearGradient></defs>"
    );
    for (i, v) in LEVELS.iter().enumerate() {
        let x = i as f32 * (bw + gap);
        let y = y_of(*v);
        body += &format!(
            "<rect x='{x}' y='{y}' width='{bw}' height='{}' rx='{}' fill='url(#g)'/>",
            h - y,
            bw / 2.
        );
    }
    let py = y_of(paper);
    body += &format!(
        "<line x1='0' y1='{py}' x2='{w}' y2='{py}' stroke='#ffffff' stroke-opacity='0.55' stroke-width='1.25' \
         stroke-dasharray='3 5'/>"
    );
    body += &format!(
        "<line x1='0' y1='{top}' x2='{w}' y2='{top}' stroke='#ffffff' stroke-opacity='0.22' stroke-width='1.25' \
         stroke-dasharray='3 5'/>"
    );
    // The labels sit on the dashed lines where no bar reaches them: paper white on the left, over
    // the first bars that stay under it; the peak on the right.
    let label = |y: f32, s: &str, colour: Hsla| {
        div()
            .absolute()
            .top(px(y - 24.))
            .child(text(s, 13., 16., FontWeight::MEDIUM, colour))
    };
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(svg(w, h, &body))
        .child(label(py, "Paper white  1x", c(0xa1a1a6)).left(px(0.)))
        .child(label(top, "Highlights  5x", c(0xf5f5f7)).right(px(0.)))
        .into_any_element()
}

/// Bloom, in the HDR chart's language: the scene's brightness as grey bars, one light source in
/// ink, and the glow the bloom adds around it stacked on top in the gradient.
fn bloom_art(w: f32, h: f32) -> AnyElement {
    const BASE: [f32; 23] = [
        0.12, 0.16, 0.10, 0.18, 0.13, 0.20, 0.14, 0.17, 0.12, 0.19, 0.15, 1.0, 0.15, 0.19, 0.12,
        0.17, 0.14, 0.20, 0.13, 0.18, 0.10, 0.16, 0.12,
    ];
    let centre = 11;
    let gap = 6.;
    let n = BASE.len() as f32;
    let bw = (w - (n - 1.) * gap) / n;
    let y_of = |v: f32| h - v * h;
    let mut body = format!(
        "<defs><linearGradient id='g' gradientUnits='userSpaceOnUse' x1='0' y1='{h}' x2='0' y2='0'>\
         <stop offset='0.1' stop-color='#{HOT:06x}'/><stop offset='0.75' stop-color='#{WARM:06x}'/>\
         </linearGradient>"
    );
    let mut bars = String::new();
    for (i, base) in BASE.iter().enumerate() {
        let x = i as f32 * (bw + gap);
        let d = (i as f32 - centre as f32).abs();
        let glow = if i == centre {
            0.
        } else {
            0.6 * (-(d / 3.4).powi(2)).exp()
        };
        let top = y_of(base + glow);
        let mid = y_of(*base);
        body += &format!(
            "<clipPath id='c{i}'><rect x='{x}' y='{top}' width='{bw}' height='{}' rx='{}'/></clipPath>",
            h - top,
            bw / 2.
        );
        let ground = if i == centre {
            format!("#{INK:06x}")
        } else {
            String::from("#d1d1d6")
        };
        bars += &format!(
            "<g clip-path='url(#c{i})'><rect x='{x}' y='{top}' width='{bw}' height='{}' fill='url(#g)'/>\
             <rect x='{x}' y='{mid}' width='{bw}' height='{}' fill='{ground}'/></g>",
            h - top,
            h - mid
        );
    }
    body += "</defs>";
    body += &bars;
    svg(w, h, &body)
}

/// Contrast: the curve at 150 %, 100 % (the straight line) and 50 %, corner to corner of a
/// hairline grid, the area the 150 % curve adds shaded.
fn contrast_art(w: f32, h: f32) -> AnyElement {
    let mut body = String::new();
    for i in 0..=4 {
        let x = (w - 1.) * i as f32 / 4. + 0.5;
        body += &format!("<line x1='{x}' y1='0' x2='{x}' y2='{h}' stroke='#{HAIR:06x}'/>");
    }
    for i in 0..=3 {
        let y = (h - 1.) * i as f32 / 3. + 0.5;
        body += &format!("<line x1='0' y1='{y}' x2='{w}' y2='{y}' stroke='#{HAIR:06x}'/>");
    }
    // The ends sit on the grid's corners, inset only by the end dots' radius.
    let e = 4.5;
    let at = |u: f32, v: f32| (e + u * (w - 2. * e), h - e - v * (h - 2. * e));
    let curve = |k: f32| {
        let mut d = String::new();
        for i in 0..=96 {
            let l = i as f32 / 96.;
            let smooth = l * l * (3. - 2. * l);
            let (x, y) = at(l, l + k * (smooth - l));
            d += &format!("{}{x:.2} {y:.2}", if i == 0 { "M" } else { " L" });
        }
        d
    };
    let (ax, ay) = at(0., 0.);
    let (bx, by) = at(1., 1.);
    let strong = curve(0.95);
    body += &format!(
        "<path d='{strong} L{ax} {ay}Z' fill='#{INK:06x}' fill-opacity='0.06'/>\
         <path d='{}' stroke='#aeaeb2' stroke-width='2' stroke-linecap='round'/>\
         <line x1='{ax}' y1='{ay}' x2='{bx}' y2='{by}' stroke='#aeaeb2' stroke-width='1.5' stroke-dasharray='3 4'/>\
         <path d='{strong}' stroke='#{INK:06x}' stroke-width='3' stroke-linecap='round' stroke-linejoin='round'/>\
         <circle cx='{ax}' cy='{ay}' r='{e}' fill='#{INK:06x}'/><circle cx='{bx}' cy='{by}' r='{e}' fill='#{INK:06x}'/>",
        curve(-0.5)
    );
    svg(w, h, &body)
}

/// A legend: small swatches, each with its name.
fn legend(items: Vec<(AnyElement, &str)>) -> Div {
    let mut d = div().flex().items_center().gap(px(18.));
    for (swatch, name) in items {
        d = d.child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(swatch)
                .child(text(name, 13., 16., FontWeight::MEDIUM, c(GREY))),
        );
    }
    d
}

fn swatch(body: &str) -> AnyElement {
    svg(16., 10., body)
}

fn bar_swatch(fill: &str) -> AnyElement {
    swatch(&format!(
        "<rect x='5' y='0' width='6' height='10' rx='3' fill='{fill}'/>"
    ))
}

fn glow_swatch() -> AnyElement {
    swatch(&format!(
        "<defs><linearGradient id='s' x1='0' y1='1' x2='0' y2='0'><stop offset='0' stop-color='#{HOT:06x}'/>\
         <stop offset='1' stop-color='#{WARM:06x}'/></linearGradient></defs>\
         <rect x='5' y='0' width='6' height='10' rx='3' fill='url(#s)'/>"
    ))
}

fn line_swatch(colour: &str, width: f32, dashed: bool) -> AnyElement {
    let dash = if dashed {
        " stroke-dasharray='3 3'"
    } else {
        ""
    };
    swatch(&format!(
        "<line x1='1' y1='5' x2='15' y2='5' stroke='{colour}' stroke-width='{width}' stroke-linecap='round'{dash}/>"
    ))
}
/// Smoother distance: a texture and its mip levels, each the average of the one before, so the
/// pattern fades to an even grey instead of shimmering.
fn mip_art(h: f32) -> AnyElement {
    // (squares per side, dark, light) for each level.
    let levels: [(u32, u32, u32); 4] = [
        (8, 0x1d1d1f, 0xf2f2f4),
        (4, 0x48484b, 0xc9c9ce),
        (2, 0x6e6e73, 0xa7a7ac),
        (1, 0x8a8a8f, 0x8a8a8f),
    ];
    let gap = 14.;
    let mut x = 0.;
    let mut body = String::from("<defs>");
    let mut tiles = String::new();
    for (i, (n, dark, light)) in levels.iter().enumerate() {
        let s = h / 2f32.powi(i as i32);
        let y = h - s;
        let rx = (s / 10.).max(3.);
        body += &format!(
            "<clipPath id='c{i}'><rect x='{x}' y='{y}' width='{s}' height='{s}' rx='{rx}'/></clipPath>"
        );
        tiles += &format!("<g clip-path='url(#c{i})'>");
        let cell = s / *n as f32;
        for r in 0..*n {
            for q in 0..*n {
                let colour = if (r + q) % 2 == 0 { dark } else { light };
                tiles += &format!(
                    "<rect x='{}' y='{}' width='{}' height='{}' fill='#{colour:06x}'/>",
                    x + q as f32 * cell,
                    y + r as f32 * cell,
                    cell + 0.5,
                    cell + 0.5
                );
            }
        }
        tiles += "</g>";
        x += s + gap;
    }
    body += "</defs>";
    body += &tiles;
    svg(x - gap, h, &body)
}

/// Cleaner downscale: sixteen pixels averaged into one.
fn downscale_art(h: f32) -> AnyElement {
    const GREYS: [u32; 16] = [
        0x1d1d1f, 0x8e8e93, 0xd1d1d6, 0x48484a, 0xaeaeb2, 0x1d1d1f, 0x636366, 0xe5e5ea, 0x636366,
        0xd1d1d6, 0x2c2c2e, 0x8e8e93, 0xe5e5ea, 0x48484a, 0xaeaeb2, 0x3a3a3c,
    ];
    let gap = 3.;
    let cell = (h - 3. * gap) / 4.;
    let mut body = String::new();
    for (i, g) in GREYS.iter().enumerate() {
        let (r, q) = ((i / 4) as f32, (i % 4) as f32);
        body += &format!(
            "<rect x='{}' y='{}' width='{cell}' height='{cell}' rx='3' fill='#{g:06x}'/>",
            q * (cell + gap),
            r * (cell + gap)
        );
    }
    // The projection: the block's right edge narrowing to the one pixel it becomes.
    let s = 30.;
    let x1 = h + 74.;
    let y1 = (h - s) / 2.;
    body += &format!(
        "<path d='M{} 0 L{x1} {y1} M{} {h} L{x1} {}' stroke='#c7c7cc' stroke-width='1.25' stroke-dasharray='3 4'/>\
         <rect x='{x1}' y='{y1}' width='{s}' height='{s}' rx='5' fill='#7c7c80'/>",
        h + 6.,
        h + 6.,
        y1 + s
    );
    svg(x1 + s, h, &body)
}

/// The items, each after a check mark; no dividers.
fn list(items: &[&str]) -> Div {
    let mut d = div().flex().flex_col().gap(px(14.));
    for item in items {
        d = d.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(icon(CHECK, "#1d1d1f", 18.))
                .child(text(item, 16., 21., FontWeight::NORMAL, c(INK))),
        );
    }
    d
}

/// A text card: the bare icon and the title, then the list.
fn notes(col: f32, row: f32, glyph: &str, kicker: &str, title: &str, items: &[&str]) -> Div {
    card(col, row, 3., 2.)
        .gap(px(28.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(icon(glyph, "#1d1d1f", 32.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(eyebrow(kicker, c(GREY)))
                        .child(text(title, 22., 26., FontWeight::SEMIBOLD, c(INK))),
                ),
        )
        .child(list(items))
}

struct Poster;

impl Render for Poster {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let inner = cols(3.) - 2. * PAD;

        // The hero: HDR, on a dark card in the centre.
        let hero_h = rows(4.) - 2. * 40.;
        let chart_w = 360.;
        let hdr = card(3., 0., 6., 4.)
            .bg(c(NIGHT))
            .p(px(40.))
            .flex_row()
            .justify_between()
            .child(
                div()
                    .w(px(cols(6.) - 80. - chart_w - 40.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(eyebrow("New output", c(0x8e8e93)))
                            .child(div().mt(px(8.)).child(text("HDR", 64., 66., FontWeight::SEMIBOLD, c(0xf5f5f7))))
                            .child(div().mt(px(12.)).child(text(
                                "Headlights, the sun and reflections rise above paper white on an XDR display.",
                                18.,
                                25.,
                                FontWeight::NORMAL,
                                c(0xa1a1a6),
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(text("Highlights up to", 16., 20., FontWeight::MEDIUM, c(0x8e8e93)))
                            .child(text("5x", 112., 112., FontWeight::SEMIBOLD, c(0xf5f5f7)))
                            .child(div().mt(px(14.)).h(px(1.)).bg(c(0x2c2c2e)))
                            .child(div().mt(px(14.)).child(stat(
                                "0.04 ms",
                                "on the GPU at 1080p",
                                c(0xf5f5f7),
                                c(0x8e8e93),
                            ))),
                    ),
            )
            .child(div().flex().items_end().child(hdr_chart(chart_w, hero_h)));

        // The four side cards share one shape: copy, picture, a hairline and the number.
        let side = |col: f32, row: f32, top: Div, art: AnyElement, value: &str, what: &str| {
            card(col, row, 3., 3.)
                .justify_between()
                .child(top)
                .child(art)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(div().h(px(1.)).bg(c(HAIR)))
                        .child(stat(value, what, c(INK), c(GREY))),
                )
        };

        let bloom = side(
            0.,
            0.,
            copy(
                "New effect",
                "Bloom",
                "A soft glow around the brightest parts of the frame.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(bloom_art(inner, 124.))
                .child(legend(vec![
                    (bar_swatch("#d1d1d6"), "Scene"),
                    (bar_swatch("#1d1d1f"), "Light"),
                    (glow_swatch(), "Glow"),
                ]))
                .into_any_element(),
            "0.2 ms",
            "on the GPU at 1080p",
        );
        let contrast = side(
            0.,
            3.,
            copy(
                "New control",
                "Contrast",
                "An S-curve on luma that keeps the hue.",
            ),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(contrast_art(inner, 124.))
                .child(legend(vec![
                    (line_swatch("#1d1d1f", 3., false), "150 %"),
                    (line_swatch("#aeaeb2", 1.5, true), "100 %"),
                    (line_swatch("#aeaeb2", 2., false), "50 %"),
                ]))
                .into_any_element(),
            "50-150 %",
            "100 % leaves it untouched",
        );
        let mip = side(
            9.,
            0.,
            copy(
                "Texture filtering",
                "Smoother distance",
                "Mipmaps and anisotropic filtering.",
            ),
            mip_art(96.),
            "-50 %",
            "option cost at 5x",
        );
        let down = side(
            9.,
            3.,
            copy(
                "Resolution scaling",
                "Cleaner downscale",
                "Every pixel averaged, none skipped.",
            ),
            downscale_art(96.),
            "1 pass",
            "box filter by area",
        );

        // Bottom centre: the smaller news.
        let work = notes(
            3.,
            4.,
            GAUGE,
            "Performance",
            "Less work per frame",
            &[
                "Faster palette loads and uploads",
                "Page hashing in four parallel lanes",
                "Movie setup returns early",
            ],
        );
        let fixes = notes(
            6.,
            4.,
            BUG,
            "Reliability",
            "Fixes",
            &[
                "The window closes without aborting",
                "Large views no longer stall the GPU",
            ],
        );

        div()
            .relative()
            .size_full()
            .bg(c(PAGE))
            .font_family("Outfit")
            .child(hdr)
            .child(bloom)
            .child(contrast)
            .child(mip)
            .child(down)
            .child(work)
            .child(fixes)
    }
}

fn main() {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(15);
    gpui_platform::application().run(move |cx: &mut App| {
        let fonts = [
            include_bytes!("../assets/fonts/Outfit-Light.ttf").as_slice(),
            include_bytes!("../assets/fonts/Outfit-Regular.ttf").as_slice(),
            include_bytes!("../assets/fonts/Outfit-Medium.ttf").as_slice(),
            include_bytes!("../assets/fonts/Outfit-SemiBold.ttf").as_slice(),
            include_bytes!("../assets/fonts/Outfit-Bold.ttf").as_slice(),
        ];
        cx.text_system()
            .add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect())
            .expect("Outfit");
        let bounds = Bounds::new(point(px(40.), px(40.)), size(px(W), px(H)));
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            |_, cx| cx.new(|_| Poster),
        )
        .expect("window");
        cx.activate(true);
        // The window stays up for `tools/release-image.sh` to capture, then the process quits.
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(seconds))
                .await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
