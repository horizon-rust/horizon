# Connected textures a mod picks

Casings, vaults, tank windows and framed glass draw one big picture across many blocks: each face shows the
tile of a sheet that matches which neighbours it joins. Resource-pack connected textures (OptiFine's CTM, Fusion)
join a face to the neighbours of the same block, or with `connect=state` to those of the very same block state. When
joining depends on more than that (a vault joins the vault blocks whose `axis` and `large` match, whatever their other
properties; a tank's window depends on the tank's shape), a client native mod picks each face's tile itself, as
Create's `ConnectedTextureBehaviour` and `CTSpriteShiftEntry` do. In Horizon that is a `FaceSpritePicker`,
registered once in `register_face_sprite_pickers`.

```rust,ignore
use mod_api::prelude::*;
use mod_api::{
    BlockAndTintGetter, Direction, FaceSpritePicker, PickedFace, RegisterFaceSpritePickersEvent,
    SpritePick,
};
use std::sync::Arc;

/// Sprites of the registration, by index.
const OWN: u32 = 0;
const SHEET: u32 = 1;

/// A vault side joins the vault blocks beside it that belong to the same vault: the ones whose
/// `axis` and `large` properties match. The sheet is 4 by 4 tiles; the tile is the join mask.
struct VaultSides;
impl FaceSpritePicker for VaultSides {
    fn pick(&self, face: &PickedFace<'_>, level: &dyn BlockAndTintGetter) -> SpritePick {
        if face.sprite != OWN || matches!(face.side, Direction::Up | Direction::Down) {
            return SpritePick::Keep;
        }
        let same = |offset: [i32; 3]| {
            let pos = [0, 1, 2].map(|i| face.pos[i] + offset[i]);
            let other = level.block_state(pos);
            let property = |state: &mod_api::BlockState, name| {
                state.property(face.metadata, name).ok().flatten()
            };
            other == *face.state
                || other.block() == face.state.block()
                    && property(&other, "axis") == property(face.state, "axis")
                    && property(&other, "large") == property(face.state, "large")
        };
        // Left and right along the face, seen from outside it.
        let [rx, rz] = match face.side {
            Direction::North => [-1, 0],
            Direction::South => [1, 0],
            Direction::West => [0, 1],
            _ => [0, -1],
        };
        let mask = u32::from(same([0, 1, 0]))
            | u32::from(same([0, -1, 0])) << 1
            | u32::from(same([-rx, 0, -rz])) << 2
            | u32::from(same([rx, 0, rz])) << 3;
        let (column, row) = ((mask % 4) as f32, (mask / 4) as f32);
        SpritePick::Sprite {
            sprite: SHEET,
            uv: [column / 4.0, row / 4.0, (column + 1.0) / 4.0, (row + 1.0) / 4.0],
        }
    }
}

impl Hooks for MyMod {
    fn register_face_sprite_pickers(
        &self,
        _context: &RegistrationContext,
        event: &mut RegisterFaceSpritePickersEvent<'_>,
    ) {
        event.pickers.register(
            Arc::new(VaultSides),
            vec!["mymod:item_vault".into()],
            vec!["mymod:block/vault_side".into(), "mymod:block/vault_side_connected".into()],
        );
    }
}
```

What the mesher does with it:

- It asks only for the faces of the registered blocks whose own sprite is in the list, every time their section
  meshes, on its worker threads. `face.sprite` says which one. Every other block, and every block while no mod
  registers a picker, meshes as before without a call into a mod.
- Every sprite in the list goes into the block atlas at each resource load, so a sheet that no block model names
  is there to pick. A resource pack can replace those textures like any other.
- `SpritePick::Sprite { sprite, uv }` draws the face with that sprite, its texture coordinates squeezed into the
  rectangle `uv`: a face that showed the whole of its own sprite shows that rectangle of the new one. The face
  keeps its tint, light, shading and render pass. A sprite index past the list or a `uv` outside 0 to 1 keeps the
  face as it was, with one log line; a picker that panics is asked no more.
- A face drawn with an accepted `SpritePick::Sprite` skips resource-pack connected textures. Faces the picker
  answers with `SpritePick::Keep`, and the rest of the block, keep them.

`level` is the section's chunk and its eight neighbours: block states, their properties through
`face.metadata`, fluids, light and connection groups, but no live block entities. Keep shape and axis in block
state properties and use a connection group for membership. A block change remeshes the blocks within one of it, so
read only the face's own block, its six neighbours and the diagonals between them. A picker runs on several threads
at once and has no `Host`: keep it free of mutable state.

## Parts with the same state but different owners

For two adjacent walls of identical casings, give each multiblock a different `u64` and publish it for each
part on the server. Zero is a valid group. The number is opaque, shared by all mods and sent to clients: choose
distinct numbers for structures that must not join, and don't put private data in them.

```rust,ignore
// Native or Wasm. `level` is a LevelRef, `host` a server host.
let changed = level.set_connection_group(host, pos, Some(machine_id));
let current = level.connection_group(host, pos);
// On disassembly, if the casing stays in place:
level.set_connection_group(host, pos, None);
```

Add one line to a CTM rule in `assets/mymod/optifine/ctm/casing.properties`:

```properties
matchBlocks=mymod:casing
method=horizontal
tiles=0-3
horizon.connectGroup=true
```

This adds a condition to **each** neighbour test, including diagonals. The usual block, state, sprite or
height test must still pass. Both groups must be present and equal. Two missing groups never join. This does
not change block models, collision, ordinary face culling, or rules without the option. A native picker can
make the same check in `pick`, using the worker's immutable region rather than a live host:

```rust,ignore
let joined = level.connection_group(face.pos)
    .is_some_and(|id| level.connection_group(neighbour_pos) == Some(id));
```

- `set_connection_group` returns `true` only for a change. It refuses stale or parked handles, unloaded
  positions, air, positions outside build height and cells locked for transfer. There are at most 4,096
  groups per chunk column. At capacity change or clear an existing value before adding another.
- A group lives only while its block state and chunk remain. A different state (even another property
  value) clears it. Groups are **not saved**. Publish again after loading the chunk or replacing a part.
  `connection_group` reads on either side, returning `None` for an unavailable block or group.
- Writes are visible inside a transaction. Aborting restores the prior group along with any staged block
  without sending an update or remeshing. Inner commits merge into their parent; committing the outer
  transaction publishes the final values and remeshes affected sections on both sides of a border.
  Ordinary, non-transactional block changes still survive abort.
- Only a client that answers the `horizon:connection_groups` revision 1 query receives snapshots. A snapshot
  replaces the column's groups after its chunks or updates, excluding blocks hidden by a terrain view.
  The client holds at most 262,144 entries across its level, viewed levels and outstanding mesh snapshots.
  It drops data for unknown columns and discards a replacement that cannot fit, including the stale table.
  Missing data means separate parts until the next successful snapshot. No vanilla packet changes.

To check the boundary, place two casings at `(15, 63, 5)` and `(16, 63, 5)`. Matching groups give the two
ends of the row; clearing or changing either gives two isolated tiles. Repeat the change inside an aborted
transaction: both ends should stay joined. Committing it should change both tiles without a block update.

## Joins by block alone: no code

A mod's assets are a resource layer under the player's packs, so where joining depends on the block alone (a casing
joining casings of its own kind, shingles, framed glass) a content mod needs no picker: it ships OptiFine CTM
properties files for its blocks under `assets/<namespace>/optifine/ctm/` (`matchBlocks=mymod:andesite_casing`,
`method=ctm`, `tiles=0-46`), which the game reads as it reads a resource pack's, and a player's pack can still
replace them. Pick in code what those rules can't say. The hook's notes are in the
[hook notes](../../reference/hook-notes.md#face-sprite-pickers).
