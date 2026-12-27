//! `minecraft:gui` as seen by a pack's `GUI_TEXTURED` shader. The shared Horizon atlas
//! (fonts, items, dynamic slots, etc.) is still the native fallback, not the shader's `Sampler0`.
use super::{HudAtlas, HudBatch, Rect, TextureFlags, atlas_bytes, atlas_limit, gui_id, pictures};
use crate::sprites::SpriteAnimation;
use std::{collections::HashMap, sync::Arc};

const MISSING: &str = "missingno";
// The GUI atlas uses mip level 0 and nearest sampling; Stitcher adds one texel on each side.
pub(super) const PADDING: u32 = 1;

pub(super) struct PackSpriteAtlas {
    pub(super) picture: Arc<pictures::Picture>,
    rects: HashMap<String, Rect>,
    pub(super) animated: Vec<(Rect, SpriteAnimation)>,
}

pub(super) struct Animation {
    pub(super) picture_id: u64,
    pub(super) sprites: Vec<AnimatedSprite>,
    pub(super) clock: Option<Clock>,
}

pub(super) struct Clock {
    pub(super) tick: u64,
    pub(super) day_time: i64,
    pub(super) screen_time: i64,
    pub(super) weather: f32,
}

pub(super) struct AnimatedSprite {
    pub(super) rect: Rect,
    pub(super) animation: SpriteAnimation,
    pub(super) previous: Option<(usize, usize, u32)>,
}

impl PackSpriteAtlas {
    pub(super) fn animation(&self) -> Animation {
        Animation {
            picture_id: self.picture.id,
            clock: None,
            sprites: self
                .animated
                .iter()
                .map(|(rect, animation)| AnimatedSprite {
                    rect: *rect,
                    animation: animation.clone(),
                    previous: None,
                })
                .collect(),
        }
    }

    pub(super) fn new(atlas: &HudAtlas) -> Option<Self> {
        let missing = atlas.sprites.get(super::MISSING_SPRITE).copied()?;
        let mut sprites: Vec<_> = atlas
            .gui_sprites
            .iter()
            .filter_map(|(id, rect)| Some((id.as_str(), (*rect)?)))
            .filter(|(id, _)| *id != MISSING)
            .collect();
        sprites.push((MISSING, missing));
        // Identifier.compareTo orders by path, then namespace.
        fn order(id: &str) -> (&str, &str) {
            let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
            (path, namespace)
        }
        sprites.sort_unstable_by(|(a, _), (b, _)| order(a).cmp(&order(b)));
        let sizes: Vec<_> = sprites
            .iter()
            .map(|&(_, r)| {
                let (w, h) = r.texels((atlas.width, atlas.height));
                [w, h]
            })
            .collect();
        let layout = crate::gfx::stitch_rectangles(&sizes, 0, 0, atlas_limit())
            .and_then(|s| Some((atlas_bytes(s.width, s.height)?, s)));
        let Some((bytes, stitched)) = layout else {
            log::warn!("GUI atlas does not fit: GUI sprites will draw without the pack shader");
            return None;
        };
        debug_assert_eq!(stitched.padding, PADDING);
        let (width, height) = (stitched.width, stitched.height);
        let mut pixels = vec![0; bytes];
        let mut rects = HashMap::with_capacity(sprites.len());
        let mut animated = Vec::new();
        let rect_key = |r: Rect| [r.u0, r.v0].map(f32::to_bits);
        let animations: HashMap<_, _> = atlas
            .sprite_animations
            .iter()
            .map(|(r, animation)| (rect_key(*r), animation))
            .collect();
        for (((id, r), [w, h]), position) in sprites.into_iter().zip(sizes).zip(stitched.holders) {
            let Some([x, y]) = position else { continue };
            let sx = (r.u0 * atlas.width as f32).round() as u32;
            let sy = (r.v0 * atlas.height as f32).round() as u32;
            for row in 0..h + 2 * PADDING {
                let src_y = sy + row.saturating_sub(PADDING).min(h - 1);
                let at = ((src_y * atlas.width + sx) * 4) as usize;
                let dst = (((y + row) * width + x) * 4) as usize;
                pad_row(
                    &atlas.pixels[at..at + w as usize * 4],
                    &mut pixels[dst..dst + (w + 2 * PADDING) as usize * 4],
                );
            }
            let (x, y) = (x + PADDING, y + PADDING);
            let rect = Rect {
                u0: x as f32 / width as f32,
                v0: y as f32 / height as f32,
                u1: (x + w) as f32 / width as f32,
                v1: (y + h) as f32 / height as f32,
                w: r.w,
                h: r.h,
            };
            rects.insert(id.to_owned(), rect);
            if let Some(animation) = animations.get(&rect_key(r)) {
                animated.push((rect, (*animation).clone()));
            }
        }
        Some(Self {
            picture: Arc::new(pictures::Picture {
                id: pictures::next_picture_id(),
                width,
                height,
                pixels,
                pack_only: true,
                flags: TextureFlags {
                    blur: false,
                    clamp: true,
                },
            }),
            rects,
            animated,
        })
    }
}

pub(super) fn pad_row(source: &[u8], dest: &mut [u8]) {
    let edge = PADDING as usize * 4;
    dest[..edge].copy_from_slice(&source[..edge]);
    dest[edge..edge + source.len()].copy_from_slice(source);
    dest[edge + source.len()..].copy_from_slice(&source[source.len() - edge..]);
}

/// A GUI atlas quad with both UVs, retaining the native draw if shader installation fails.
/// Crops for bars, tiles and nine-slices operate independently in the two atlases.
#[derive(Clone, Copy)]
pub(crate) struct GuiQuad<'a> {
    pub(crate) native: Rect,
    pack: Option<(&'a Arc<pictures::Picture>, Rect)>,
}

impl<'a> GuiQuad<'a> {
    pub(crate) fn native(rect: Rect) -> Self {
        Self {
            native: rect,
            pack: None,
        }
    }

    pub(crate) fn sprite(atlas: &'a HudAtlas, id: &str, native: Rect) -> Self {
        Self {
            native,
            pack: atlas.pack_sprite_atlas.as_ref().and_then(|pack| {
                let id = gui_id(id);
                let rect = pack.rects.get(id).or_else(|| {
                    atlas.gui_sprites.get(id)?.as_ref()?;
                    pack.rects.get(MISSING)
                })?;
                Some((&pack.picture, *rect))
            }),
        }
    }

    pub(crate) fn packed(atlas: &'a HudAtlas, key: &str) -> Option<Self> {
        let (namespace, path) = key.split_once(':').unwrap_or(("minecraft", key));
        let Some(path) = path.strip_prefix("gui/sprites/") else {
            return Some(Self::native(*atlas.sprites.get(key)?));
        };
        let qualified;
        let id = if namespace == "minecraft" {
            path
        } else {
            qualified = format!("{namespace}:{path}");
            &qualified
        };
        let native = atlas.gui_sprite_or_packed(id, key)?;
        Some(Self::sprite(atlas, id, native))
    }

    pub(crate) fn crop(self, size: [f32; 2], [x, y, w, h]: [f32; 4]) -> Self {
        let region = |r: Rect| {
            let (du, dv) = ((r.u1 - r.u0) / size[0], (r.v1 - r.v0) / size[1]);
            Rect {
                u0: r.u0 + x * du,
                v0: r.v0 + y * dv,
                u1: r.u0 + (x + w) * du,
                v1: r.v0 + (y + h) * dv,
                w: w as u32,
                h: h as u32,
            }
        };
        Self {
            native: region(self.native),
            pack: self.pack.map(|(picture, rect)| (picture, region(rect))),
        }
    }

    pub(crate) fn draw(self, batch: &mut HudBatch, [x, y, w, h]: [f32; 4], color: u32) {
        let start = batch.vertices.len();
        batch.rect_uv(x, y, w, h, self.native, color);
        if let Some((picture, r)) = self.pack.filter(|_| w > 0.0 && h > 0.0) {
            batch.record_pack_quad(picture, start, [x, y, w, h], r, color);
        }
    }
}
