use horizon_cosmetics::mark::MARK;
use image::{Rgba, RgbaImage};

const CELL: u32 = 8;
const SPACE: u32 = 3;
pub(super) const TALL: u32 = CELL + 2;
const TEXT: u32 = CELL + 2;
const BEHIND: Rgba<u8> = Rgba([0, 0, 0, 0x3F]);

pub(super) struct Tag {
    pub picture: RgbaImage,
    pub middle: f32,
}

fn glyph(font: &RgbaImage, letter: char) -> Option<(u32, u32, u32)> {
    let code = u32::from(letter);
    if !letter.is_ascii() || letter.is_ascii_control() {
        return None;
    }
    let (left, top) = (code % 16 * CELL, code / 16 * CELL);
    let inked = |x: &u32| (0..CELL).any(|y| font.get_pixel(left + x, top + y).0[3] > 0);
    match (0..CELL).rev().find(inked) {
        Some(last) => Some((left, top, last + 1)),
        None => (letter == ' ').then_some((left, top, SPACE)),
    }
}

pub(super) fn tag(font: &RgbaImage, name: &str, pixel: u32) -> Option<Tag> {
    if font.dimensions() != (16 * CELL, 16 * CELL) || name.is_empty() {
        return None;
    }
    let letters: Vec<_> = name
        .chars()
        .map(|c| glyph(font, c))
        .collect::<Option<_>>()?;
    let wide: u32 = letters.iter().map(|(_, _, wide)| wide + 1).sum();
    let mut out = RgbaImage::new((TEXT + wide) * pixel, TALL * pixel);
    let mut fill = |x: u32, y: u32, w: u32, h: u32, Rgba([r, g, b, a]): Rgba<u8>| {
        for y in y * pixel..(y + h) * pixel {
            for x in x * pixel..(x + w) * pixel {
                out.put_pixel(x, y, Rgba([b, g, r, a]));
            }
        }
    };
    fill(TEXT - 1, 0, wide + 1, TALL, BEHIND);
    for (x, y, w, h, argb) in MARK {
        let [a, r, g, b] = argb.to_be_bytes();
        fill(
            x.into(),
            u32::from(y) + 1,
            w.into(),
            h.into(),
            Rgba([r, g, b, a]),
        );
    }
    let mut at = TEXT;
    for (left, top, wide) in letters {
        for (x, y) in (0..CELL).flat_map(|y| (0..wide).map(move |x| (x, y))) {
            if font.get_pixel(left + x, top + y).0[3] > 0 {
                fill(at + x, y + 1, 1, 1, Rgba([255; 4]));
            }
        }
        at += wide + 1;
    }
    Some(Tag {
        picture: out,
        middle: (TEXT as f32 + wide as f32 / 2.) * pixel as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> RgbaImage {
        let mut font = RgbaImage::new(128, 128);
        for (letter, wide) in [('A', 5), ('i', 1), ('_', 6)] {
            let code = u32::from(letter);
            for x in 0..wide {
                font.put_pixel(code % 16 * 8 + x, code / 16 * 8 + 3, Rgba([255; 4]));
            }
        }
        font
    }

    #[test]
    fn letters_take_their_own_width_and_the_mark_stands_outside_the_box() {
        let Tag { picture, middle } = tag(&font(), "Ai_", 1).unwrap();
        assert_eq!(picture.dimensions(), (10 + 6 + 2 + 7, 10));
        assert_eq!(middle, 10. + 15. / 2.);
        let row: String = (0..picture.width())
            .map(|x| match picture.get_pixel(x, 4).0 {
                [255, 255, 255, 255] => '#',
                [0, 0, 0, 0x3F] => '-',
                [_, _, _, 0] => ' ',
                _ => '?',
            })
            .collect();
        assert_eq!(row, "  #  #   -#####-#-######-");
    }

    #[test]
    fn it_grows_by_whole_pixels() {
        let (one, three) = (tag(&font(), "iA", 1), tag(&font(), "iA", 3));
        let (one, three) = (one.unwrap(), three.unwrap());
        assert_eq!(three.middle, 3. * one.middle);
        for (x, y, colour) in three.picture.enumerate_pixels() {
            assert_eq!(colour, one.picture.get_pixel(x / 3, y / 3));
        }
    }

    #[test]
    fn a_name_the_font_lacks_is_left_to_the_launchers_own() {
        for name in ["", "B", "\u{e9}", "A\n"] {
            assert!(tag(&font(), name, 2).is_none(), "{name:?}");
        }
        assert!(tag(&RgbaImage::new(64, 64), "A", 2).is_none());
    }
}
