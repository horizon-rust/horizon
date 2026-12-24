# Chunk loading on the GPU

**GPU Chunk Loading** (Performance, "Chunk loading"; `gpuChunkLoading` in `horizon-graphics.txt`; off by default)
makes new terrain, lights new columns and meshes sections in compute shaders. The results are the CPU's: every block,
biome, heightmap, light level and quad. It applies from the next world load.

| Step | Where | Falls back to the CPU |
| --- | --- | --- |
| Terrain: density, aquifers, ore veins, carvers, biomes, surface rules, heightmaps | `horizon-gpu-terrain` | other dimensions, changed worldgen the shaders don't know, chunks next to ones from before 1.18 |
| Structures, features (ores, trees, ...) | CPU | always there |
| Light of whole new columns | `horizon-client-render/src/streaming/gpu_light.rs` | light changes in loaded chunks, blocks with a dampening other than 0, 1 and 15 |
| Meshes | `horizon-client-render/src/streaming/gpu_mesh.rs` | settings other than the defaults for smooth light, biome blend, leaves and ice; shader packs, connected textures, Better Grass; mods that change how blocks look; far terrain and Simple Distant Chunks; chunks of another height; fewer than 256 sections a second, such as blocks that change |

In single player the server's level makes and lights the chunks, and the client's meshes them.

## What it needs

`horizon-gpu-compute` opens a Vulkan device of its own, whatever the renderer draws with, and only uses a compute-only
queue, so frames don't wait for it. It takes a discrete GPU with 6 GB or more on Vulkan 1.3 that can do `f32` rounded to
even with signed zeros, infinities and NaN kept, `f64`, 64-bit integers and subgroup arithmetic. Anything else keeps
the CPU, and the log says why. macOS always does.

The first world load compiles the shaders in the background, which takes seconds; the CPU makes the chunks until
they are ready. The driver's cache in `.horizon-cache/gpu` makes later loads quick. After 10 seconds without work the
video memory is given back.

## How it stays right

- **The shaders are exact.** `tools/gpu_shaders.py` forbids contraction in every float operation and fixes the rounding.
  Java's `Math` is done in integers or `f64` where `f32` would differ.
- **A device proves itself.** Until a program has made enough results on this device and driver (512 chunks, 512
  columns, 4096 sections), the CPU makes them too, they are compared, and the CPU's are used. One difference, or three
  starts that ended in a crash, and that program is refused on this device until the shaders or the driver change. After that, one column in 256 is still
  compared, as a data or resource pack can bring something new.
- **Errors go to the CPU.** A lost device, a full list or no memory costs time, never a chunk.
- `HORIZON_CHECK_GPU_CHUNKS=1` compares everything, always.

## Shaders and game data

The `.spv` files beside the shaders hold no game data. `horizon_gpu_compute::spirv::Module` fills in constants,
tables and the bodies of stub functions when a level opens: `horizon-gpu-terrain/src/density.rs` writes the density
functions of the live generator as SPIR-V, `rules.rs` its surface rules, and
`horizon-client-render/src/mesher/gpu_tables.rs` the models. A data pack that changes noise or rules is then either done
right or refused, never guessed.

After a change to a shader:

```sh
python3 tools/gpu_shaders.py            # needs glslc and spirv-tools
python3 tools/gpu_shaders.py --check    # whether each .spv is made of its sources; needs neither
```

## Check and measure

Both need a GPU and the prepared game files.

```sh
# terrain alone against the CPU: seed, first chunk, tiles a side
cargo run --release -p horizon-gpu-terrain --example gpu_terrain_check -- <game files> <cache folder> 42 0,0 4
# a whole load without a window: --compare checks every step, without --gpu it is the CPU's time
cargo run --release -p horizon-client-lib --features game-allocator --example world_load_bench -- \
    <game files> --seed 1234 --radius 32 --gpu <cache folder> --compare
```

Both runs of the bench print a checksum of the blocks and the light, which must be the same.
