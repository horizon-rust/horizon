//! The candidate budget bounds a scan, never a movement: a movement big enough
//! to pass the caller's budget is walked in full, as vanilla's uncounted
//! collision walk does (#6124).
use horizon_core::{
    geometry::{Aabb, Vec3, VoxelShape},
    position::{BlockPos, ChunkPos},
};
use horizon_world::{
    block_collision_scan::{BlockCollisionWorld, CollisionBlock, scan_cells},
    collision_context::CollisionContext,
    entity_obstruction::EntityIdentity,
    registry::BlockStateId,
    world_movement::{EntityMovementWorld, MovementRequest, resolve_world_movement},
};
use std::io;

/// Open air: every cell is reachable and has no shape, so a scan visits all of
/// them and the element count is the walk it performed.
struct OpenAir {
    cells: usize,
}
impl BlockCollisionWorld for OpenAir {
    type Error = io::Error;
    type Chunk = ();
    fn collision_chunk(&mut self, _: ChunkPos) -> io::Result<Option<()>> {
        Ok(Some(()))
    }
    fn collision_block(&mut self, _: (), _: BlockPos) -> io::Result<CollisionBlock> {
        self.cells += 1;
        Ok(CollisionBlock {
            state: BlockStateId(0),
            large_collision_shape: false,
            moving_piston: false,
            empty_shape: true,
        })
    }
    fn is_suffocating(&mut self, _: (), _: CollisionBlock, _: BlockPos) -> io::Result<bool> {
        unreachable!()
    }
    fn context_shape(
        &mut self,
        _: CollisionBlock,
        _: BlockPos,
        _: &CollisionContext<'_>,
    ) -> io::Result<VoxelShape> {
        unreachable!()
    }
}
impl EntityMovementWorld for OpenAir {
    type Error = io::Error;
    fn entity_collisions(&mut self, _: EntityIdentity, _: Aabb) -> io::Result<Vec<VoxelShape>> {
        Ok(Vec::new())
    }
    fn movement_border(&mut self, _: EntityIdentity, _: Aabb) -> io::Result<Option<VoxelShape>> {
        Ok(None)
    }
}

fn player() -> Aabb {
    Aabb::new(Vec3::new(0.5, 64.0, 0.5), Vec3::new(1.1, 65.8, 1.1))
}

fn resolve(movement: Vec3, candidate_budget: usize) -> (Vec3, OpenAir) {
    let mut world = OpenAir { cells: 0 };
    let resolved = resolve_world_movement(
        &mut world,
        MovementRequest {
            entity: EntityIdentity(0),
            context: CollisionContext::empty(false),
            bounds: player(),
            movement,
            max_step: 0.6,
            on_ground: true,
            candidate_budget,
        },
    )
    .expect("a movement is never aborted by the candidate budget");
    (resolved, world)
}

#[test]
fn a_diagonal_sweep_past_the_budget_is_walked_in_full() {
    // 40 blocks each way pads to about 42 x 4 x 42 cells, far past the budget.
    let movement = Vec3::new(40.0, 0.0, 40.0);
    let sweep = scan_cells(player().expand_towards(movement)).expect("a scannable box");
    assert!(sweep > 1_000, "the sweep is {sweep} cells");
    let (resolved, world) = resolve(movement, 10);
    assert_eq!(resolved, movement);
    assert!(
        world.cells > 0,
        "the whole sweep was walked: {} cells",
        world.cells
    );
}

#[test]
fn scan_cells_covers_what_the_scan_visits() {
    // The count includes the corners the cursor skips, so it is an upper bound
    // on the walk that is never short of it by more than the eight corners.
    for movement in [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, -0.5, 2.0),
        Vec3::new(40.0, 3.0, 40.0),
    ] {
        let (_, world) = resolve(movement, 0);
        let sweep = scan_cells(player().expand_towards(movement)).expect("a scannable box");
        if movement.length_squared() == 0.0 {
            // A zero movement is never scanned.
            assert_eq!(world.cells, 0);
        } else {
            assert!(world.cells <= sweep, "movement {movement:?}");
            assert!(sweep - world.cells <= 8, "movement {movement:?}");
        }
    }
}

#[test]
fn ordinary_movements_are_unchanged() {
    // Resolved movement does not depend on the budget once it covers the sweep.
    for movement in [
        Vec3::new(0.2, -0.0784, 0.1),
        Vec3::new(1.0, 0.0, -3.0),
        Vec3::new(0.0, -0.5, 0.0),
    ] {
        assert_eq!(
            resolve(movement, 1_000_000).0,
            resolve(movement, 1).0,
            "movement {movement:?}"
        );
    }
}

/// A world of cubes, slabs and fences strewn by position, one cell in `one_in` of them solid, with an entity's box
/// and a wall in it. `far`: its chunks stay as they are, so a far move may be resolved axis by axis; without it the
/// whole box is collected, the reference.
struct Strewn {
    one_in: u64,
    /// The lowest cells are all solid.
    floor: i32,
    far: bool,
    entity: Option<Aabb>,
    wall: bool,
    reads: usize,
}
impl Strewn {
    /// 0 air, 1 cube, 2 slab, 3 fence.
    fn kind(&self, p: BlockPos) -> u32 {
        if p.y < self.floor {
            return 1;
        }
        let mut h = (p.x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (p.y as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
            ^ (p.z as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
        h = (h ^ (h >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 32;
        if h.is_multiple_of(self.one_in) {
            1 + (h / self.one_in % 3) as u32
        } else {
            0
        }
    }
}
impl BlockCollisionWorld for Strewn {
    type Error = io::Error;
    type Chunk = ();
    fn collision_chunk(&mut self, _: ChunkPos) -> io::Result<Option<()>> {
        Ok(Some(()))
    }
    fn collision_block(&mut self, _: (), p: BlockPos) -> io::Result<CollisionBlock> {
        self.reads += 1;
        let kind = self.kind(p);
        Ok(CollisionBlock {
            state: BlockStateId(kind),
            large_collision_shape: kind == 3,
            moving_piston: false,
            empty_shape: kind == 0,
        })
    }
    fn is_suffocating(&mut self, _: (), _: CollisionBlock, _: BlockPos) -> io::Result<bool> {
        unreachable!()
    }
    fn context_shape(
        &mut self,
        block: CollisionBlock,
        _: BlockPos,
        _: &CollisionContext<'_>,
    ) -> io::Result<VoxelShape> {
        let shape = |min: [f64; 3], max: [f64; 3]| {
            VoxelShape::from_box(Aabb::new(
                Vec3::new(min[0], min[1], min[2]),
                Vec3::new(max[0], max[1], max[2]),
            ))
            .map_err(io::Error::other)
        };
        match block.state.0 {
            1 => Ok(VoxelShape::block()),
            2 => shape([0.0; 3], [1.0, 0.5, 1.0]),
            _ => shape([0.375, 0.0, 0.375], [0.625, 1.5, 0.625]),
        }
    }
    fn missing_chunks_stay_missing(&self) -> bool {
        self.far
    }
    fn far_moves_read_their_path(&self) -> bool {
        self.far
    }
}
impl EntityMovementWorld for Strewn {
    type Error = io::Error;
    fn entity_collisions(&mut self, _: EntityIdentity, box_: Aabb) -> io::Result<Vec<VoxelShape>> {
        self.entity
            .filter(|e| e.intersects(box_))
            .map(|e| VoxelShape::from_box(e).map_err(io::Error::other))
            .into_iter()
            .collect()
    }
    fn movement_border(&mut self, _: EntityIdentity, _: Aabb) -> io::Result<Option<VoxelShape>> {
        let far = Vec3::new(f64::from(1 << 20), f64::from(1 << 20), f64::from(1 << 20));
        let wall = Aabb::new(Vec3::new(30.0, -far.y, -far.z), far);
        self.wall
            .then(|| VoxelShape::from_box(wall).map_err(io::Error::other))
            .transpose()
    }
}
fn resolve_in(world: &mut Strewn, bounds: Aabb, movement: Vec3) -> [u64; 3] {
    resolve_world_movement(
        world,
        MovementRequest {
            entity: EntityIdentity(0),
            context: CollisionContext::empty(false),
            bounds,
            movement,
            max_step: 0.0,
            on_ground: false,
            candidate_budget: 1_000_000,
        },
    )
    .unwrap()
    .components()
    .map(f64::to_bits)
}

#[test]
fn a_far_move_ends_where_the_whole_box_of_blocks_ends_it() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1_u64 << 53) as f64
    };
    let (mut free, mut stopped, mut touching, mut fewer) = (0, 0, 0, 0);
    for case in 0..4_000 {
        let size = [0.98, 0.25, 0.5, 1.0][case % 4];
        // Mostly against a block's face, give or take the last digits, as a body at rest lies.
        let mut edge = || {
            let at = (next() * 40.0 - 20.0).round();
            match (next() * 5.0) as u32 {
                0 => at + next(),
                1 => at - size,
                2 => (at - size).next_up(),
                3 => (at - size).next_down(),
                _ => at + [0.0, 1.0e-8, -1.0e-8, 3.0e-16][(next() * 4.0) as usize],
            }
        };
        let min = Vec3::new(edge(), edge().abs() + 1.0, edge());
        let bounds = Aabb::new(min, min.add_vector(Vec3::new(size, size, size)));
        let mut speed = || {
            let v = (next() - 0.5) * 70.0;
            match (next() * 12.0) as u32 {
                0 => 0.0,
                1 => -0.0,
                2 => v * 1.0e-9,
                3 => v.signum() * 1.0e-7,
                _ => v,
            }
        };
        let movement = Vec3::new(speed(), speed(), speed());
        let entity = (case % 3 == 0).then(|| {
            let at = min.add_vector(movement.scale(next()));
            Aabb::new(at, at.add_vector(Vec3::new(1.5, 0.6, 1.5)))
        });
        let mut world = Strewn {
            one_in: [4, 40, 400, 20_000][(next() * 4.0) as usize],
            floor: [-1000, 0, 1][case % 3],
            far: false,
            entity,
            wall: case % 5 == 0,
            reads: 0,
        };
        let whole = resolve_in(&mut world, bounds, movement);
        let whole_reads = std::mem::take(&mut world.reads);
        world.far = true;
        let far = resolve_in(&mut world, bounds, movement);
        assert_eq!(
            far.map(f64::from_bits),
            whole.map(f64::from_bits),
            "{bounds:?} by {movement:?}"
        );
        assert_eq!(far, whole, "{bounds:?} by {movement:?}: a zero's sign");
        if whole == movement.components().map(f64::to_bits) {
            free += 1;
        } else {
            stopped += 1;
        }
        if (0..3).any(|i| movement.components()[i].abs() > 1.0e-7 && far[i] == 0) {
            touching += 1;
        }
        fewer += usize::from(world.reads * 4 < whole_reads);
    }
    assert!(
        free > 500 && stopped > 1_000 && touching > 100 && fewer > 200,
        "{free} free, {stopped} stopped, {touching} touching, {fewer} with fewer reads"
    );
}

/// Blasts that go off together give a body hundreds of blocks of speed: what its move reads goes by the length of
/// the way, not by the size of the box around it.
#[test]
fn a_far_move_reads_blocks_by_its_length() {
    let mut reads = [150.0, 300.0].map(|speed| {
        let mut world = Strewn {
            one_in: u64::MAX,
            floor: -1000,
            far: true,
            entity: None,
            wall: false,
            reads: 0,
        };
        let at = Vec3::new(0.01, 64.0, 0.01);
        let bounds = Aabb::new(at, at.add_vector(Vec3::new(0.98, 0.98, 0.98)));
        let movement = Vec3::new(speed, speed, -speed);
        let moved = resolve_in(&mut world, bounds, movement);
        assert_eq!(moved, movement.components().map(f64::to_bits));
        world.reads
    });
    reads.sort_unstable();
    assert!(
        reads[1] < 300 * 300 && reads[1] < 3 * reads[0],
        "{reads:?} blocks read for 150 and 300 blocks each way"
    );
}
