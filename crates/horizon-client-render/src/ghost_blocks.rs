//! Ghost blocks: block states a client mod has drawn in place of the server's
//! (`ClientHost::client_set_block`). They are kept beside the world's chunks and never written
//! into them, so every reader of the world (collision, raycasts, prediction, block entities,
//! light, saved terrain, mods) sees the server's blocks. What draws a block asks here: the mesh
//! jobs, through [`GhostBlocks::draw_over`], and what hides or shows things behind and at a
//! drawn block, through [`World::drawn_block`].
use crate::{
    chunk::{Chunk, Light},
    fast_hash::{FxHashMap, FxHashSet},
    mesher::Region,
    world::World,
};
use horizon_core::chunk_alias::LevelAlias;
use horizon_world::registry::BlockStateId;
use std::sync::Arc;

const SIDES: [[i32; 3]; 6] = [
    [0, 1, 0],
    [0, -1, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 0, 1],
    [0, 0, -1],
];
/// How far a light level reaches.
const LIGHT_REACH: usize = 15;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Ghost {
    state: BlockStateId,
    /// The ghost's light dampening, when it is less than that of the server's block: the cell's
    /// stored light is that of the inside of the server's block (none, in stone), so a mesh job
    /// gives the cell the light that comes in from around it.
    opened: Option<u8>,
}

/// A level's ghost blocks, by stored column and stored position.
#[derive(Clone, Default)]
pub struct GhostBlocks {
    columns: FxHashMap<(i32, i32), FxHashMap<[i32; 3], Ghost>>,
    /// Counts the changes, for what keeps an answer about the drawn blocks.
    revision: u64,
    /// Cells whose light may have changed what the opened ghosts around them show, since
    /// [`World::remesh_opened_ghosts`].
    relit: Vec<[i32; 3]>,
}

impl GhostBlocks {
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// The state drawn at a stored position in place of the server's.
    #[inline]
    pub fn at(&self, pos: [i32; 3]) -> Option<BlockStateId> {
        if self.columns.is_empty() {
            return None;
        }
        self.ghost(pos).map(|ghost| ghost.state)
    }
    fn ghost(&self, pos: [i32; 3]) -> Option<Ghost> {
        self.columns
            .get(&(pos[0] >> 4, pos[2] >> 4))?
            .get(&pos)
            .copied()
    }
    fn remove(&mut self, pos: [i32; 3]) -> Option<Ghost> {
        let column = (pos[0] >> 4, pos[2] >> 4);
        let ghosts = self.columns.get_mut(&column)?;
        let ghost = ghosts.remove(&pos);
        if ghosts.is_empty() {
            self.columns.remove(&column);
        }
        ghost
    }

    /// Puts the ghosts into a mesh job's copy of the columns around column (`x`, `z`): their
    /// states, and the light of the cells they open. The world's own chunks stay as they are.
    pub(crate) fn draw_over(&self, region: &mut Region, x: i32, z: i32, alias: &LevelAlias) {
        // By position from the centre column's corner: dampening, then packed light.
        let mut opened: FxHashMap<[i32; 3], (u8, u8)> = FxHashMap::default();
        for (dz, row) in region.iter_mut().enumerate() {
            for (dx, chunk) in row.iter_mut().enumerate() {
                let (dx, dz) = (dx as i32 - 1, dz as i32 - 1);
                let (Some(ghosts), Some(chunk)) =
                    (self.columns.get(&alias.chunk(x + dx, z + dz)), chunk)
                else {
                    continue;
                };
                let chunk = Arc::make_mut(chunk);
                for (&[bx, y, bz], ghost) in ghosts {
                    let (lx, lz) = (bx & 15, bz & 15);
                    chunk.set(lx, y, lz, ghost.state.0);
                    if let Some(dampening) = ghost.opened {
                        let light = chunk.light(lx, y, lz);
                        opened.insert([dx * 16 + lx, y, dz * 16 + lz], (dampening, light));
                    }
                }
            }
        }
        if !opened.is_empty() {
            light_opened(region, &mut opened);
        }
    }
}

/// The chunk of `region` holding a position counted from the centre column's corner.
fn chunk_of(region: &Region, [x, _, z]: [i32; 3]) -> Option<&Chunk> {
    let (dx, dz) = ((x >> 4) + 1, (z >> 4) + 1);
    region
        .get(usize::try_from(dz).ok()?)?
        .get(usize::try_from(dx).ok()?)?
        .as_deref()
}

/// Lets the light around the `opened` cells into them and on through each other, losing a level
/// per block as light does (full sky light falls straight down through clear cells without
/// loss), and writes it into `region`. Light only adds: a cell keeps what it had.
fn light_opened(region: &mut Region, opened: &mut FxHashMap<[i32; 3], (u8, u8)>) {
    let mut waiting: Vec<[i32; 3]> = opened.keys().copied().collect();
    let mut changed: FxHashMap<(i32, i32, usize), Vec<(usize, u8)>> = FxHashMap::default();
    let mut raised = FxHashSet::default();
    while let Some(at) = waiting.pop() {
        let (dampening, light) = opened[&at];
        let loss = dampening.max(1);
        let (mut sky, mut block) = (light >> 4, light & 15);
        for side in SIDES {
            let next = [at[0] + side[0], at[1] + side[1], at[2] + side[2]];
            let from = match opened.get(&next) {
                Some(&(_, light)) => light,
                None => match chunk_of(region, next) {
                    Some(chunk) => chunk.light(next[0] & 15, next[1], next[2] & 15),
                    None => continue,
                },
            };
            let falls = side == [0, 1, 0] && from >> 4 == 15 && dampening == 0;
            sky = sky.max((from >> 4).saturating_sub(if falls { 0 } else { loss }));
            block = block.max((from & 15).saturating_sub(loss));
        }
        let lit = sky << 4 | block;
        if lit != light {
            opened.insert(at, (dampening, lit));
            raised.insert(at);
            waiting.extend(
                SIDES
                    .iter()
                    .map(|side| [at[0] + side[0], at[1] + side[1], at[2] + side[2]])
                    .filter(|next| opened.contains_key(next)),
            );
        }
    }
    for at @ [x, y, z] in raised {
        if let Some(section) = chunk_of(region, at).and_then(|chunk| chunk.section_index(y)) {
            let cell = crate::chunk::index(x & 15, y, z & 15);
            changed
                .entry((x >> 4, z >> 4, section))
                .or_default()
                .push((cell, opened[&at].1));
        }
    }
    for ((cx, cz, section), cells) in changed {
        if let Some(chunk) = &mut region[(cz + 1) as usize][(cx + 1) as usize] {
            let section = Arc::make_mut(&mut Arc::make_mut(chunk).sections[section]);
            let mut light = section.light.to_array();
            for (cell, lit) in cells {
                light[cell] = lit;
            }
            section.light = Light::packed(light);
        }
    }
}

impl World {
    /// The state drawn at a position: a client mod's ghost block, else the world's block.
    #[inline]
    pub fn drawn_block(&self, x: i32, y: i32, z: i32) -> BlockStateId {
        if !self.ghosts.is_empty() {
            let (sx, sz) = self.stored_column(x, z);
            if let Some(state) = self.ghosts.at([sx, y, sz]) {
                return state;
            }
        }
        self.block(x, y, z)
    }

    /// Has `state` drawn at `pos` in place of the world's block, until [`Self::end_ghost`].
    /// Drawing the block the world has there is no ghost and ends the one there was.
    /// `dampening` is the light engine's, by state. False when `pos` is not loaded.
    pub fn set_ghost(
        &mut self,
        [x, y, z]: [i32; 3],
        state: BlockStateId,
        dampening: impl Fn(BlockStateId) -> u8,
    ) -> bool {
        if !self.is_loaded_at(x, y, z) {
            return false;
        }
        let server = self.block(x, y, z);
        if state == server {
            self.end_ghost([x, y, z]);
            return true;
        }
        let through = dampening(state);
        let ghost = Ghost {
            state,
            opened: (through < dampening(server)).then_some(through),
        };
        let (x, z) = self.stored_column(x, z);
        let pos = [x, y, z];
        let old = self.ghosts.ghost(pos);
        if old != Some(ghost) {
            Arc::make_mut(&mut self.ghosts)
                .columns
                .entry((x >> 4, z >> 4))
                .or_default()
                .insert(pos, ghost);
            self.ghost_changed(pos, [old, Some(ghost)]);
        }
        true
    }

    /// Has the world's block drawn at `pos` again. False when no ghost was there.
    pub fn end_ghost(&mut self, [x, y, z]: [i32; 3]) -> bool {
        if self.ghosts.is_empty() {
            return false;
        }
        let (x, z) = self.stored_column(x, z);
        let pos = [x, y, z];
        if self.ghosts.ghost(pos).is_none() {
            return false;
        }
        let old = Arc::make_mut(&mut self.ghosts).remove(pos);
        self.ghost_changed(pos, [old, None]);
        true
    }

    /// Ends every ghost in a stored column: its chunk goes, or the server sent it again.
    pub fn end_column_ghosts(&mut self, column: (i32, i32)) {
        if !self.ghosts.columns.contains_key(&column) {
            return;
        }
        let ended = Arc::make_mut(&mut self.ghosts).columns.remove(&column);
        for (pos, ghost) in ended.into_iter().flatten() {
            self.ghost_changed(pos, [Some(ghost), None]);
        }
    }

    /// Ends every ghost: the level is left, or entered again.
    pub fn end_all_ghosts(&mut self) {
        let columns: Vec<_> = self.ghosts.columns.keys().copied().collect();
        for column in columns {
            self.end_column_ghosts(column);
        }
    }

    /// Queues what draws the cell at `pos` to be meshed again.
    fn ghost_changed(&mut self, pos @ [x, y, z]: [i32; 3], versions: [Option<Ghost>; 2]) {
        let ghosts = Arc::make_mut(&mut self.ghosts);
        ghosts.revision += 1;
        if versions.iter().flatten().any(|g| g.opened.is_some()) {
            ghosts.relit.push(pos);
        }
        self.mark_drawn_dirty(x, y, z);
    }

    /// The stored light in a section changed: the opened ghosts in it and beside it, which let
    /// that light in, are drawn again with those joined to them.
    pub(crate) fn light_changed_near_ghosts(&mut self, (x, sy, z): (i32, i32, i32)) {
        if self.ghosts.is_empty() {
            return;
        }
        let corner = [x * 16, self.bottom_y() + sy * 16, z * 16];
        let near = |pos: &[i32; 3]| (0..3).all(|a| (-1..=16).contains(&(pos[a] - corner[a])));
        let mut reached = Vec::new();
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(ghosts) = self.ghosts.columns.get(&(x + dx, z + dz)) {
                    reached.extend(
                        ghosts
                            .iter()
                            .filter(|(pos, ghost)| ghost.opened.is_some() && near(pos))
                            .map(|(&pos, _)| pos),
                    );
                }
            }
        }
        if !reached.is_empty() {
            Arc::make_mut(&mut self.ghosts).relit.extend(reached);
        }
    }

    /// Queues the sections of the opened ghosts whose light the changes since the last call can
    /// have reached: those joined to a changed cell by opened ghosts, up to a light level's reach.
    /// Once a frame, so that a mod setting many ghosts at once walks them once.
    pub fn remesh_opened_ghosts(&mut self) {
        if self.ghosts.relit.is_empty() {
            return;
        }
        let mut edge = std::mem::take(&mut Arc::make_mut(&mut self.ghosts).relit);
        let mut seen: FxHashSet<[i32; 3]> = edge.iter().copied().collect();
        for _ in 0..LIGHT_REACH {
            let mut next = Vec::new();
            for [x, y, z] in edge {
                for [dx, dy, dz] in SIDES {
                    let (nx, nz) = self.stored_column(x + dx, z + dz);
                    let at = [nx, y + dy, nz];
                    if self.ghosts.ghost(at).is_some_and(|g| g.opened.is_some()) && seen.insert(at)
                    {
                        self.mark_drawn_dirty(nx, at[1], nz);
                        next.push(at);
                    }
                }
            }
            edge = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::streaming::Streaming;

    const AIR: BlockStateId = BlockStateId(0);
    const STONE: BlockStateId = BlockStateId(1);
    const GLASS: BlockStateId = BlockStateId(2);

    fn dampening(state: BlockStateId) -> u8 {
        if state == STONE { 15 } else { 0 }
    }

    /// 3x3 columns, stone and dark below y 64, air under full sky light from there up.
    fn world() -> World {
        let mut world = World::new(AIR, 0);
        for z in -1..=1 {
            for x in -1..=1 {
                let mut chunk = Chunk::empty(x, z);
                for section in 0..chunk.section_index(64).unwrap() {
                    chunk.replace_blocks(section, &[STONE.0; 4096]);
                    Arc::make_mut(&mut chunk.sections[section]).light = Light::Uniform(0);
                }
                chunk.lit = true;
                world.chunks.insert((x, z), Arc::new(chunk));
            }
        }
        world
    }

    /// What a mesh job of column (0, 0) reads at a position: the block and its light.
    fn meshed(world: &World, [x, y, z]: [i32; 3]) -> (BlockStateId, u8) {
        let region = Streaming::region(world, 0, 0).unwrap();
        let chunk = chunk_of(&region, [x, y, z]).unwrap();
        (
            chunk.block(x & 15, y, z & 15),
            chunk.light(x & 15, y, z & 15),
        )
    }

    fn dirty(world: &World) -> Vec<(i32, i32, i32)> {
        let mut dirty: Vec<_> = (world.dirty_sections.columns())
            .flat_map(|((x, z), mask)| mask.iter().map(move |sy| (x, sy as i32, z)))
            .collect();
        dirty.sort_unstable();
        dirty
    }

    #[test]
    fn a_ghost_is_meshed_and_leaves_the_world_as_the_server_has_it() {
        let mut world = world();
        let before = world.chunks.get(&(0, 0)).unwrap().clone();
        assert!(world.set_ghost([0, 70, 5], GLASS, dampening));
        // Its section, and the one across the column's border that may draw a face against it.
        let sy = (70 - world.bottom_y()) >> 4;
        assert_eq!(dirty(&world), [(-1, sy, 0), (0, sy, 0)]);
        assert_eq!(meshed(&world, [0, 70, 5]), (GLASS, 0xF0));
        assert_eq!(world.drawn_block(0, 70, 5), GLASS);
        assert_eq!(world.block(0, 70, 5), AIR);
        assert!(Arc::ptr_eq(world.chunks.get(&(0, 0)).unwrap(), &before));
        assert!(world.light_edits.is_empty() && world.dirty_light.is_empty());

        world.dirty_sections.clear();
        assert!(world.end_ghost([0, 70, 5]));
        assert_eq!(dirty(&world), [(-1, sy, 0), (0, sy, 0)]);
        assert_eq!(meshed(&world, [0, 70, 5]), (AIR, 0xF0));
        assert!(!world.end_ghost([0, 70, 5]));
    }

    #[test]
    fn a_position_that_is_not_loaded_takes_no_ghost() {
        let mut world = world();
        assert!(!world.set_ghost([100, 70, 0], GLASS, dampening));
        assert!(!world.set_ghost([0, world.top_y(), 0], GLASS, dampening));
        assert!(!world.set_ghost([0, world.bottom_y() - 1, 0], GLASS, dampening));
        assert!(world.ghosts.is_empty());
    }

    #[test]
    fn drawing_the_servers_own_block_ends_the_ghost() {
        let mut world = world();
        assert!(world.set_ghost([3, 70, 3], GLASS, dampening));
        assert!(world.set_ghost([3, 70, 3], AIR, dampening));
        assert!(world.ghosts.is_empty());
        assert_eq!(meshed(&world, [3, 70, 3]).0, AIR);
    }

    /// A shaft of air ghosts down through dark stone and along it, over the column's border:
    /// the sky falls down the shaft undimmed and loses a level per block along the tunnel.
    #[test]
    fn light_comes_into_the_hole_an_air_ghost_opens() {
        let mut world = world();
        for y in 60..64 {
            assert!(world.set_ghost([14, y, 8], AIR, dampening));
        }
        for x in 15..18 {
            assert!(world.set_ghost([x, 60, 8], AIR, dampening));
        }
        assert_eq!(meshed(&world, [14, 63, 8]), (AIR, 0xF0));
        assert_eq!(meshed(&world, [14, 60, 8]), (AIR, 0xF0));
        assert_eq!(meshed(&world, [15, 60, 8]), (AIR, 0xE0));
        assert_eq!(meshed(&world, [17, 60, 8]), (AIR, 0xC0));
        // The stone around stays dark, and so does the world's own light.
        assert_eq!(meshed(&world, [13, 60, 8]), (STONE, 0));
        assert_eq!(world.light(14, 60, 8), 0);

        // Closing the shaft at the top darkens what it lit, two sections away too.
        world.remesh_opened_ghosts();
        world.dirty_sections.clear();
        assert!(world.end_ghost([14, 63, 8]));
        world.remesh_opened_ghosts();
        assert_eq!(meshed(&world, [17, 60, 8]), (AIR, 0));
        let sy = (60 - world.bottom_y()) >> 4;
        assert!(dirty(&world).contains(&(1, sy, 0)));
    }

    /// The world's light changes above a shaft's mouth: its far end, a section down, is drawn again.
    #[test]
    fn a_light_change_at_the_mouth_reaches_the_end_of_an_opened_tunnel() {
        let mut world = world();
        for y in 50..64 {
            assert!(world.set_ghost([8, y, 8], AIR, dampening));
        }
        world.remesh_opened_ghosts();
        world.dirty_sections.clear();
        let sy = (64 - world.bottom_y()) >> 4;
        world.light_changed_near_ghosts((0, sy, 0));
        world.remesh_opened_ghosts();
        assert!(dirty(&world).contains(&(0, sy - 1, 0)));
    }

    #[test]
    fn a_column_that_goes_takes_its_ghosts_and_no_others() {
        let mut world = world();
        for x in [-8, 24] {
            assert!(world.set_ghost([x, 70, 8], GLASS, dampening));
        }
        Streaming::take_remote_columns(&mut world, &FxHashSet::from_iter([(1, 0)]));
        assert_eq!(world.drawn_block(24, 70, 8), AIR);
        assert_eq!(world.drawn_block(-8, 70, 8), GLASS);
        world.end_all_ghosts();
        assert!(world.ghosts.is_empty());
    }
}
