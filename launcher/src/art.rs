//! The studio photographs behind the screens, embedded in the binary: Home shows the front
//! three-quarter view, the secondary screens show the profile or the rear in their header.
//!
//! The photos sit on a flat #f1f1f1 backdrop, which is the launcher's background colour, so
//! they blend into the window without a frame.

use std::sync::{Arc, OnceLock};

use gpui::{Image, ImageFormat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Photo {
    /// Front three-quarter view, for Home.
    Front,
    /// Side profile, for Settings and the memory card.
    Side,
    /// Rear three-quarter view, for Controls and the preparation.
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
