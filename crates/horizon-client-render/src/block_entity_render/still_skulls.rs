//! Skulls and heads that do not move, kept per section and drawn as instances: each distinct
//! model's vertices once, and 20 bytes a head. A section is built again only when its blocks,
//! light or block entities change, or a player head's skin does, so a wall of heads costs a
//! frame nothing per head (`gfx/still_skulls.rs` draws them).

use super::*;
use std::sync::Arc;

/// Distinct vertices the mesh texture holds; a head needing more is drawn every frame.
const MAX_CORNERS: usize = 1 << 17;

/// A mesh vertex as the shader reads it: a [`Vertex`]'s eleven words and a spare one.
pub type SkullCorner = [u32; 12];

/// One still head: its block, where its mesh starts and the block's light as
/// [`vertex_light`]'s form.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkullInstance {
    pub block: [i32; 3],
    pub mesh: u32,
    pub light: u32,
}

/// Heads of one section whose meshes have the same number of vertices: one draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkullRun {
    pub vertices: u32,
    pub first: u32,
    pub count: u32,
}

/// The still heads of a section.
#[derive(Clone, Debug)]
pub struct SkullSection {
    pub section: [i32; 3],
    /// Changes whenever `instances` do.
    pub revision: u64,
    pub instances: Arc<[SkullInstance]>,
    pub runs: Arc<[SkullRun]>,
}

/// The still heads a frame draws.
#[derive(Clone, Debug, Default)]
pub struct StillSkullFrame {
    pub corners: Arc<Vec<SkullCorner>>,
    /// Changes whenever `corners` does.
    pub corners_revision: u64,
    pub sections: Vec<SkullSection>,
}

/// A section's block entities as the frame offers them.
pub struct SkullCandidates<'a> {
    pub section: [i32; 3],
    pub blocks: &'a [([i32; 3], u32)],
    pub revision: StaticSectionRevision,
    /// Whether the view holds the section: a section out of it keeps its heads, undrawn.
    pub in_view: bool,
}

/// What a section leaves to the per-frame path: all of its block entities, or those that are
/// not still heads.
pub enum Rest<'a> {
    All(&'a [([i32; 3], u32)]),
    Some(Arc<[([i32; 3], u32)]>),
}

impl std::ops::Deref for Rest<'_> {
    type Target = [([i32; 3], u32)];
    fn deref(&self) -> &Self::Target {
        match self {
            Self::All(blocks) => blocks,
            Self::Some(blocks) => blocks,
        }
    }
}

/// What the game knows of the heads that the [`Scene`] does not tell.
pub struct SkullWorld<'a> {
    /// `BlockEntities::skull_revision`: changes when a head's profile may have.
    pub data_revision: u64,
    /// Whether the block entity still draws at its position (not carried by a piston).
    pub live: &'a dyn Fn([i32; 3], u32) -> bool,
    /// The identity of the profile of the player head at a position; `None` without one.
    pub profile: &'a dyn Fn([i32; 3]) -> Option<u64>,
    /// Heads with a profile are drawn every frame (Improved Transparency sorts them).
    pub profiles_every_frame: bool,
}

/// The skin a head with a profile shows, with where the atlas has it.
type SkinLook = (Option<String>, Option<[u32; 6]>);

#[derive(Default)]
struct KeptSection {
    revision: StaticSectionRevision,
    /// `None` where the section has no still head: its blocks all draw every frame.
    rest: Option<Arc<[([i32; 3], u32)]>>,
    drawn: Option<SkullSection>,
    /// Each distinct profile of the section's heads, a head with it and the skin it was built
    /// with.
    skins: Vec<(u64, [i32; 3], SkinLook)>,
    seen: u64,
}

#[derive(Default)]
pub(super) struct StillSkulls {
    sections: FxHashMap<[i32; 3], KeptSection>,
    corners: Arc<Vec<SkullCorner>>,
    corners_revision: u64,
    /// First corner and count of each mesh, by state and skin.
    meshes: FxHashMap<(u32, SkinLook), (u32, u32)>,
    /// Atlas, light directions and models the meshes were made with.
    built_for: Option<(u64, bool, usize)>,
    data_revision: u64,
    frame: u64,
}

fn skin_look(scene: &Scene, pos: [i32; 3]) -> SkinLook {
    let name = (scene.skull)(pos);
    let rect = name
        .as_deref()
        .and_then(|name| sprite_rect_key(scene, name));
    (name, rect)
}

impl BlockEntityRenderer {
    /// Sorts the frame's sections of block entities into still heads, kept and drawn as
    /// instances, and the rest, which the caller draws as before. The rest comes back in the
    /// sections' order, one entry each.
    pub fn still_skulls<'a>(
        &self,
        scene: &Scene,
        world: &SkullWorld,
        candidates: impl Iterator<Item = SkullCandidates<'a>>,
    ) -> (Vec<Rest<'a>>, StillSkullFrame) {
        let shapes = self.shapes();
        let mut kept = self.still.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = &mut *kept;
        let built_for = (
            scene.atlas_revision,
            scene.nether,
            Arc::as_ptr(&shapes) as usize,
        );
        if kept.built_for != Some(built_for) {
            kept.built_for = Some(built_for);
            kept.sections.clear();
            kept.meshes.clear();
            kept.corners = Arc::default();
            kept.corners_revision = next_static_snapshot_revision();
        }
        if kept.data_revision != world.data_revision {
            kept.data_revision = world.data_revision;
            // Only a head with a profile draws from its block entity's data.
            kept.sections.retain(|_, section| section.skins.is_empty());
        }
        kept.frame += 1;
        // Each profile is asked for its skin once a frame, however many heads hold it: the ask
        // also keeps a downloaded skin in the atlas.
        let mut looks = FxHashMap::<u64, SkinLook>::default();
        let mut rest = Vec::new();
        let mut frame = StillSkullFrame::default();
        for candidate in candidates {
            let built = kept
                .sections
                .get(&candidate.section)
                .is_some_and(|section| {
                    section.revision == candidate.revision
                        && section.skins.iter().all(|(profile, pos, look)| {
                            looks
                                .entry(*profile)
                                .or_insert_with(|| skin_look(scene, *pos))
                                == look
                        })
                });
            if !built {
                let section = self.build_skull_section(kept, &shapes, scene, world, &candidate);
                kept.sections.insert(candidate.section, section);
            }
            let section = kept
                .sections
                .get_mut(&candidate.section)
                .expect("built above");
            section.seen = kept.frame;
            rest.push(match &section.rest {
                Some(rest) => Rest::Some(rest.clone()),
                None => Rest::All(candidate.blocks),
            });
            if candidate.in_view
                && let Some(drawn) = &section.drawn
            {
                frame.sections.push(drawn.clone());
            }
        }
        let now = kept.frame;
        kept.sections.retain(|_, section| section.seen == now);
        frame.corners = kept.corners.clone();
        frame.corners_revision = kept.corners_revision;
        (rest, frame)
    }

    /// Forgets the kept heads, for a frame that draws them all itself.
    pub fn forget_still_skulls(&self) {
        let mut kept = self.still.lock().unwrap_or_else(PoisonError::into_inner);
        if !kept.sections.is_empty() || !kept.meshes.is_empty() {
            *kept = StillSkulls::default();
        }
    }

    fn build_skull_section(
        &self,
        kept: &mut StillSkulls,
        shapes: &BlockEntityShapes,
        scene: &Scene,
        world: &SkullWorld,
        candidate: &SkullCandidates,
    ) -> KeptSection {
        let mut section = KeptSection {
            revision: candidate.revision,
            ..Default::default()
        };
        let mut rest = Vec::new();
        // Vertex count, then instance.
        let mut heads = Vec::<(u32, SkullInstance)>::new();
        for &(pos, state) in candidate.blocks {
            let head = self.still_skull(kept, shapes, scene, world, pos, state);
            match head {
                Some((mesh, vertices, profile)) => {
                    if !(world.live)(pos, state) {
                        continue;
                    }
                    if let Some((profile, look)) = profile
                        && !section.skins.iter().any(|(known, ..)| *known == profile)
                    {
                        section.skins.push((profile, pos, look));
                    }
                    let light = vertex_light(scene.world.light(pos[0], pos[1], pos[2]));
                    let block = pos;
                    heads.push((vertices, SkullInstance { block, mesh, light }));
                }
                None => rest.push((pos, state)),
            }
        }
        if heads.is_empty() {
            return section;
        }
        heads.sort_by_key(|(vertices, _)| *vertices);
        let mut runs = Vec::<SkullRun>::new();
        for (index, (vertices, _)) in heads.iter().enumerate() {
            match runs.last_mut() {
                Some(run) if run.vertices == *vertices => run.count += 1,
                _ => runs.push(SkullRun {
                    vertices: *vertices,
                    first: index as u32,
                    count: 1,
                }),
            }
        }
        section.rest = Some(rest.into());
        section.drawn = Some(SkullSection {
            section: candidate.section,
            revision: next_static_snapshot_revision(),
            instances: heads.into_iter().map(|(_, head)| head).collect(),
            runs: runs.into(),
        });
        section
    }

    /// The mesh of the head at `pos` if it holds still, with its profile's look.
    fn still_skull(
        &self,
        kept: &mut StillSkulls,
        shapes: &BlockEntityShapes,
        scene: &Scene,
        world: &SkullWorld,
        pos: [i32; 3],
        state: u32,
    ) -> Option<(u32, u32, Option<(u64, SkinLook)>)> {
        let kind = self.kind(state);
        let Kind::Skull {
            kind: skull,
            powered,
            ..
        } = kind
        else {
            return None;
        };
        // A dragon or piglin head moves while powered, and then stays where it stopped.
        if matches!(skull, SkullType::Dragon | SkullType::Piglin)
            && (*powered || (scene.anim)(pos, AnimKind::Skull).skull != (false, 0))
        {
            return None;
        }
        let profile = match skull {
            SkullType::Player => (world.profile)(pos),
            _ => None,
        };
        if profile.is_some() && world.profiles_every_frame {
            return None;
        }
        let look = match profile {
            Some(_) => skin_look(scene, pos),
            None => SkinLook::default(),
        };
        let key = (state, look.clone());
        let (first, count) = match kept.meshes.get(&key) {
            Some(mesh) => *mesh,
            None => {
                let mut vertices = Vec::new();
                self.render_one(
                    shapes,
                    scene,
                    pos,
                    kind,
                    Mat4::IDENTITY,
                    0,
                    diffuse_lights(scene.nether),
                    false,
                    true,
                    &mut vertices,
                );
                if vertices.is_empty() || kept.corners.len() + vertices.len() > MAX_CORNERS {
                    return None;
                }
                let first = kept.corners.len() as u32;
                Arc::make_mut(&mut kept.corners).extend(vertices.iter().map(|v| {
                    let mut corner = SkullCorner::default();
                    corner[..11].copy_from_slice(bytemuck::cast_slice(std::slice::from_ref(v)));
                    corner
                }));
                kept.corners_revision = next_static_snapshot_revision();
                let mesh = (first, vertices.len() as u32);
                kept.meshes.insert(key, mesh);
                mesh
            }
        };
        Some((first, count, profile.map(|profile| (profile, look))))
    }
}
