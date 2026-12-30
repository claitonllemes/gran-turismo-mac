//! The studio photographs behind the screens, embedded in the binary: Home cross-fades between
//! the front and the rear three-quarter views, Settings shows the rear in its header, whatever
//! the section. Achievements shows it larger.
//!
//! The Gran Turismo series logo (`gt-logo.svg`, from Wikimedia Commons: public domain as a
//! text logo, trademark of Polyphony Digital and Sony Interactive Entertainment) heads Home and
//! leads back to it from the other screens. Its two bars use the app icon's blue (#0c00b1) and
//! red (#f20000) instead of the Commons file's, so the logo and the Dock icon match.
//!
//! Controls draws the controller as a cut-out photo, `assets/xbox-one.webp` (1500 x 1048, WebP
//! quality 90 with an alpha channel, #218): the photo is shown at 640 points wide, which is
//! 2.3x, and its backdrop is transparent, so it sits on the white panel. The backdrop was removed
//! by a flood fill from the photo's border (the one-off tool is in the history of #218).
//!
//! Both photos are upscales of the originals (front 5600 x 3004, rear 4705 x 2553) brought down
//! to 3200 px wide, WebP quality 85 (#176): a photo covers Home's window, so at Retina 2x it
//! stays sharp up to a window about 860 points tall, which takes in the default 1040 x 680
//! window and most windowed sizes, for about 100 KB each in the binary and 22 MB once decoded.
//!
//! The photos sit on a flat #f1f1f1 backdrop, which is the launcher's background colour, so
//! they blend into the window without a frame.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use gpui::{Image, ImageFormat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Photo {
    /// Front three-quarter view, for Home.
    Front,
    /// Rear three-quarter view, for Home, the Settings header and Achievements.
    Rear,
}

/// The rear photo's width over its height (3200 x 1737).
pub const REAR_ASPECT: f32 = 3200. / 1737.;

const BYTES: [&[u8]; 2] = [
    include_bytes!("../assets/home.webp"),
    include_bytes!("../assets/settings.webp"),
];

/// The decoded-once handle of a photo; GPUI caches the decoded image by the handle's id, so
/// the bytes are not decoded again on each frame.
pub fn image(photo: Photo) -> Arc<Image> {
    static IMAGES: OnceLock<[Arc<Image>; 2]> = OnceLock::new();
    let images = IMAGES.get_or_init(|| {
        BYTES.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())))
    });
    images[photo as usize].clone()
}

/// The Xbox One controller's photo for Controls, with a transparent backdrop (#218).
pub fn xbox_one() -> Arc<Image> {
    static XBOX: OnceLock<Arc<Image>> = OnceLock::new();
    XBOX.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Webp,
            include_bytes!("../assets/xbox-one.webp").to_vec(),
        ))
    })
    .clone()
}

/// The PS5 DualSense's photo for Controls, with a transparent backdrop (#219).
pub fn ps5() -> Arc<Image> {
    static PS5: OnceLock<Arc<Image>> = OnceLock::new();
    PS5.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Webp,
            include_bytes!("../assets/ps5.webp").to_vec(),
        ))
    })
    .clone()
}

/// The logo's width over its height, from the SVG's own size (585 x 191).
pub const LOGO_ASPECT: f32 = 585.019 / 191.0043;

/// The series logo in colour. GPUI rasterises an SVG image once, at twice its own size, which
/// stays sharp at the sizes the launcher draws it.
pub fn logo() -> Arc<Image> {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    LOGO.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/gt-logo.svg").to_vec(),
        ))
    })
    .clone()
}

/// The series logo all in white, for dark backgrounds such as the memory card's label recess
/// (`assets/gt-logo-white.svg`, the colour logo with every fill set to white).
pub fn logo_white() -> Arc<Image> {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    LOGO.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/gt-logo-white.svg").to_vec(),
        ))
    })
    .clone()
}

/// The icons of Settings and Career (Lucide, ISC licence, `assets/icons/`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Video,
    Controls,
    Card,
    Game,
    Support,
    Back,
    Collapse,
    Expand,
    /// The open and the closed state of a panel that folds, such as Video's Advanced.
    Open,
    Closed,
    /// Beside an option's name: its explanation is in the tooltip.
    Info,
    /// The chosen entry of a menu.
    Check,
    /// Video's and Memory card's Advanced panels.
    Sliders,
    /// Memory card's Backups panel.
    History,
    /// Memory card's Saves panel.
    Save,
    /// Support's Tools panel.
    Wrench,
    /// Video's Quality panel.
    Scan,
    /// Controls' Keyboard panel.
    Keyboard,
    /// Support's Logs panel.
    Logs,
    /// The PS2 face buttons, drawn in one family for Controls (#218).
    Ps2Cross,
    Ps2Circle,
    Ps2Square,
    Ps2Triangle,
    /// The D-pad's four directions.
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    /// A controller button with no PS2 button.
    Minus,
    /// Video's Effects panel (#252).
    Sparkles,
    /// The Career page: what a day of the diary, a car or an event is.
    Race,
    Mission,
    License,
    Prize,
    Bought,
    Sold,
    Dealer,
    Used,
    Trophy,
    Car,
    Money,
    Points,
    Director,
    Practice,
    Days,
    Summary,
    Search,
    Special,
    Speed,
}

/// The colours an icon is drawn in: an image cannot take the text colour, so each colour is its
/// own rasterised copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shade {
    /// The resting sidebar items, #7c7c7c like the muted text.
    Muted,
    /// The open section, on the ink pill.
    White,
    /// Near-black like the text, for a mark that must stand out (a menu's check).
    Ink,
}

const ICONS: [&str; 48] = [
    include_str!("../assets/icons/monitor.svg"),
    include_str!("../assets/icons/gamepad-2.svg"),
    include_str!("../assets/icons/memory-stick.svg"),
    include_str!("../assets/icons/disc-3.svg"),
    include_str!("../assets/icons/life-buoy.svg"),
    include_str!("../assets/icons/chevron-left.svg"),
    include_str!("../assets/icons/panel-left-close.svg"),
    include_str!("../assets/icons/panel-left-open.svg"),
    include_str!("../assets/icons/chevron-down.svg"),
    include_str!("../assets/icons/chevron-right.svg"),
    include_str!("../assets/icons/info.svg"),
    include_str!("../assets/icons/check.svg"),
    include_str!("../assets/icons/sliders-horizontal.svg"),
    include_str!("../assets/icons/history.svg"),
    include_str!("../assets/icons/save.svg"),
    include_str!("../assets/icons/wrench.svg"),
    include_str!("../assets/icons/scan.svg"),
    include_str!("../assets/icons/keyboard.svg"),
    include_str!("../assets/icons/file-text.svg"),
    include_str!("../assets/icons/ps2-cross.svg"),
    include_str!("../assets/icons/ps2-circle.svg"),
    include_str!("../assets/icons/ps2-square.svg"),
    include_str!("../assets/icons/ps2-triangle.svg"),
    include_str!("../assets/icons/arrow-up.svg"),
    include_str!("../assets/icons/arrow-down.svg"),
    include_str!("../assets/icons/arrow-left.svg"),
    include_str!("../assets/icons/arrow-right.svg"),
    include_str!("../assets/icons/minus.svg"),
    include_str!("../assets/icons/sparkles.svg"),
    include_str!("../assets/icons/flag.svg"),
    include_str!("../assets/icons/target.svg"),
    include_str!("../assets/icons/id-card.svg"),
    include_str!("../assets/icons/gift.svg"),
    include_str!("../assets/icons/key-round.svg"),
    include_str!("../assets/icons/hand-coins.svg"),
    include_str!("../assets/icons/store.svg"),
    include_str!("../assets/icons/tag.svg"),
    include_str!("../assets/icons/trophy.svg"),
    include_str!("../assets/icons/car-front.svg"),
    include_str!("../assets/icons/coins.svg"),
    include_str!("../assets/icons/star.svg"),
    include_str!("../assets/icons/headset.svg"),
    include_str!("../assets/icons/gauge.svg"),
    include_str!("../assets/icons/list.svg"),
    include_str!("../assets/icons/book-open.svg"),
    include_str!("../assets/icons/search.svg"),
    include_str!("../assets/icons/mountain.svg"),
    include_str!("../assets/icons/timer.svg"),
];

/// An icon in a shade, built once: the SVG's `currentColor` becomes the shade's colour.
pub fn icon(icon: Icon, shade: Shade) -> Arc<Image> {
    const SHADES: usize = 3;
    static CACHE: [OnceLock<Arc<Image>>; SHADES * ICONS.len()] =
        [const { OnceLock::new() }; SHADES * ICONS.len()];
    CACHE[icon as usize * SHADES + shade as usize]
        .get_or_init(|| {
            let colour = match shade {
                Shade::Muted => "#7c7c7c",
                Shade::White => "#ffffff",
                Shade::Ink => "#161616",
            };
            let svg = ICONS[icon as usize].replace("currentColor", colour);
            Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
        })
        .clone()
}

/// The circuit's width over its height (560 x 336).
pub const CIRCUIT_ASPECT: f32 = 560. / 336.;

/// The wireframes at the top of the Career page, a circuit for each section: Cars, Events and Diary.
pub fn circuit(section: usize) -> Arc<Image> {
    static CIRCUITS: OnceLock<[Arc<Image>; 3]> = OnceLock::new();
    let circuits = CIRCUITS.get_or_init(|| {
        [
            include_str!("../assets/circuit-cars.svg"),
            include_str!("../assets/circuit-events.svg"),
            include_str!("../assets/circuit-diary.svg"),
        ]
        .map(|svg| Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into())))
    });
    circuits[section].clone()
}

/// The gear that opens Settings from Home (Lucide's "settings", ISC licence).
pub fn gear() -> Arc<Image> {
    static GEAR: OnceLock<Arc<Image>> = OnceLock::new();
    GEAR.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/gear.svg").to_vec(),
        ))
    })
    .clone()
}

/// The trophy that opens the achievements from Home (Lucide's "trophy", ISC licence).
pub fn trophy() -> Arc<Image> {
    static TROPHY: OnceLock<Arc<Image>> = OnceLock::new();
    TROPHY
        .get_or_init(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../assets/trophy.svg").to_vec(),
            ))
        })
        .clone()
}

/// The book that opens the career from Home (Lucide's "book-open", ISC licence).
pub fn book() -> Arc<Image> {
    static BOOK: OnceLock<Arc<Image>> = OnceLock::new();
    BOOK.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/book.svg").to_vec(),
        ))
    })
    .clone()
}

/// Each achievement's id with its badge in its level's finish and in gray, from `badges/` (#381).
macro_rules! badges {
    ($($id:literal)*) => {
        &[$((
            $id,
            [
                include_str!(concat!("../../badges/earned/", $id, ".svg")),
                include_str!(concat!("../../badges/not-earned/", $id, ".svg")),
            ],
        )),*]
    };
}

const BADGES: &[(&str, [&str; 2])] = badges! {
    "first-keys"
    "bronze-license"
    "silver-license"
    "gold-license"
    "strong-coffee"
    "first-mission"
    "mission-underway"
    "mission-accomplished"
    "world-champion"
    "king-of-formula"
    "the-long-road"
    "getting-serious"
    "halfway-there"
    "legendary"
    "first-steps"
    "professional"
    "no-limits"
    "rising-sun"
    "route-66"
    "old-continent"
    "mud-on-the-tires"
    "off-the-road"
    "rally-master"
    "french-style"
    "muscle-car"
    "tea-time"
    "autobahn"
    "made-in-japan"
    "around-the-world"
    "all-nighter"
    "insomnia"
    "factory-fresh"
    "featherweight"
    "museum-piece"
    "first-love"
    "used-and-abused"
    "sloppy-owner"
    "last-to-first"
    "spec-sheet"
    "300-club"
    "400-club"
    "blink-of-an-eye"
    "timeline"
    "bloodline"
    "raw-power"
    "collector"
    "out-of-space"
    "private-dealership"
    "shadows-of-le-mans"
    "nothing-left-to-prove"
};

/// The size a badge's file gives itself.
const BADGE_FILE: &str = r#"width="256" height="256" viewBox="0 0 256 256">"#;
/// The sizes it is drawn at here, in the list and on the stage. GPUI decodes an SVG at twice its size, so the 49 of the
/// list stay small (50 KB each at 56), and a stage one (1.3 MB at 288) is decoded only when it is chosen.
const BADGE_DRAWN: [u32; 2] = [56, 288];
/// Behind a gray badge, white too faint to see (1/255): without it the clear pixels around the badge are black, and
/// scaling mixes them into a dark fringe.
const BADGE_CLEAR: &str = r##"<rect width="256" height="256" fill="#fff" fill-opacity="0.004"/>"##;

/// An achievement's badge, earned or not, for a row of the list or `large`, for the stage.
pub fn badge(id: &str, earned: bool, large: bool) -> Arc<Image> {
    static IMAGES: OnceLock<HashMap<&str, [[Arc<Image>; 2]; 2]>> = OnceLock::new();
    let images = IMAGES.get_or_init(|| {
        let image = |svg: &str, behind: &str, size: u32| {
            let head = format!(r#"width="{size}" height="{size}" viewBox="0 0 256 256">{behind}"#);
            let svg = svg.replacen(BADGE_FILE, &head, 1);
            Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
        };
        BADGES
            .iter()
            .map(|(id, [earned, gray])| {
                let sizes = BADGE_DRAWN
                    .map(|size| [image(earned, "", size), image(gray, BADGE_CLEAR, size)]);
                (*id, sizes)
            })
            .collect()
    });
    images[id][usize::from(large)][usize::from(!earned)].clone()
}

/// The memory card drawn for the Memory card section (`assets/memory-card.svg`, an original
/// drawing). Its SVG is 240 x 320, so GPUI's 2x raster stays sharp at 120 x 160 points.
pub fn memory_card() -> Arc<Image> {
    static CARD: OnceLock<Arc<Image>> = OnceLock::new();
    CARD.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/memory-card.svg").to_vec(),
        ))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_achievement_on_the_page_has_its_badge() {
        for a in &crate::achievements::CATALOGUE.achievements {
            for large in [false, true] {
                let [earned, gray] = [true, false].map(|earned| badge(a.id, earned, large).id());
                assert_ne!(earned, gray, "{}", a.id);
            }
        }
        for (id, files) in BADGES {
            for svg in files {
                assert!(svg.contains(BADGE_FILE), "{id}");
            }
        }
    }
}
