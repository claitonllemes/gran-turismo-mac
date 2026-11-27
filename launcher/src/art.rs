//! The studio photographs behind the screens, embedded in the binary: Home shows the front
//! three-quarter view, the secondary screens show the profile or the rear in their header.
//!
//! The Gran Turismo series logo (`gt-logo.svg`, from Wikimedia Commons: public domain as a
//! text logo, trademark of Polyphony Digital and Sony Interactive Entertainment) heads Home and
//! leads back to it from the other screens. Its two bars use the app icon's blue (#0c00b1) and
//! red (#f20000) instead of the Commons file's, so the logo and the Dock icon match.
//!
//! `assets/extra/` keeps three close-ups of the same car (door and front wheel, tail light,
//! rear wheel) that no screen uses yet; they are not embedded.
//!
//! The photos sit on a flat #f1f1f1 backdrop, which is the launcher's background colour, so
//! they blend into the window without a frame.

use std::sync::{Arc, OnceLock};

use gpui::{Image, ImageFormat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Photo {
    /// Front three-quarter view, for Home.
    Front,
    /// Side profile, for Settings.
    Side,
    /// Rear three-quarter view, for the Controls section and the preparation.
    Rear,
}

const BYTES: [&[u8]; 3] = [
    include_bytes!("../assets/home.webp"),
    include_bytes!("../assets/settings.webp"),
    include_bytes!("../assets/controls.webp"),
];

/// The decoded-once handle of a photo; GPUI caches the decoded image by the handle's id, so
/// the bytes are not decoded again on each frame.
pub fn image(photo: Photo) -> Arc<Image> {
    static IMAGES: OnceLock<[Arc<Image>; 3]> = OnceLock::new();
    let images = IMAGES.get_or_init(|| {
        BYTES.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())))
    });
    images[photo as usize].clone()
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
