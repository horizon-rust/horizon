//! Sculk, a server host that sponsors Horizon (Ludovic, 2026-10-26): its card on the Servers
//! page, built like the one on playhorizon.dev: live text and buttons beside two pictures, which
//! are in the binary, never fetched. "Get my server" opens Sculk's page in the browser. A "Partner"
//! label says it is an ad. After `SEEN_BEFORE_HIDE` seconds on screen a "Hide" appears, and hiding
//! it puts it away for good.
use gpui::{img, prelude::*, px, Image, ImageFormat, Img};
use std::sync::{Arc, LazyLock};

pub const URL: &str = horizon_addresses::HOSTING_PARTNER;
/// Sculk's discount code for Horizon players.
pub const CODE: &str = "HORIZON15";

/// How long the launcher runs, counted over every start, before a "Hide" shows beside the partner
/// banner's label: long enough to be seen, then the player may put it away for good.
pub const SEEN_BEFORE_HIDE: u64 = 180;

struct Picture {
    #[cfg_attr(not(test), allow(dead_code))]
    bytes: &'static [u8],
    width: f32,
    height: f32,
    image: LazyLock<Arc<Image>>,
}

macro_rules! picture {
    ($file:literal, $width:literal, $height:literal) => {
        Picture {
            bytes: include_bytes!($file),
            width: $width,
            height: $height,
            image: LazyLock::new(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Webp,
                    include_bytes!($file).to_vec(),
                ))
            }),
        }
    };
}

static WORDMARK: Picture = picture!("../assets/sculk-wordmark.webp", 751., 164.);
static CHARACTERS: Picture = picture!("../assets/steve-alex-wolf.webp", 575., 450.);

fn shown(picture: &Picture, high: f32) -> Img {
    img(picture.image.clone())
        .w(px(high * picture.width / picture.height))
        .h(px(high))
}

/// Sculk's name, `high` tall.
pub fn wordmark(high: f32) -> Img {
    shown(&WORDMARK, high)
}

/// The players and their wolf, `high` tall.
pub fn characters(high: f32) -> Img {
    shown(&CHARACTERS, high)
}

#[cfg(test)]
mod tests {
    use super::{CHARACTERS, WORDMARK};

    #[test]
    fn the_bundled_pictures_decode() {
        for picture in [&WORDMARK, &CHARACTERS] {
            let decoded =
                image::load_from_memory_with_format(picture.bytes, image::ImageFormat::WebP)
                    .expect("the picture is a WebP");
            assert_eq!(
                (decoded.width(), decoded.height()),
                (picture.width as u32, picture.height as u32)
            );
        }
    }
}
