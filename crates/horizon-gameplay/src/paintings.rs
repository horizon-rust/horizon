//! Painting variants, placement and hanging entity coexistence.
use horizon_client::{
    blocks::BlockFacts,
    entities::{ItemFrame, Painting},
    items::ItemStack,
    random_source,
};
use horizon_core::{
    geometry::{Aabb, Vec3},
    nbt::Tag,
    random::RandomSource,
};
use horizon_world::block_collision::BlockCollisionRegistry;
use std::sync::Arc;

/// A `painting_variant` and whether `#placeable` lists it (in tag order).
#[derive(Clone, Debug)]
pub struct Variant {
    pub id: Arc<str>,
    pub asset: String,
    pub width: i32,
    pub height: i32,
    /// `PaintingVariant.title` and `author`: text components.
    pub title: Option<serde_json::Value>,
    pub author: Option<serde_json::Value>,
}
/// Variants by id plus the `#minecraft:placeable` list.
#[derive(Default)]
pub struct PaintingVariants {
    pub all: Vec<Variant>,
    pub placeable: Vec<Arc<str>>,
}
impl PaintingVariants {
    pub fn load(root: &std::path::Path) -> Self {
        let data = root.join("data/minecraft");
        let mut all = Vec::new();
        if let Ok(folder) = horizon_world::json_folder::read(&data.join("painting_variant")) {
            for file in &folder.files {
                let name = file.name.as_str();
                let Ok(v) =
                    serde_json::from_slice::<serde_json::Value>(file.bytes().unwrap_or_default())
                else {
                    continue;
                };
                all.push(Variant {
                    id: Arc::from(format!("minecraft:{name}")),
                    asset: v["asset_id"]
                        .as_str()
                        .unwrap_or(name)
                        .trim_start_matches("minecraft:")
                        .to_owned(),
                    width: v["width"].as_i64().unwrap_or(1) as i32,
                    height: v["height"].as_i64().unwrap_or(1) as i32,
                    title: v.get("title").cloned(),
                    author: v.get("author").cloned(),
                });
            }
        }
        let placeable =
            horizon_core::prepared_files::read(&data.join("tags/painting_variant/placeable.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .and_then(|v| v["values"].as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|v| v.as_str().map(Arc::from))
                .collect();
        Self { all, placeable }
    }
    pub fn get(&self, id: &str) -> Option<&Variant> {
        self.all.iter().find(|v| &*v.id == id)
    }
    /// The variant a stack's `painting/variant` component names.
    pub fn of_stack(&self, stack: &ItemStack) -> Option<&Variant> {
        let id = horizon_client::save::text(stack.data()?.other("minecraft:painting/variant"))?;
        self.get(&horizon_world::datafix::dynamic::namespaced(&id))
    }
    /// `VariantUtils.readVariant` then `Painting.defineSynchedData`'s
    /// `VariantUtils.getAny`: a saved id that does not resolve, or none at all,
    /// leaves the registry's first variant in place. `Identifier.CODEC` reads a
    /// bare id in the `minecraft` namespace.
    pub fn saved_or_default(&self, id: Option<&str>) -> Option<Variant> {
        id.map(horizon_world::datafix::dynamic::namespaced)
            .and_then(|id| self.get(&id))
            .or_else(|| self.all.first())
            .cloned()
    }

    /// A client predicts success without rolling the server's random variant.
    pub fn fits(
        &self,
        mut candidate: Painting,
        stack: &ItemStack,
        survives: impl Fn(&Painting) -> bool,
    ) -> bool {
        let mut any = false;
        for id in &self.placeable {
            let Some(v) = self.get(id) else {
                continue;
            };
            (candidate.width, candidate.height) = (v.width, v.height);
            if survives(&candidate) {
                any = true;
                break;
            }
        }
        if !any {
            return false;
        }
        if let Some(v) = self.of_stack(stack) {
            (candidate.variant, candidate.width, candidate.height) =
                (v.id.clone(), v.width, v.height);
            return survives(&candidate);
        }
        true
    }

    /// Choose a surviving painting and apply the stack's overrides in placement order.
    pub fn create(
        &self,
        mut candidate: Painting,
        stack: &ItemStack,
        survives: impl Fn(&Painting) -> bool,
    ) -> Option<(Painting, Tag)> {
        // Painting.create: the largest placeable variants that survive, one at random.
        let mut fitting: Vec<&Variant> = Vec::new();
        for id in &self.placeable {
            let Some(v) = self.get(id) else {
                continue;
            };
            (candidate.width, candidate.height) = (v.width, v.height);
            if survives(&candidate) {
                fitting.push(v);
            }
        }
        let largest = fitting.iter().map(|v| v.width * v.height).max()?;
        fitting.retain(|v| v.width * v.height >= largest);
        // Util.getRandomSafe(variants, candidate.random): the painting's own random.
        let pick = random_source::entity()
            .next_int_bound(fitting.len() as i32)
            .unwrap_or(0) as usize;
        let v = fitting[pick];
        (candidate.variant, candidate.width, candidate.height) = (v.id.clone(), v.width, v.height);
        // EntityType.createDefaultStackConfig -> Painting.applyImplicitComponents:
        // the stack's `painting/variant` replaces the random pick, and that
        // painting has to survive where it goes (else the use is CONSUME).
        if let Some(v) = self.of_stack(stack) {
            (candidate.variant, candidate.width, candidate.height) =
                (v.id.clone(), v.width, v.height);
            if !survives(&candidate) {
                return None;
            }
        }
        // `updateCustomEntityTag`: the item's `custom_data` and its `entity_data`
        // merged over the painting, so a `variant` there replaces the pick (and
        // has to survive, else the use is CONSUME).
        let own = horizon_client::entity_nbt::painting_to_nbt(&candidate, [0; 4], None);
        let mut raw = horizon_client::block_entity_item::stack_configured_entity(
            stack,
            "minecraft:painting",
            &own,
        );
        if let Some((_, _, Some(variant))) = horizon_client::entity_nbt::painting_from_nbt(&raw)
            && *candidate.variant != *variant
            && let Some(v) = self.get(&horizon_world::datafix::dynamic::namespaced(&variant))
        {
            (candidate.variant, candidate.width, candidate.height) =
                (v.id.clone(), v.width, v.height);
            if !survives(&candidate) {
                return None;
            }
        }
        if let horizon_core::nbt::Tag::Compound(map) = &mut raw {
            map.remove(&"UUID".into());
        }
        Some((candidate, raw))
    }
}

/// The entity used to test each variant at the attachment point.
pub fn candidate(id: u32, pos: [i32; 3], facing: u8) -> Painting {
    Painting {
        attachment_lifetime: Default::default(),
        join: Default::default(),
        id,
        pos,
        facing,
        variant: Arc::from(""),
        width: 1,
        height: 1,
        check_interval: 0,
    }
}

fn overlaps(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> bool {
    (0..3).all(|i| a.0[i] < b.1[i] && b.0[i] < a.1[i])
}
/// `HangingEntity.canCoexist(true)` for an item frame.
pub fn frame_coexists(f: &ItemFrame, frames: &[ItemFrame], paintings: &[Painting]) -> bool {
    !frames
        .iter()
        .any(|o| o.id != f.id && o.facing == f.facing && overlaps(o.bounds(), f.bounds()))
        && !paintings
            .iter()
            .any(|o| o.step() == f.step() && overlaps(o.bounds(), f.bounds()))
}
/// `HangingEntity.canCoexist(false)` for a painting.
fn painting_coexists(p: &Painting, paintings: &[Painting], frames: &[ItemFrame]) -> bool {
    !paintings
        .iter()
        .any(|o| o.id != p.id && overlaps(o.bounds(), p.bounds()))
        && !frames
            .iter()
            .any(|o| o.step() == p.step() && overlaps(o.bounds(), p.bounds()))
}

/// `HangingEntityItem.mayPlace` for a painting: not a floor or ceiling.
/// Direction.get2DDataValue: south 0, west 1, north 2, east 3.
pub fn painting_facing(face: [i32; 3]) -> Option<u8> {
    if face[1] != 0 {
        return None;
    }
    Some(match face {
        [0, 0, 1] => 0,
        [-1, 0, 0] => 1,
        [0, 0, -1] => 2,
        _ => 3,
    })
}

/// `HangingEntity.survives`: no block collision in the box, solid blocks
/// (or diodes) behind it and no conflicting hanging entity overlapping it.
pub fn survives(
    p: &Painting,
    world: &horizon_client::world::World,
    binding: &BlockCollisionRegistry<'_>,
    facts: &BlockFacts,
    paintings: &[Painting],
    frames: &[ItemFrame],
) -> bool {
    let (lo, hi) = p.bounds();
    let bounds = Aabb::new(
        Vec3::new(lo[0], lo[1], lo[2]),
        Vec3::new(hi[0], hi[1], hi[2]),
    );
    let mut scene = horizon_client::collisions::SceneCollisions {
        world,
        binding,
        subject: None,
    };
    if !scene.unobstructed(bounds).unwrap_or(false) {
        return false;
    }
    // calculateSupportBox: moved half a block into the wall, deflated.
    let s = p.step().map(f64::from);
    let (slo, shi) = (
        std::array::from_fn::<f64, 3, _>(|i| lo[i] - s[i] * 0.5 + 1.0e-7),
        std::array::from_fn::<f64, 3, _>(|i| hi[i] - s[i] * 0.5 - 1.0e-7),
    );
    for x in slo[0].floor() as i32..=shi[0].floor() as i32 {
        for y in slo[1].floor() as i32..=shi[1].floor() as i32 {
            for z in slo[2].floor() as i32..=shi[2].floor() as i32 {
                let f = facts.get(world.block(x, y, z));
                if !(f.legacy_solid || f.has_class("DiodeBlock")) {
                    return false;
                }
            }
        }
    }
    painting_coexists(p, paintings, frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hanging_entities_block_overlapping_other_types() {
        let p = Painting {
            attachment_lifetime: Default::default(),
            join: Default::default(),
            id: 1,
            pos: [0, 0, 0],
            facing: 0,
            variant: Arc::from("minecraft:kebab"),
            width: 1,
            height: 1,
            check_interval: 0,
        };
        let mut f = ItemFrame {
            attachment_lifetime: Default::default(),
            join: Default::default(),
            id: 2,
            pos: [0, 0, 0],
            facing: 3,
            glow: false,
            item: None,
            rotation: 0,
            drop_chance: 1.0,
            fixed: false,
            invisible: false,
            check_interval: 0,
            custom_name: None,
            random: horizon_core::random::EntityRandom::own(horizon_client::random_source::entity()),
        };
        for glow in [false, true] {
            f.glow = glow;
            assert!(!frame_coexists(&f, &[], std::slice::from_ref(&p)));
            assert!(!painting_coexists(&p, &[], std::slice::from_ref(&f)));
            f.pos = [2, 0, 0];
            assert!(frame_coexists(&f, &[], std::slice::from_ref(&p)));
            assert!(painting_coexists(&p, &[], std::slice::from_ref(&f)));
            f.pos = [0, 0, 0];
        }
    }

    /// `HangingEntityItem.useOn` returns SUCCESS (the hand swings) when a
    /// painting is created on a wall. Floor, ceiling, or a failed create is
    /// CONSUME: no swing.
    fn painting_use_on_swings(face: [i32; 3], created: bool) -> bool {
        painting_facing(face).is_some() && created
    }

    #[test]
    fn placing_a_painting_on_a_wall_swings() {
        assert!(painting_use_on_swings([0, 0, 1], true));
        assert!(painting_use_on_swings([-1, 0, 0], true));
        assert!(painting_use_on_swings([0, 0, -1], true));
        assert!(painting_use_on_swings([1, 0, 0], true));
        assert!(!painting_use_on_swings([0, 1, 0], true));
        assert!(!painting_use_on_swings([0, -1, 0], true));
        assert!(!painting_use_on_swings([0, 0, 1], false));
    }
}
