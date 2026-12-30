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
const PAD: f32 = 36.;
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
const SAVE: &str = include_str!("../assets/icons/save.svg");
const DOWN: &str = include_str!("../assets/icons/arrow-down.svg");
const CAR: &str = include_str!("../assets/icons/car-front.svg");
const TROPHY: &str = include_str!("../assets/icons/trophy.svg");
const BOOK: &str = include_str!("../assets/icons/book-open.svg");
const COINS: &str = include_str!("../assets/icons/coins.svg");
const LICENSE: &str = include_str!("../assets/icons/id-card.svg");
const GIFT: &str = include_str!("../assets/icons/gift.svg");
const STAR: &str = include_str!("../assets/icons/star.svg");
const HEADSET: &str = include_str!("../assets/icons/headset.svg");
const WRENCH: &str = include_str!("../assets/icons/wrench.svg");
const SLIDERS: &str = include_str!("../assets/icons/sliders-horizontal.svg");
/// The picture of the launcher's Home.
const HOME: &[u8] = include_bytes!("../assets/home.webp");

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
                .child(text(name, 13., 16., FontWeight::MEDIUM, c(0x8e8e93))),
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
                    "<rect x='{}' y='{}' width='{}' height='{}' fill='#{colour:06x}' \
                 shape-rendering='crispEdges'/>",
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
    let gap = if items.len() > 3 { 11. } else { 14. };
    let mut d = div().flex().flex_col().gap(px(gap));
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
fn notes(
    col: f32,
    row: f32,
    rs: f32,
    glyph: &str,
    kicker: &str,
    title: &str,
    items: &[&str],
) -> Div {
    card(col, row, 3., rs)
        .gap(px(if items.len() > 3 { 22. } else { 28. }))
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

/// The dark hero card: copy and the big number on the left, a chart on the right. Where it sits
/// and how wide its chart is are the poster's choice.
struct Hero<'a> {
    at: (f32, f32, f32, f32),
    chart_w: f32,
    big_px: f32,
    /// The number leads: the title steps down to a card title, the number takes the most room with
    /// its label under it, and the second stat is left out (the chart carries it).
    lead: bool,
    /// The lead number's unit, set small and quiet beside it.
    unit: &'a str,
    kicker: &'a str,
    title: &'a str,
    caption: &'a str,
    over: &'a str,
    big: &'a str,
    value: &'a str,
    what: &'a str,
}

/// A hero led by its number gets more room at the edges, and between its copy and its chart.
fn hero_pad(lead: bool) -> f32 {
    if lead { 52. } else { PAD }
}

fn hero_gap(lead: bool) -> f32 {
    if lead { 72. } else { 40. }
}

/// The chart's height inside a hero `rs` rows tall.
fn hero_chart_h(rs: f32, lead: bool) -> f32 {
    rows(rs) - 2. * hero_pad(lead)
}

/// How far the unit's box is lifted so its baseline meets the figures' (a share of the figures'
/// size, found by eye on Outfit).
const UNIT_LIFT: f32 = 0.0;

/// The hero's numbers, at the foot of its copy column.
fn hero_numbers(h: &Hero) -> Div {
    let white = c(0xf5f5f7);
    let grey = c(0x8e8e93);
    if h.lead {
        // A line box of 0.8 em: the figures have no descenders, so the label sits close under them.
        // The unit sits on the figures' baseline, a third their size and in a quiet grey.
        return div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(6.))
                    .child(text(
                        h.big,
                        h.big_px,
                        h.big_px * 0.8,
                        FontWeight::SEMIBOLD,
                        white,
                    ))
                    .child(div().pb(px(h.big_px * UNIT_LIFT)).child(text(
                        h.unit,
                        h.big_px * 0.32,
                        h.big_px * 0.32,
                        FontWeight::MEDIUM,
                        c(0x636366),
                    ))),
            )
            .child(text(h.over, 18., 24., FontWeight::NORMAL, grey));
    }
    div()
        .flex()
        .flex_col()
        .child(text(h.over, 16., 20., FontWeight::MEDIUM, grey))
        .child(text(h.big, h.big_px, h.big_px, FontWeight::SEMIBOLD, white))
        .child(div().mt(px(14.)).h(px(1.)).bg(c(0x2c2c2e)))
        .child(div().mt(px(14.)).child(stat(h.value, h.what, white, grey)))
}

fn hero(h: Hero, chart: AnyElement) -> Div {
    let (col, row, cs, rs) = h.at;
    card(col, row, cs, rs)
        .bg(c(NIGHT))
        .p(px(hero_pad(h.lead)))
        .flex_row()
        .justify_between()
        .child(
            div()
                .w(px(cols(cs)
                    - 2. * hero_pad(h.lead)
                    - h.chart_w
                    - hero_gap(h.lead)))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(eyebrow(h.kicker, c(0x8e8e93)))
                        .child(div().mt(px(if h.lead { 6. } else { 8. })).child(text(
                            h.title,
                            if h.lead { 28. } else { 64. },
                            if h.lead { 32. } else { 66. },
                            FontWeight::SEMIBOLD,
                            c(0xf5f5f7),
                        )))
                        .child(div().mt(px(if h.lead { 8. } else { 12. })).child(text(
                            h.caption,
                            if h.lead { 16. } else { 18. },
                            if h.lead { 22. } else { 25. },
                            FontWeight::NORMAL,
                            c(if h.lead { 0x8e8e93 } else { 0xa1a1a6 }),
                        ))),
                )
                .child(hero_numbers(&h)),
        )
        .child(div().flex().items_end().child(chart))
}

/// A side card (3 x 3): copy, picture, a hairline and the number.
fn side(col: f32, row: f32, top: Div, art: AnyElement, value: &str, what: &str) -> Div {
    card(col, row, 3., 3.)
        .justify_between()
        .child(top)
        .child(art)
        .child(foot(value, what))
}

/// A card's closing fact: a quiet line under the picture, well below the title in weight, so the
/// title stays the card's one focus.
fn foot(value: &str, what: &str) -> Div {
    div()
        .flex()
        .items_end()
        .gap(px(8.))
        .child(text(value, 18., 22., FontWeight::SEMIBOLD, c(INK)))
        .child(
            div()
                .pb(px(1.))
                .child(text(what, 14., 18., FontWeight::NORMAL, c(GREY))),
        )
}

/// A picture with its legend under it.
fn with_legend(art: AnyElement, items: Vec<(AnyElement, &str)>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(art)
        .child(legend(items))
        .into_any_element()
}

fn page(cards: Vec<Div>) -> Div {
    div()
        .relative()
        .size_full()
        .bg(c(PAGE))
        .font_family("Outfit")
        .children(cards)
}

/// 0.7.0: the Career page leads across the top, with the live gap beside it; under them two pictures, and the new
/// achievements in a strip over two lists.
fn poster_0_7_0() -> Div {
    let gap = card(8., 0., 4., 3.)
        .justify_between()
        .child(copy(
            "On the track",
            "Live gap to your best lap",
            "Under the race time, at every moment of the lap.",
        ))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(6.))
                .child(text("-0.35", 100., 80., FontWeight::SEMIBOLD, c(INK)))
                .child(text("s", 34., 34., FontWeight::MEDIUM, c(0x8e8e93))),
        )
        .child(gap_art(cols(4.) - 2. * PAD, 112.));
    let art_w = cols(3.) - 2. * PAD;
    let camera = side(
        0.,
        3.,
        copy(
            "Cameras",
            "A looser chase view",
            "It trails the car further in corners.",
        ),
        camera_art(art_w, 176.),
        "Steady",
        "first view when you crash",
    );
    let cursor = side(
        3.,
        3.,
        copy(
            "Menus",
            "A sharp cursor",
            "Smooth edges in GT Mode's menus.",
        ),
        cursor_art(art_w, 162.),
        "4x",
        "the original's resolution",
    );
    let garage = notes(
        6.,
        4.,
        2.,
        WRENCH,
        "In the game",
        "Garage and more",
        &[
            "Repaint or restore your car",
            "Change cars on an event's page",
            "Cars you own, marked in the shops",
            "Night races at George V run smoothly",
        ],
    );
    let rules = notes(
        9.,
        4.,
        2.,
        SLIDERS,
        "Options",
        "Race by your rules",
        &[
            "Up to 99 laps in Arcade",
            "Up to 10x the laps in GT Mode",
            "Any car in a race already won",
            "Classic events up to 1979",
        ],
    );
    page(vec![
        career_card(),
        gap,
        camera,
        cursor,
        new_badges_card(),
        garage,
        rules,
    ])
}

/// A label on a picture, `w` points wide from `x`, its line centred on `y`; `end` sets it against its right edge.
fn label(s: &str, x: f32, y: f32, w: f32, end: bool, colour: u32) -> Div {
    text(s, 13., 16., FontWeight::MEDIUM, c(colour))
        .absolute()
        .left(px(x))
        .top(px(y - 8.))
        .w(px(w))
        .when(end, |d| d.text_right())
}

/// The achievements since 0.6.0 (#411, #412, #435) in a low strip: how many, and their badges.
fn new_badges_card() -> Div {
    const NEW: [&str; 7] = [
        "collector",
        "getting-serious",
        "halfway-there",
        "nothing-left-to-prove",
        "out-of-space",
        "private-dealership",
        "shadows-of-le-mans",
    ];
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../badges/earned");
    let badges = NEW.map(|name| {
        let bytes = std::fs::read(format!("{folder}/{name}.svg")).expect("badge");
        img(Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
            .size(px(54.))
            .flex_none()
    });
    card(6., 3., 6., 1.)
        .py(px(0.))
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .child(eyebrow("GT Mode", c(GREY)))
                .child(text(
                    "7 new achievements",
                    22.,
                    26.,
                    FontWeight::SEMIBOLD,
                    c(INK),
                )),
        )
        .child(div().flex().gap(px(8.)).children(badges))
}

/// The Career page (#427, #429, #430): its name leads; beside it the page itself, reduced to its three sections and
/// the diary's summary, in the dark card's greys. The numbers are an example of a career.
fn career_card() -> Div {
    let quiet = c(0x8e8e93);
    let sections = [
        ("Cars", "what you miss and where to get it"),
        ("Events", "what is left, and who can enter"),
        ("Diary", "milestones and speed tests"),
    ];
    let sections = sections.map(|(name, what)| {
        div()
            .flex()
            .gap(px(8.))
            .child(text(name, 15., 20., FontWeight::SEMIBOLD, c(0xf5f5f7)))
            .child(text(what, 15., 20., FontWeight::NORMAL, quiet))
    });
    card(0., 0., 8., 3.)
        .bg(c(NIGHT))
        .p(px(40.))
        .flex_row()
        .justify_between()
        .child(
            div()
                .w(px(320.))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(eyebrow("New in the launcher", quiet))
                        .child(div().mt(px(8.)).ml(px(-4.)).child(text(
                            "Career",
                            84.,
                            84.,
                            FontWeight::SEMIBOLD,
                            c(0xf5f5f7),
                        )))
                        .child(div().mt(px(10.)).child(text(
                            "Your whole GT Mode on one page, read from your save.",
                            18.,
                            25.,
                            FontWeight::NORMAL,
                            c(0xa1a1a6),
                        ))),
                )
                .child(div().flex().flex_col().gap(px(8.)).children(sections)),
        )
        .child(career_art(552.))
}

/// The page: the tabs, the races won in one bar by kind, and the six totals.
fn career_art(w: f32) -> AnyElement {
    const PANEL: u32 = 0x1c1c1e;
    let (white, quiet) = (c(0xf5f5f7), c(0x8e8e93));
    let tabs = [
        (CAR, "Cars", false),
        (TROPHY, "Events", false),
        (BOOK, "Diary", true),
    ];
    let tabs = tabs.map(|(glyph, name, on)| {
        div()
            .flex()
            .items_center()
            .gap(px(7.))
            .h(px(28.))
            .px(px(14.))
            .rounded(px(15.))
            .when(on, |d| d.bg(c(0xf5f5f7)))
            .child(icon(glyph, if on { "#1d1d1f" } else { "#8e8e93" }, 15.))
            .child(text(
                name,
                13.,
                16.,
                FontWeight::MEDIUM,
                if on { c(INK) } else { quiet },
            ))
    });
    // The game's "Complete" counts 589 races; the part of each kind and its colour.
    let bar_w = w - 40.;
    let kinds = [
        ("Events", 132., WARM),
        ("Makers", 68., 0xff7a3d),
        ("Special Condition", 14., 0xff5a50),
        ("Missions", 34., HOT),
    ];
    let mut bar = div()
        .flex()
        .gap(px(2.))
        .w(px(bar_w))
        .h(px(14.))
        .rounded(px(7.))
        .overflow_hidden()
        .bg(c(0x3a3a3c));
    for (n, (_, won, colour)) in kinds.into_iter().enumerate() {
        let part = div().h_full().w(px(bar_w * won / 589.)).bg(c(colour));
        bar = bar.child(part.when(n == 0, |d| d.rounded_l(px(7.))));
    }
    let names = kinds.map(|(name, _, colour)| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().size(px(7.)).rounded(px(4.)).bg(c(colour)))
            .child(text(name, 12., 15., FontWeight::NORMAL, quiet))
    });
    let races = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(20.))
        .py(px(16.))
        .rounded(px(14.))
        .bg(c(PANEL))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(text("248", 34., 30., FontWeight::SEMIBOLD, white))
                .child(text(
                    "of 589 races won",
                    13.,
                    17.,
                    FontWeight::NORMAL,
                    quiet,
                )),
        )
        .child(bar)
        .child(div().flex().gap(px(18.)).children(names));
    let totals = [
        (CAR, "Garage", "87", "cars"),
        (COINS, "Credits", "2,450,300", "Cr."),
        (LICENSE, "Licenses", "64", "of 80 tests"),
        (GIFT, "Prize cars", "41", ""),
        (STAR, "A-Spec points", "6,120", ""),
        (HEADSET, "B-Spec level", "1,840", ""),
    ];
    let gap = 10.;
    let total_w = ((w - 2. * gap) / 3.).floor();
    let totals = totals.map(|(glyph, name, number, unit)| {
        div()
            .w(px(total_w))
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(16.))
            .py(px(13.))
            .rounded(px(14.))
            .bg(c(PANEL))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(icon(glyph, "#8e8e93", 14.))
                    .child(text(name, 12., 15., FontWeight::NORMAL, quiet)),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(5.))
                    .child(text(number, 19., 21., FontWeight::MEDIUM, c(0xd1d1d6)))
                    .child(text(unit, 12., 17., FontWeight::NORMAL, quiet)),
            )
    });
    div()
        .w(px(w))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div().flex().child(
                div()
                    .flex()
                    .gap(px(2.))
                    .p(px(3.))
                    .rounded(px(18.))
                    .bg(c(PANEL))
                    .children(tabs),
            ),
        )
        .child(races)
        .child(div().flex().flex_wrap().gap(px(gap)).children(totals))
        .into_any_element()
}

/// The gap over a lap: the best lap is the dashed line, ahead of it is above. The lap is under way,
/// so the curve ends at the car.
fn gap_art(w: f32, h: f32) -> AnyElement {
    let zero = h * 0.60;
    let (x, y) = (w * 0.70, h * 0.16);
    let body = format!(
        "<defs><linearGradient id='g' x1='0' y1='0' x2='{x}' y2='0' gradientUnits='userSpaceOnUse'>\
         <stop offset='0.3' stop-color='#{WARM:06x}'/><stop offset='1' stop-color='#{HOT:06x}'/>\
         </linearGradient></defs>\
         <path d='M0 {zero}H{w}' stroke='#c7c7cc' stroke-width='1.5' stroke-dasharray='4 5'/>\
         <path d='M0 {zero}C{} {zero} {} {} {} {}S{} {} {} {}S{} {y} {x} {y}' stroke='url(#g)' \
         stroke-width='5' stroke-linecap='round'/>\
         <circle cx='{x}' cy='{y}' r='9' fill='#{HOT:06x}' stroke='#ffffff' stroke-width='4'/>",
        w * 0.06,
        w * 0.08,
        h * 0.90,
        w * 0.16,
        h * 0.90,
        w * 0.28,
        h * 0.40,
        w * 0.38,
        h * 0.40,
        w * 0.58,
    );
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(svg(w, h, &body))
        .child(label("Ahead", w - 90., h * 0.42, 90., true, GREY))
        .child(label("Behind", w - 90., h * 0.80, 90., true, GREY))
        .into_any_element()
}

/// A car in a corner from above, and where each setting of the chase camera is at that moment: the
/// looser it is, the longer it keeps the heading the car had before.
fn camera_art(w: f32, h: f32) -> AnyElement {
    let (x, y) = (w * 0.70, h * 0.26);
    let mut body = format!(
        "<defs><linearGradient id='r' x1='{}' y1='{h}' x2='{w}' y2='0' \
         gradientUnits='userSpaceOnUse'><stop offset='0' stop-color='#ececf0' stop-opacity='0'/>\
         <stop offset='0.35' stop-color='#ececf0'/><stop offset='0.65' stop-color='#ececf0'/>\
         <stop offset='0.95' stop-color='#ececf0' stop-opacity='0'/></linearGradient></defs>\
         <path d='M{} {}Q{} {} {x} {y}L{} {}' stroke='url(#r)' stroke-width='64'/>",
        w * 0.35,
        x - 92.,
        h + 60.,
        x - 86.,
        y + 50.,
        x + 156.,
        y - 90.,
    );
    let mut art = div().relative().w(px(w)).h(px(h));
    let mut labels = vec![];
    for (name, angle, colour) in [
        ("Standard", 30f32, 0xb0b0b6),
        ("Loose", 52., 0x7c7c82),
        ("Looser", 74., INK),
    ] {
        let (sin, cos) = angle.to_radians().sin_cos();
        let (cx, cy) = (x - 116. * cos, y + 116. * sin);
        body += &format!(
            "<path d='M{cx} {cy}L{x} {y}' stroke='#{colour:06x}' stroke-width='2' \
             stroke-dasharray='1 6' stroke-linecap='round'/>\
             <circle cx='{cx}' cy='{cy}' r='7' fill='#{colour:06x}'/>"
        );
        labels.push(label(name, cx - 96., cy, 82., true, colour.min(GREY)));
    }
    body += &format!(
        "<g transform='translate({x} {y}) rotate(-30)'>\
         <rect x='-34' y='-16' width='68' height='32' rx='11' fill='#{INK:06x}'/>\
         <path d='M8 -12Q17 0 8 12L0 9V-9Z' fill='#8e8e93'/>\
         <path d='M-22 -11Q-27 0 -22 11L-15 8V-8Z' fill='#636366'/></g>"
    );
    art = art.child(svg(w, h, &body));
    art.children(labels).into_any_element()
}

/// The menus' arrow before and now: the same shape in the picture's 32 x 32 squares and as the vector it is today. The
/// measures are the ones of `prep/src/cursor.rs`; the colours are ours.
fn cursor_art(w: f32, h: f32) -> AnyElement {
    const TIP: (f32, f32) = (16.52, 0.29);
    const LEFT: (f32, f32) = (6.76, 28.29);
    const NOTCH: (f32, f32) = (16.56, 21.53);
    const RIGHT: (f32, f32) = (26.44, 28.58);
    const FACETS: [([(f32, f32); 3], u32); 2] = [
        ([TIP, LEFT, NOTCH], 0xe59a00),
        ([TIP, NOTCH, RIGHT], 0xffc933),
    ];
    // Whole pixels at the display's 2x, so the squares leave no seam.
    let s = 4.5;
    let top = 4.;
    let (before, now) = ((w * 0.25 - 16.5 * s).round(), (w * 0.75 - 16.5 * s).round());
    let inside = |[a, b, d]: [(f32, f32); 3], x: f32, y: f32| {
        let turn = |p: (f32, f32), q: (f32, f32)| (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0);
        let turns = [turn(a, b), turn(b, d), turn(d, a)];
        turns.iter().all(|t| *t >= 0.) || turns.iter().all(|t| *t <= 0.)
    };
    let mut body = String::new();
    for y in 0..32 {
        for x in 0..32 {
            let middle = (x as f32 + 0.5, y as f32 + 0.5);
            let Some((_, colour)) = FACETS.iter().find(|(f, _)| inside(*f, middle.0, middle.1))
            else {
                continue;
            };
            body += &format!(
                "<rect x='{}' y='{}' width='{}' height='{}' fill='#{colour:06x}' \
                 shape-rendering='crispEdges'/>",
                before + x as f32 * s,
                top + y as f32 * s,
                s,
                s,
            );
        }
    }
    for (facet, colour) in FACETS {
        let [a, b, d] = facet.map(|(x, y)| format!("{} {}", now + x * s, top + y * s));
        body += &format!(
            "<path d='M{a}L{b}L{d}Z' fill='#{colour:06x}' stroke='#{colour:06x}' \
             stroke-width='0.5' stroke-linejoin='round'/>"
        );
    }
    let name = |s: &str, x: f32, colour| label(s, x, h - 10., w / 2., false, colour).text_center();
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(svg(w, h, &body))
        .child(name("Before", 0., 0x8e8e93))
        .child(name("Now", w / 2., INK))
        .into_any_element()
}

/// 0.6.0: the achievements lead; next to them the installation, the second biggest news, over the
/// launcher's own update and the frame's smaller load, then the save editor and the fixes.
fn poster_0_6_0() -> Div {
    let achievements = hero(
        Hero {
            at: (0., 0., 6., 4.),
            chart_w: 372.,
            big_px: 160.,
            lead: true,
            unit: "",
            kicker: "New in the game",
            title: "Achievements",
            caption: "Earned in GT Mode, with a notice on the track and a page in the launcher.",
            over: "badges to earn",
            big: "43",
            value: "",
            what: "",
        },
        badges_art(372., hero_chart_h(4., true)),
    );
    let update = card(6., 3., 4., 3.)
        .justify_between()
        .child(copy(
            "Launcher",
            "Automatic updates",
            "Looks for a new version each time it opens.",
        ))
        .child(update_art(cols(4.) - 2. * PAD, 194.))
        .child(foot("In place", "it installs and reopens by itself"));
    let frame = card(10., 3., 2., 3.)
        .justify_between()
        .child(copy(
            "Performance",
            "More room per frame",
            "Less CPU work to draw a race.",
        ))
        .child(budget_art(cols(2.) - 2. * PAD, 128.))
        .child(foot("-28 %", "in New York"));
    let editor = notes(
        0.,
        4.,
        2.,
        SAVE,
        "Save editor",
        "Missions and events",
        &[
            "Driving missions, set by set",
            "Special Condition, by level",
            "All 38 of their prize cars",
            "Prize cars you sold, once more",
        ],
    );
    let fixes = notes(
        3.,
        4.,
        2.,
        BUG,
        "Reliability",
        "Fixes",
        &[
            "Tokyo holds 60 fps at Ultra",
            "No more magenta first frame",
            "The first arrow key no longer stalls",
            "The window shows the newest frame",
        ],
    );
    page(vec![
        achievements,
        install_card(),
        update,
        frame,
        editor,
        fixes,
    ])
}

/// The installation (#401, #402): the reinstall's time leads, and four bars on one time scale show
/// both jumps. Times of an M3 Pro.
fn install_card() -> Div {
    card(6., 0., 6., 3.)
        .flex_row()
        .justify_between()
        .child(
            div()
                .w(px(264.))
                .flex()
                .flex_col()
                .justify_between()
                .child(copy(
                    "Installation",
                    "Much faster installs",
                    "Half the time from scratch. A reinstall only redoes what changed.",
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(6.))
                                .child(text("2.5", 136., 109., FontWeight::SEMIBOLD, c(INK)))
                                .child(text("s", 44., 44., FontWeight::MEDIUM, c(0x8e8e93))),
                        )
                        .child(text(
                            "to reinstall when nothing changed",
                            16.,
                            20.,
                            FontWeight::NORMAL,
                            c(GREY),
                        )),
                ),
        )
        .child(install_art(388.))
}

/// Every achievement's badge (`badges/earned/`, our own vectors), all one size, in rows that make
/// the round shape of a medal.
fn badges_art(w: f32, h: f32) -> AnyElement {
    const ROWS: [usize; 7] = [5, 6, 7, 7, 7, 6, 5];
    const GAP: f32 = 7.;
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../badges/earned");
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("badges/earned")
        .filter_map(|file| {
            let file = file.ok()?.file_name().into_string().ok()?;
            Some(file.strip_suffix(".svg")?.to_string())
        })
        .collect();
    names.sort();
    assert_eq!(
        names.len(),
        ROWS.iter().sum::<usize>(),
        "a badge has no place"
    );
    let step = (w + GAP) / 7.;
    let top = (h - (ROWS.len() as f32 * step - GAP)) / 2.;
    let places = ROWS.iter().enumerate().flat_map(|(row, &count)| {
        let left = (w - (count as f32 * step - GAP)) / 2.;
        (0..count).map(move |n| (left + n as f32 * step, top + row as f32 * step))
    });
    let mut art = div().relative().w(px(w)).h(px(h));
    for (name, (x, y)) in names.iter().zip(places) {
        let bytes = std::fs::read(format!("{folder}/{name}.svg")).expect("badge");
        art = art.child(
            div().absolute().left(px(x)).top(px(y)).child(
                img(Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
                    .size(px(step - GAP))
                    .flex_none(),
            ),
        );
    }
    art.into_any_element()
}

/// The launcher's Home (its own picture, framed on the car) with the notice of a new version over
/// its lower edge: what is ready and the button that installs it.
fn update_art(w: f32, h: f32) -> AnyElement {
    let banner = 68.;
    let window = h - banner / 2. - 6.;
    let photo = w * 1.12;
    // The clip of a parent is square, so the card's colour rounds the picture's corners.
    let (r, b) = (w - 0.5, window - 0.5);
    let frame = format!(
        "<path fill='#ffffff' fill-rule='evenodd' d='M0 0H{w}V{window}H0Z M16.5 .5H{x}A16 16 0 0 1 {r} 16.5V{y}\
         A16 16 0 0 1 {x} {b}H16.5A16 16 0 0 1 .5 {y}V16.5A16 16 0 0 1 16.5 .5Z'/>\
         <rect x='.5' y='.5' width='{}' height='{}' rx='16' fill='none' stroke='#dcdce1'/>",
        w - 1.,
        window - 1.,
        x = r - 16.,
        y = b - 16.,
    );
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .w(px(w))
                .h(px(window))
                .overflow_hidden()
                .child(
                    img(Arc::new(Image::from_bytes(
                        ImageFormat::Webp,
                        HOME.to_vec(),
                    )))
                    .absolute()
                    .left(px((w - photo) / 2.))
                    .top(px(-64.))
                    .w(px(photo))
                    .h(px(photo * 1717. / 3200.)),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .child(svg(w, window, &frame)),
                ),
        )
        .child(
            div()
                .absolute()
                .left(px(24.))
                .bottom_0()
                .w(px(w - 48.))
                .h(px(banner))
                .rounded(px(22.))
                .bg(c(CARD))
                .shadow_lg()
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(14.))
                .child(
                    div()
                        .size(px(48.))
                        .flex_none()
                        .rounded(px(13.))
                        .bg(c(NIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(DOWN, "#ffffff", 26.)),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(text("New version", 19., 24., FontWeight::SEMIBOLD, c(INK)))
                        .child(text(
                            "Ready to install",
                            15.,
                            19.,
                            FontWeight::NORMAL,
                            c(GREY),
                        )),
                )
                .child(
                    div()
                        .px(px(20.))
                        .py(px(10.))
                        .rounded(px(20.))
                        .bg(c(INK))
                        .child(text("Update", 16., 20., FontWeight::SEMIBOLD, c(0xffffff))),
                ),
        )
        .into_any_element()
}

/// Both installations on an M3 Pro, before and after, on one time scale: from scratch (295 and
/// 135 s) and again with nothing changed (118 and 2.5 s). What it takes now is in the accent.
fn install_art(w: f32) -> AnyElement {
    const LONGEST: f32 = 295.;
    const BAR: f32 = 42.;
    let scale = (w - 98.) / LONGEST;
    let bar = |seconds: f32, time: &str, now: bool| {
        let width = (seconds * scale).max(10.);
        let fill = if now { "url(#n)" } else { "#d1d1d6" };
        let body = format!(
            "<defs><linearGradient id='n' x1='0' y1='0' x2='1' y2='0'><stop offset='0' \
             stop-color='#{HOT:06x}'/><stop offset='1' stop-color='#{WARM:06x}'/></linearGradient></defs>\
             <rect x='0' y='0' width='{width}' height='{BAR}' rx='8' fill='{fill}'/>"
        );
        let (weight, colour) = if now {
            (FontWeight::SEMIBOLD, c(INK))
        } else {
            (FontWeight::NORMAL, c(0x8e8e93))
        };
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(svg(width, BAR, &body))
            .child(text(time, 17., 22., weight, colour))
    };
    let pair = |name: &str, gain: &str, before: Div, now: Div| {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .pb(px(4.))
                    .flex()
                    .justify_between()
                    .child(text(name, 16., 20., FontWeight::SEMIBOLD, c(INK)))
                    .child(text(gain, 14., 20., FontWeight::NORMAL, c(GREY))),
            )
            .child(before)
            .child(now)
    };
    div()
        .w(px(w))
        .h_full()
        .flex()
        .flex_col()
        .justify_between()
        .child(pair(
            "First install",
            "2x faster",
            bar(295., "4 min 55 s", false),
            bar(135., "2 min 15 s", true),
        ))
        .child(pair(
            "Reinstall",
            "47x faster",
            bar(118., "1 min 58 s", false),
            bar(2.5, "2.5 s", true),
        ))
        .child(legend(vec![
            (bar_swatch("#d1d1d6"), "Before"),
            (glow_swatch(), "Now, on an M3 Pro"),
        ]))
        .into_any_element()
}

/// The 16.7 ms of a frame as a ring: what the render thread takes of it now, in ink, over what
/// it took before (New York at 2.5x, 6.9 and 5.0 ms, #354).
fn budget_art(w: f32, h: f32) -> AnyElement {
    const FRAME: f32 = 16.7;
    let (cx, cy, r) = (w / 2., h / 2., h / 2. - 8.);
    let round = std::f32::consts::TAU * r;
    let arc = |ms: f32, colour: &str| {
        format!(
            "<circle cx='{cx}' cy='{cy}' r='{r}' stroke='{colour}' stroke-width='14' stroke-linecap='round' \
             stroke-dasharray='{} {round}' transform='rotate(-90 {cx} {cy})'/>",
            ms / FRAME * round
        )
    };
    let body = format!(
        "<circle cx='{cx}' cy='{cy}' r='{r}' stroke='#f0f0f3' stroke-width='14'/>{}{}",
        arc(6.9, "#c7c7cc"),
        arc(5.0, "#1d1d1f")
    );
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(div().absolute().left_0().top_0().child(svg(w, h, &body)))
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(text("5.0 ms", 26., 30., FontWeight::SEMIBOLD, c(INK)))
                .child(text("was 6.9", 13., 16., FontWeight::MEDIUM, c(0x8e8e93))),
        )
        .into_any_element()
}

/// 0.5.0: HDR, bloom, contrast, texture filtering, the area downscale.
fn poster_0_5_0() -> Div {
    let inner = cols(3.) - 2. * PAD;
    let hdr = hero(
        Hero {
            at: (3., 0., 6., 4.),
            chart_w: 320.,
            big_px: 160.,
            lead: true,
            unit: "x",
            kicker: "New output",
            title: "HDR",
            caption: "Headlights, the sun and reflections rise above paper white on an XDR display.",
            over: "brighter than paper white",
            big: "5",
            value: "0.04 ms",
            what: "on the GPU at 1080p",
        },
        hdr_chart(320., hero_chart_h(4., true)),
    );
    let bloom = side(
        0.,
        0.,
        copy(
            "New effect",
            "Bloom",
            "A soft glow around the brightest parts of the frame.",
        ),
        with_legend(
            bloom_art(inner, 124.),
            vec![
                (bar_swatch("#d1d1d6"), "Scene"),
                (bar_swatch("#1d1d1f"), "Light"),
                (glow_swatch(), "Glow"),
            ],
        ),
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
        with_legend(
            contrast_art(inner, 124.),
            vec![
                (line_swatch("#1d1d1f", 3., false), "150 %"),
                (line_swatch("#aeaeb2", 1.5, true), "100 %"),
                (line_swatch("#aeaeb2", 2., false), "50 %"),
            ],
        ),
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
    let work = notes(
        3.,
        4.,
        2.,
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
        2.,
        BUG,
        "Reliability",
        "Fixes",
        &[
            "The window closes without aborting",
            "Large views no longer stall the GPU",
        ],
    );
    page(vec![hdr, bloom, contrast, mip, down, work, fixes])
}

/// 0.4.0: one story, the GPU time of the scene passes, so a wide hero across the top with the
/// quality levels beside it, and four equal cards under them.
fn poster_0_4_0() -> Div {
    let inner = cols(3.) - 2. * PAD;
    let chart_w = 520.;
    let gpu = hero(
        Hero {
            at: (0., 0., 8., 3.),
            chart_w,
            big_px: 160.,
            lead: true,
            unit: "%",
            kicker: "Renderer",
            title: "Lighter on the GPU",
            caption: "Fewer pass breaks, less work per draw.",
            over: "less GPU time at Ultra, 4K",
            big: "27",
            value: "7.30 ms",
            what: "at High, under the 8 ms budget",
        },
        gpu_chart(chart_w, hero_chart_h(3., true)),
    );
    // Beside the hero, so it takes the hero's margins and the top lines of both cards meet.
    let quality = card(8., 0., 4., 3.)
        .p(px(hero_pad(true)))
        .justify_between()
        .child(copy(
            "Settings > Video",
            "Quality levels",
            "Named by quality, each with the size the game is drawn at.",
        ))
        .child(quality_art(cols(4.) - 2. * hero_pad(true), 150.))
        .child(foot("High", "the new default, 3.25x"));
    let ultra = side(
        0.,
        3.,
        copy(
            "New level",
            "Ultra, native 4K",
            "Drawn at 5x, 3200 x 2240, now inside a 60 fps frame.",
        ),
        frame_art(inner, 124.),
        "11.81 ms",
        "of a 16.7 ms frame",
    );
    let slow = side(
        3.,
        3.,
        copy(
            "Diagnostics",
            "Slow seconds logged",
            "Every second under 58 fps is written to the game log.",
        ),
        slow_art(inner, 124.),
        "[slow]",
        "in logs/gt4-run.log",
    );
    let hang = side(
        6.,
        3.,
        copy(
            "Fix",
            "No loading-screen hang",
            "The game froze when the sound and I/O chip ran out of memory.",
        ),
        memory_art(inner),
        "3 → 0",
        "camera modules left in memory",
    );
    // The same shape as the cards beside it: copy, the list where their picture sits, the number.
    let carry = side(
        9.,
        3.,
        copy(
            "Updating",
            "Your settings carry over",
            "The old resolutions map onto the new levels.",
        ),
        list(&[
            "1080p becomes Standard",
            "1440p and 4K become High",
            "MetalFX is its own switch",
            "Memory card and quick-saves kept",
        ])
        .into_any_element(),
        "Automatic",
        "on the first launch",
    );
    page(vec![gpu, quality, ultra, slow, hang, carry])
}

/// 0.4.0 hero: GPU ms per frame on Tokyo R246 at each quality, as thin bars in the HDR chart's
/// manner: 0.3.0 in grey over 0.4.0 in the gradient, against the 8 ms budget and the 16.7 ms frame.
fn gpu_chart(w: f32, h: f32) -> AnyElement {
    const DATA: [(&str, &str, f32, f32); 3] = [
        ("Standard", "2.5x", 7.70, 6.80),
        ("High", "3.25x", 8.08, 7.30),
        ("Ultra", "5x", 16.16, 11.81),
    ];
    let max = 18.;
    let top = 34.;
    let bar = 8.;
    // The series legend sits under the bars, out of the way of the budget and 60 fps labels.
    let foot = 28.;
    let row_h = (h - top - foot) / 3.;
    let vcol = 76.;
    let x_of = |ms: f32| ms / max * (w - vcol);
    let mut body = format!(
        "<defs><linearGradient id='g' gradientUnits='userSpaceOnUse' x1='0' y1='0' x2='{w}' y2='0'>\
         <stop offset='0' stop-color='#{HOT:06x}'/><stop offset='0.55' stop-color='#{WARM:06x}'/>\
         <stop offset='1' stop-color='#{BRIGHT:06x}'/></linearGradient></defs>"
    );
    for ms in [8., 16.7] {
        let x = x_of(ms);
        body += &format!(
            "<line x1='{x}' y1='{}' x2='{x}' y2='{}' stroke='#ffffff' stroke-opacity='0.4' stroke-width='1.25' \
             stroke-dasharray='3 5'/>",
            top - 8.,
            h - foot
        );
    }
    let mut labels = Vec::new();
    for (i, (name, scale, before, after)) in DATA.iter().enumerate() {
        let y0 = top + i as f32 * row_h + 34.;
        for (y, ms, fill) in [
            (y0, *before, "#3a3a3d".to_string()),
            (y0 + bar + 8., *after, "url(#g)".to_string()),
        ] {
            body += &format!(
                "<rect x='0' y='{y}' width='{}' height='{bar}' rx='{}' fill='#ffffff' fill-opacity='0.05'/>\
                 <rect x='0' y='{y}' width='{}' height='{bar}' rx='{}' fill='{fill}'/>",
                w - vcol,
                bar / 2.,
                x_of(ms),
                bar / 2.
            );
        }
        labels.push(
            div()
                .absolute()
                .left_0()
                .top(px(y0 - 30.))
                .flex()
                .items_end()
                .gap(px(8.))
                .child(text(name, 15., 20., FontWeight::MEDIUM, c(0xd1d1d6)))
                .child(text(scale, 13., 17., FontWeight::NORMAL, c(0x636366))),
        );
        labels.push(div().absolute().right_0().top(px(y0 - 4.)).child(text(
            &format!("{before:.2}"),
            12.,
            15.,
            FontWeight::MEDIUM,
            c(0x8e8e93),
        )));
        labels.push(
            div()
                .absolute()
                .right_0()
                .top(px(y0 + bar + 4.))
                .child(text(
                    &format!("{after:.2} ms"),
                    12.,
                    15.,
                    FontWeight::SEMIBOLD,
                    c(0xf5f5f7),
                )),
        );
    }
    let line_label = |ms: f32, s: &str| {
        div()
            .absolute()
            .right(px(w - x_of(ms) + 6.))
            .top(px(top - 30.))
            .child(text(s, 13., 16., FontWeight::MEDIUM, c(0x8e8e93)))
    };
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(div().absolute().left_0().top_0().child(svg(w, h, &body)))
        .children(labels)
        .child(
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .flex()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(bar_swatch("#3a3a3d"))
                        .child(text("0.3.0", 13., 16., FontWeight::MEDIUM, c(0xa1a1a6))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(glow_swatch())
                        .child(text("0.4.0", 13., 16., FontWeight::MEDIUM, c(0xf5f5f7))),
                ),
        )
        .child(line_label(8., "Budget  8 ms"))
        .child(line_label(16.7, "60 fps"))
        .into_any_element()
}

/// The `[slow]` log (#294), as one dial: the second's frame rate, its marker fallen into the
/// zone under 58 fps. The footer says where such a second is written. The fps is drawn, not taken
/// from a run.
fn slow_art(w: f32, h: f32) -> AnyElement {
    const FPS: f32 = 46.8;
    // 40 fps at the left end, 60 at the right.
    let r = (h - 14.).min(w / 2. - 30.);
    let (cx, cy) = (w / 2., h - 6.);
    let ang = |fps: f32| (180. - (fps - 40.) / 20. * 180.).to_radians();
    let pt = |a: f32, rr: f32| (cx + rr * a.cos(), cy - rr * a.sin());
    let arc = |from: f32, to: f32, colour: &str| {
        let ((x1, y1), (x2, y2)) = (pt(ang(from), r), pt(ang(to), r));
        format!(
            "<path d='M{x1:.2} {y1:.2} A{r} {r} 0 0 1 {x2:.2} {y2:.2}' stroke='{colour}' \
             stroke-width='12' stroke-linecap='round'/>"
        )
    };
    // The slow zone in a pale red, the smooth zone in grey, the marker on the rim.
    let mut body = arc(40., 57.3, "#ffd6de") + &arc(58.7, 60., "#d1d1d6");
    let (mx, my) = pt(ang(FPS), r);
    body += &format!(
        "<circle cx='{mx:.2}' cy='{my:.2}' r='9' fill='#{HOT:06x}' stroke='#ffffff' stroke-width='3'/>"
    );
    let (lx, ly) = pt(ang(58.), r + 18.);
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(div().absolute().left_0().top_0().child(svg(w, h, &body)))
        .child(
            div()
                .absolute()
                .left(px(cx - 60.))
                .w(px(120.))
                .bottom(px(4.))
                .flex()
                .flex_col()
                .items_center()
                .child(text("46.8", 34., 36., FontWeight::SEMIBOLD, c(INK)))
                .child(text("fps", 12., 14., FontWeight::MEDIUM, c(0x8e8e93))),
        )
        .child(
            div()
                .absolute()
                .left(px(lx - 4.))
                .top(px(ly - 8.))
                .child(text("58", 12., 14., FontWeight::SEMIBOLD, c(0x8e8e93))),
        )
        .into_any_element()
}

/// Quality levels: one circle drawn at each level's pixel density, so the step from coarse to
/// smooth is what the eye sees. The cells across a tile follow the levels' scales (2.5x, 3.25x,
/// 5x); the true outline sits faintly over the pixels. High, the default, is drawn in ink.
fn quality_art(w: f32, h: f32) -> AnyElement {
    const LEVELS: [(&str, &str, f32, bool); 3] = [
        ("Standard", "1600 x 1120", 7., false),
        ("High", "2080 x 1456", 9., true),
        ("Ultra", "3200 x 2240", 14., false),
    ];
    let label_h = 40.;
    let t = (h - label_h).min((w - 2. * 20.) / 3.);
    let mut row = div().flex().justify_between().w(px(w));
    for (name, res, n, main) in LEVELS {
        let cell = t / n;
        let (cx, cy, r) = (t * 0.5, t * 0.5, t * 0.36);
        let ink = if main { "#1d1d1f" } else { "#aeaeb2" };
        let mut body = format!("<rect width='{t}' height='{t}' rx='10' fill='#f5f5f7'/>");
        for i in 0..n as usize {
            for j in 0..n as usize {
                let (x, y) = (i as f32 * cell, j as f32 * cell);
                let (px_, py_) = (x + cell / 2. - cx, y + cell / 2. - cy);
                if px_ * px_ + py_ * py_ <= r * r {
                    body += &format!(
                        "<rect x='{x}' y='{y}' width='{cell}' height='{cell}' fill='{ink}' \
                         stroke='#f5f5f7' stroke-width='0.75'/>"
                    );
                }
            }
        }
        body += &format!(
            "<circle cx='{cx}' cy='{cy}' r='{r}' stroke='#ff375f' stroke-width='1.25' \
             stroke-dasharray='3 3'/>"
        );
        row = row.child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(svg(t, t, &body))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(text(
                            name,
                            14.,
                            17.,
                            if main {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            },
                            if main { c(INK) } else { c(GREY) },
                        ))
                        .child(text(res, 12., 15., FontWeight::NORMAL, c(0x8e8e93))),
                ),
        );
    }
    row.into_any_element()
}

/// Ultra: a display showing what the level is, native 4K (its drawing size under it) with a
/// 60 fps badge; the footer gives the frame time that earns the badge.
fn frame_art(w: f32, h: f32) -> AnyElement {
    let stand = 16.;
    let sh = h - stand;
    let sw = (sh * 1.6).min(w);
    let x0 = (w - sw) / 2.;
    let body = format!(
        "<rect x='{x0}' y='0' width='{sw}' height='{sh}' rx='12' fill='#{INK:06x}'/>\
         <rect x='{}' y='{sh}' width='20' height='{}' fill='#aeaeb2'/>\
         <rect x='{}' y='{}' width='64' height='4' rx='2' fill='#aeaeb2'/>",
        w / 2. - 10.,
        stand - 4.,
        w / 2. - 32.,
        h - 4.
    );
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(div().absolute().left_0().top_0().child(svg(w, h, &body)))
        .child(
            div()
                .absolute()
                .left(px(x0))
                .w(px(sw))
                .top_0()
                .h(px(sh))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .pt(px(14.))
                .child(text("4K", 40., 42., FontWeight::SEMIBOLD, c(0xf5f5f7)))
                .child(text(
                    "3200 x 2240",
                    11.,
                    14.,
                    FontWeight::MEDIUM,
                    c(0x8e8e93),
                )),
        )
        .child(
            div()
                .absolute()
                .left(px(x0 + sw - 60.))
                .top(px(8.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(8.))
                .bg(c(HOT))
                .child(text("60 fps", 11., 14., FontWeight::SEMIBOLD, c(0xffffff))),
        )
        .into_any_element()
}

/// The loading hang (#306) as two memory bars, one per version, like a storage bar. At boot the
/// game loads the EyeToy camera module three times to look for a camera; 0.3.0 never unloaded
/// those copies, so the IOP's memory was full and a later load froze the game. 0.4.0 unloads
/// them, so the space stays free. Proportions are drawn, not measured.
fn memory_art(w: f32) -> AnyElement {
    const GAME: f32 = 0.7;
    const COPY: f32 = 0.1;
    let bar_h = 22.;
    let gap = 3.;
    let row = |version: &str, status: &str, status_c: u32, copies: usize| {
        let game_w = w * GAME;
        let mut body =
            format!("<rect x='0' y='0' width='{game_w}' height='{bar_h}' rx='6' fill='#d1d1d6'/>");
        let mut x = game_w + gap;
        let copy_w = w * COPY - gap;
        for _ in 0..copies {
            body += &format!(
                "<rect x='{x}' y='0' width='{copy_w}' height='{bar_h}' rx='4' fill='#{HOT:06x}'/>"
            );
            x += copy_w + gap;
        }
        if x < w {
            body += &format!(
                "<rect x='{}' y='0.75' width='{}' height='{}' rx='6' stroke='#aeaeb2' \
                 stroke-width='1.5' stroke-dasharray='3 3'/>",
                x + 0.75,
                w - x - 1.5,
                bar_h - 1.5
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(text(version, 13., 16., FontWeight::SEMIBOLD, c(INK)))
                    .child(text(status, 13., 16., FontWeight::SEMIBOLD, c(status_c))),
            )
            .child(svg(w, bar_h, &body))
    };
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(row("0.3.0", "Full, froze", HOT, 3))
        .child(row("0.4.0", "Room to spare", GREY, 0))
        .child(legend(vec![
            (bar_swatch("#d1d1d6"), "Game"),
            (bar_swatch(&format!("#{HOT:06x}")), "Camera module copy"),
            (line_swatch("#aeaeb2", 1.5, true), "Free"),
        ]))
        .into_any_element()
}

struct Poster {
    version: String,
}

impl Render for Poster {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match self.version.as_str() {
            "0.4.0" => poster_0_4_0(),
            "0.5.0" => poster_0_5_0(),
            "0.6.0" => poster_0_6_0(),
            "0.7.0" => poster_0_7_0(),
            other => page(vec![]).child(text(
                &format!("No poster for {other}"),
                30.,
                36.,
                FontWeight::SEMIBOLD,
                c(INK),
            )),
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let version = args.next().unwrap_or_else(|| "0.7.0".to_string());
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(15);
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
            |_, cx| cx.new(|_| Poster { version }),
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
