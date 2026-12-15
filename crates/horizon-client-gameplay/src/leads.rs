//! Render-time holder lookup and rope geometry for leashed mobs and boats.
use horizon_client::{
    fast_hash::{FxHashMap, FxHashSet},
    mobs::{
        Mob,
        leash::{self, Holder},
    },
};
use horizon_core::geometry::Vec3;

/// `LocalPlayer.getRopeHoldPosition`'s `Mth.lerp(partialTick * 0.5F, getYRot(),
/// yRotO)` and the same for the pitch, in radians.
pub fn rope_hold_angles(now: (f32, f32), old: (f32, f32), alpha: f32) -> (f64, f64) {
    let t = alpha * 0.5;
    let lerp = |a: f32, b: f32| a + t * (b - a);
    (
        f64::from(lerp(now.0, old.0) * (std::f32::consts::PI / 180.0)),
        f64::from(lerp(now.1, old.1) * (std::f32::consts::PI / 180.0)),
    )
}
/// `Vec3.yRot(angle)`.
pub fn rot_y(v: glam::DVec3, angle: f64) -> glam::DVec3 {
    let (s, c) = (angle.sin(), angle.cos());
    glam::DVec3::new(v.x * c + v.z * s, v.y, v.z * c - v.x * s)
}
/// `Entity.getRopeHoldPosition` of a boat: 0.7 of its eye height (0.5625) up.
fn boat_hold() -> glam::DVec3 {
    glam::DVec3::new(0.0, f64::from(0.5625_f32) * 0.7, 0.0)
}
pub fn pack_light(light: u8) -> u32 {
    (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8)
}
pub fn abgr(r: f32, g: f32, b: f32) -> u32 {
    let c = |v: f32| (v * 255.0) as u32 & 255;
    0xFF00_0000 | c(b) << 16 | c(g) << 8 | c(r)
}
/// One leashed entity's rope, as `EntityRenderer.extractRenderState` reads it.
struct Rope {
    holder: Holder,
    /// `getPosition(partialTicks)`.
    here: glam::DVec3,
    /// `getPreciseBodyRotation` in radians.
    body: f64,
    /// `getLeashOffset`.
    offset: [f64; 3],
    /// `getQuadLeashOffsets`, when the entity supports a quad lead.
    quad: Option<[[f64; 3]; 4]>,
}

/// One leashed entity's rope ends, resolved: the one lead, or the four of a quad lead.
pub enum RopeEnds {
    /// Start, end, and whether the lead hangs slack (curved) or is straight.
    Single(glam::DVec3, glam::DVec3, bool),
    /// `getQuadLeashHolderOffsets` to `getQuadLeashOffsets`, all straight.
    Quad([(glam::DVec3, glam::DVec3); 4]),
}

impl RopeEnds {
    /// The pair the rope's light is averaged over (`ends[0]` before).
    pub fn first(&self) -> (glam::DVec3, glam::DVec3) {
        match self {
            Self::Single(start, end, _) => (*start, *end),
            Self::Quad(pairs) => pairs[0],
        }
    }

    /// Each lead: start, end, slack.
    pub fn for_each(&self, mut f: impl FnMut(glam::DVec3, glam::DVec3, bool)) {
        match self {
            Self::Single(start, end, slack) => f(*start, *end, *slack),
            Self::Quad(pairs) => pairs.iter().for_each(|&(start, end)| f(start, end, false)),
        }
    }
}

/// How many distinct holder ids are checked from a stack array before
/// spilling into a map.
const HOLDER_SMALL: usize = 8;

/// The holder ids one frame's ropes name, with the index of each once found.
/// One scan of the list resolves all of them, misses included: a farm's
/// ropes often share a few holders, and many may name one that is gone.
struct HolderIndex {
    small: [(u32, Option<usize>); HOLDER_SMALL],
    len: usize,
    spilled: Option<FxHashMap<u32, Option<usize>>>,
    missing: usize,
}

impl HolderIndex {
    fn from_ids(ids: impl Iterator<Item = u32>) -> Self {
        let mut index = Self {
            small: [(0, None); HOLDER_SMALL],
            len: 0,
            spilled: None,
            missing: 0,
        };
        for id in ids {
            index.want(id);
        }
        index
    }

    fn want(&mut self, id: u32) {
        if let Some(map) = &mut self.spilled {
            if let std::collections::hash_map::Entry::Vacant(e) = map.entry(id) {
                e.insert(None);
                self.missing += 1;
            }
            return;
        }
        if self.small[..self.len]
            .iter()
            .any(|&(wanted, _)| wanted == id)
        {
            return;
        }
        if self.len < HOLDER_SMALL {
            self.small[self.len] = (id, None);
            self.len += 1;
            self.missing += 1;
            return;
        }
        let mut map: FxHashMap<u32, Option<usize>> =
            self.small[..self.len].iter().copied().collect();
        map.entry(id).or_insert(None);
        self.spilled = Some(map);
        self.missing += 1;
    }

    /// One scan of `items`, stopping once every wanted id is found. The first
    /// item with an id wins, as `iter().find` does.
    fn resolve<T>(&mut self, items: &[T], id_of: impl Fn(&T) -> u32) {
        if self.missing == 0 {
            return;
        }
        for (index, item) in items.iter().enumerate() {
            let id = id_of(item);
            if let Some(map) = &mut self.spilled {
                if let Some(slot) = map.get_mut(&id)
                    && slot.is_none()
                {
                    *slot = Some(index);
                    self.missing -= 1;
                }
            } else {
                for slot in &mut self.small[..self.len] {
                    if slot.1.is_none() && slot.0 == id {
                        slot.1 = Some(index);
                        self.missing -= 1;
                        break;
                    }
                }
            }
            if self.missing == 0 {
                return;
            }
        }
    }

    fn get(&self, id: u32) -> Option<usize> {
        if let Some(map) = &self.spilled {
            return map.get(&id).copied().flatten();
        }
        self.small[..self.len]
            .iter()
            .find(|&&(wanted, _)| wanted == id)
            .and_then(|&(_, index)| index)
    }
}

/// The boat fields needed to draw a lead. The logical boat lives on the server side.
pub struct BoatRope {
    pub id: u32,
    pub leash: Option<Holder>,
    pub previous: Vec3,
    pub position: Vec3,
    pub previous_yaw: f32,
    pub yaw: f32,
}

/// Resolves one frame's leashed mobs and boats into the rope ends to draw and
/// the fence knots they hang on. `canceled` is `Game::render_canceled` and
/// `player_hold` is `player_rope_hold`, asked only when the player holds a rope.
pub fn leash_ends<B>(
    mobs: &[Mob],
    boats: &[B],
    boat: impl Fn(&B) -> BoatRope,
    alpha: f64,
    canceled: impl Fn(u32) -> bool,
    player_hold: &mut dyn FnMut() -> Option<glam::DVec3>,
) -> (Vec<RopeEnds>, Vec<[i32; 3]>) {
    let lerp3 = |a: horizon_core::geometry::Vec3, b: horizon_core::geometry::Vec3| {
        glam::DVec3::new(
            a.x + (b.x - a.x) * alpha,
            a.y + (b.y - a.y) * alpha,
            a.z + (b.z - a.z) * alpha,
        )
    };
    let body_of = |previous: f32, current: f32| {
        f64::from(previous + horizon_client::mobs::living::wrap(current - previous) * alpha as f32)
            .to_radians()
    };
    let mut knots: Vec<[i32; 3]> = Vec::new();
    let mut knot_set: FxHashSet<[i32; 3]> = FxHashSet::default();
    let mut ropes: Vec<Rope> = Vec::new();
    // EntityRenderer.extractRenderState: a leashed mob or boat (an
    // `AbstractBoat` is `Leashable` too) with where it hangs.
    for m in mobs {
        let Some(holder) = m.extra.leash else {
            continue;
        };
        // A mob a mod's pre hook canceled draws no lead (it is part of the mob's own
        // render), but the fence knot it hangs from is an entity of its own.
        if canceled(m.id) {
            if let Holder::Knot(p) = holder
                && knot_set.insert(p)
            {
                knots.push(p);
            }
            continue;
        }
        ropes.push(Rope {
            holder,
            here: lerp3(m.previous, m.position),
            body: body_of(m.previous_body_yaw, m.body_yaw),
            offset: leash::leash_offset(m),
            quad: leash::supports_quad_leash(m.species()).then(|| leash::quad_leash_offsets(m)),
        });
    }
    for b in boats.iter().map(&boat) {
        if let Some(holder) = b.leash {
            ropes.push(Rope {
                holder,
                here: lerp3(b.previous, b.position),
                // Entity.getPreciseBodyRotation: the boat's yaw.
                body: body_of(b.previous_yaw, b.yaw),
                offset: leash::boat_leash_offset(),
                quad: Some(leash::boat_quad_leash_offsets()),
            });
        }
    }
    let mut mob_index = HolderIndex::from_ids(ropes.iter().filter_map(|r| match r.holder {
        Holder::Mob(id) => Some(id),
        _ => None,
    }));
    let mut boat_index = HolderIndex::from_ids(ropes.iter().filter_map(|r| match r.holder {
        Holder::Boat(id) => Some(id),
        _ => None,
    }));
    mob_index.resolve(mobs, |m| m.id);
    boat_index.resolve(boats, |b| boat(b).id);
    let mut ends: Vec<RopeEnds> = Vec::new();
    for Rope {
        holder,
        here,
        body,
        offset,
        quad,
    } in ropes
    {
        // One lead from the leash offset to the holder's rope hold
        // position, or, when the holder is a happy ghast and the leashee
        // supports a quad lead, four from `getQuadLeashOffsets` to
        // `getQuadLeashHolderOffsets`.
        let offset = rot_y(glam::DVec3::from_array(offset), -body);
        let start = here + offset;
        let end = match holder {
            Holder::Knot(p) => {
                if knot_set.insert(p) {
                    knots.push(p);
                }
                glam::DVec3::new(
                    f64::from(p[0]) + 0.5,
                    f64::from(p[1]) + 0.375 + 0.2,
                    f64::from(p[2]) + 0.5,
                )
            }
            Holder::Mob(id) => {
                let Some(o) = mob_index.get(id).map(|i| &mobs[i]) else {
                    continue;
                };
                if let Some(offsets) = quad
                    && let Some(holder_points) = leash::quad_holder_offsets(o)
                {
                    let roper_body = body_of(o.previous_body_yaw, o.body_yaw);
                    let holder_pos = lerp3(o.previous, o.position);
                    let mut pairs = [(glam::DVec3::ZERO, glam::DVec3::ZERO); 4];
                    for (pair, (mine, theirs)) in
                        pairs.iter_mut().zip(offsets.into_iter().zip(holder_points))
                    {
                        let start = here + rot_y(glam::DVec3::from_array(mine), -body);
                        let end = holder_pos + rot_y(glam::DVec3::from_array(theirs), -roper_body);
                        *pair = (start, end);
                    }
                    ends.push(RopeEnds::Quad(pairs));
                    continue;
                }
                lerp3(o.previous, o.position) + glam::DVec3::new(0.0, o.eye_height() * 0.7, 0.0)
            }
            Holder::Boat(id) => {
                let Some(o) = boat_index.get(id).map(|i| boat(&boats[i])) else {
                    continue;
                };
                lerp3(o.previous, o.position) + boat_hold()
            }
            Holder::Player => {
                let Some(hold) = player_hold() else {
                    continue;
                };
                hold
            }
        };
        ends.push(RopeEnds::Single(start, end, true));
    }
    (ends, knots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rope_hold_angles_lerp_by_half_the_partial_tick() {
        // Mth.lerp(pt * 0.5, yRot, yRotO): at pt 1 the view is halfway to the old one.
        let (y, x) = rope_hold_angles((90.0, 20.0), (50.0, 0.0), 1.0);
        assert!((y - 70.0_f64.to_radians()).abs() < 1e-6);
        assert!((x - 10.0_f64.to_radians()).abs() < 1e-6);
        let (y, _) = rope_hold_angles((90.0, 20.0), (50.0, 0.0), 0.0);
        assert!((y - 90.0_f64.to_radians()).abs() < 1e-6);
    }
}

#[cfg(test)]
mod holder_index_tests {
    use super::HolderIndex;

    /// Look up `wanted` in `items` through the index, one answer per wanted id.
    fn look_up(items: &[u32], wanted: &[u32]) -> Vec<Option<usize>> {
        let mut index = HolderIndex::from_ids(wanted.iter().copied());
        index.resolve(items, |&id| id);
        wanted.iter().map(|&id| index.get(id)).collect()
    }

    /// The index answers as `iter().find` does: the first item with the id,
    /// and nothing for an id the list doesn't have.
    #[test]
    fn each_id_resolves_to_its_first_item_as_a_linear_search_does() {
        let items = [7, 3, 9, 12, 3];
        assert_eq!(look_up(&items, &[9, 3, 4]), vec![Some(2), Some(1), None]);
        // A wanted id named twice is one lookup, answered the same both times.
        assert_eq!(look_up(&items, &[3, 3]), vec![Some(1), Some(1)]);
    }

    /// More holders than the stack array holds spill into a map without
    /// changing an answer, misses included.
    #[test]
    fn more_holders_than_the_stack_array_spill_to_a_map() {
        let count = super::HOLDER_SMALL + 32;
        let items: Vec<u32> = (0..count as u32 + 10).collect();
        let wanted: Vec<u32> = (0..count as u32).chain([999]).collect();
        let mut index = HolderIndex::from_ids(wanted.iter().copied());
        assert!(
            index.spilled.is_some(),
            "more wanted ids than the stack array holds"
        );
        index.resolve(&items, |&id| id);
        for &id in &wanted[..count] {
            assert_eq!(index.get(id), Some(id as usize), "id {id}");
        }
        assert_eq!(index.get(999), None, "an absent holder stays absent");
    }
}
