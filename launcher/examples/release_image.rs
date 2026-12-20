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
    let version = args.next().unwrap_or_else(|| "0.5.0".to_string());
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
