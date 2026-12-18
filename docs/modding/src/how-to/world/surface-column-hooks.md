# Surface column hooks

Register a `SurfaceColumnHook` in `Hooks::register` to change the blocks of a chunk's columns while
the game builds their surface, where a Java mod would put a mixin into
`SurfaceSystem.buildSurface`. Nature's Spirit builds tall sugi and desert pillars this way: for
every column of its biomes it reads a few noises and, where they say so, fills the air above the
terrain with the level's default block.

```rust,ignore
use mod_api::{Hooks, Registrar, RegistrationContext, SurfaceColumnContext, SurfaceColumnHook};

struct Pillars;
impl SurfaceColumnHook for Pillars {
    fn column(&self, context: &mut dyn SurfaceColumnContext) {
        let (x, z) = (f64::from(context.x()), f64::from(context.z()));
        // noise 0 is the first id given at registration
        let height = (context.noise(0, x, 0.0, z) * 30.0).ceil() as i32;
        let stone = context.default_block();
        for y in context.surface_y()..context.surface_y() + height {
            if context.block(y).is_some_and(|state| context.is_air(state)) {
                context.set_block(y, stone);
            }
        }
    }
}

struct MyMod;
#[mod_api::horizon_mod]
impl Hooks for MyMod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        r.register_surface_column_hook(&["mymod:dunes"], &["mymod:pillar"], Pillars);
    }
}
```

`register_surface_column_hook(biomes, noises, hook)` takes the biome ids the hook runs in and the
world noises it reads, both as namespaced ids. A noise is a `worldgen/noise` entry (`amplitudes`
and `firstOctave`) of the mod's data pack, or a vanilla one; the game creates it from the world
seed as it does for its own noises, so `context.noise(0, x, y, z)` is the `NormalNoise.getValue` a
Java mixin gets from `RandomState.getOrCreateNoise`. The index counts the ids you listed. A hook
that names a noise the world has no definition for is skipped with a warning when the world opens.

## When it runs

For each column of a chunk's surface stage whose biome (read at the column's surface, as the stage
reads it) is one of the ones you named, in registration order, right before the stage's own
eroded-badlands step and its surface rules for that column. That is where a mixin at the first
`matchesKey` of `buildSurface` runs, so the column holds the terrain as the noise stage left it and
what you write is seen by the surface rules, the way a Java mixin's is. Columns of the chunk before
this one are finished; the ones after are not started. Nothing runs where no named biome can occur
around the chunk, and no biome is read there.

It runs on the worldgen worker threads, many chunks at once, so a hook keeps no mutable state and
writes deterministically from the world seed and the column.

## What the context gives

| Method | What it is |
| --- | --- |
| `x`, `z` | The column's world coordinates |
| `surface_y` | The first free Y above the column's `WORLD_SURFACE_WG` heightmap (`getHeight + 1`), read before your hook ran |
| `min_y` | The chunk's lowest block Y |
| `biome` | The column's biome id |
| `default_block` | The level's default block (stone in the overworld), a Java mixin's `SurfaceSystem.defaultState` |
| `noise(index, x, y, z)` | One of the noises you registered with, `0.0` for an index past the list |
| `block(y)`, `set_block(y, state)` | Read and write the column's block at `y`; writes keep the heightmaps current as the stage's own do, and a `y` outside the chunk's height is ignored |
| `is_air`, `metadata` | Test a state for air, borrow the block metadata to read names and properties |

Surface column hooks are native only: a WebAssembly mod's `register_surface_column_hook` stops
loading with a message.
