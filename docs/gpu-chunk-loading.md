# Chunk loading on the GPU

**GPU Chunk Loading (Experimental)** (Performance, "Chunk loading"; `gpuChunkLoading` in `horizon-graphics.txt`; off by default)
makes new terrain and lights new columns in compute shaders. The results
are the CPU's: every block, biome, heightmap and light level. It applies from the next world load.

| Step | Where | Falls back to the CPU |
| --- | --- | --- |
| Terrain: density, aquifers, ore veins, carvers, biomes, surface rules, heightmaps | `horizon-gpu-terrain` | mods' dimensions, changed worldgen the shaders don't know, chunks next to ones from before 1.18 |
| Structures and features (ores, trees, ...): decoration | CPU | always there |
| Light of whole new columns | `horizon-client-render/src/streaming/gpu_light.rs` | light changes in loaded chunks, columns of more than 24 sections, blocks with a dampening other than 0, 1 and 15 |

The Overworld, the Nether and the End each have their own shaders, opened when the level first loads.

In single player the server's level makes and lights the chunks. The client's level meshes them, on the CPU.

The shaders write and read sections in the layouts the CPU stores them in (palette and packed indices, block biomes),
so a worker only copies words. A light job that finds every batch in use waits for one, rather than go to the CPU.

Terrain is made in tiles, two at a time: a tile's passes wait for each other, so one alone leaves the GPU partly idle.
The second has buffers and a queue of its own (`Kit::twin`). Without memory for it, tiles are made one at a time.

## What it needs

`horizon-gpu-compute` opens a Vulkan device of its own, whatever the renderer draws with, and only uses a compute-only
queue, so frames don't wait for it. It takes a discrete GPU with 6 GB or more on Vulkan 1.3 that can do `f32` rounded to
even with signed zeros, infinities and NaN kept, `f64` and 64-bit integers. Anything else keeps
the CPU, and the log says why. macOS always does.

The first world load compiles the shaders in the background, which takes seconds; the CPU makes the chunks until
they are ready. The driver's cache in `.horizon-cache/gpu` makes later loads quick. After 10 seconds without work the
video memory is given back, one buffer every 5 ms: freeing it all at once held up a frame. New work ends that at once.

The second terrain tile takes 140 to 212 MB of video memory.

## How it stays right

- **The shaders are exact.** `tools/gpu_shaders.py` forbids contraction in every float operation and fixes the rounding.
  Java's `Math` is done in integers or `f64` where `f32` would differ.
- **A device proves itself.** Until a program has made enough results on this device and driver (512 chunks, 512
  columns), the CPU makes them too, they are compared, and the CPU's are used. The CPU always fills its own biome
  cache so a rejected GPU result cannot affect a later comparison.
- **Changed data proves itself again.** The proof belongs to the finished shaders, with the level's numbers and tables in
  them. A data pack that changes a single number of the terrain starts a proof of its own.
- **A changed CPU generator has it proven again.** `TERRAIN` in `worldgen/generator/gpu.rs` is part of the proof: the digest of
  108 reference chunks, which a daily test compares with what the generator makes now, and a number to raise
  by hand for a change too rare to show in them. Light has only such a number, `CPU_LIGHT` in `gpu_light.rs`.
- **Proven programs are still sampled.** One chunk of every 16x16 square is compared for terrain and light, at
  another place in each square, and one more in every terrain tile. The place depends only on the chunk's position.
  Once a program has made 10,000 chunks in one session without a mismatch, that drops to one chunk of every
  64x64, and stays so until the shaders or driver change.
- **A mismatch disables the program.** Even a comparison that finishes after a world closes records a separate
  `.refused` file for that program and driver. Another worker finishing its checks cannot clear it.
- **So do three tries the driver did not survive.** Until a program is proven, a file counts each time the driver compiles,
  fills or runs it, and takes that back when the work ends well or the game is closed. A game killed in such a
  moment counts as a crash, as nothing tells the two apart.
- **Errors go to the CPU.** A full list or a long run of tied biomes sends the tile back to the CPU. If waiting
  for a Vulkan fence fails or takes more than five seconds, GPU chunk loading stops for the rest of the process.
  The game keeps the compute allocations until exit because the driver may still be using them.
- `HORIZON_CHECK_GPU_CHUNKS=1` compares everything, always.

## Shaders and game data

The `.spv` files beside the shaders hold no game data. `horizon_gpu_compute::spirv::Module` fills in constants,
tables and the bodies of stub functions when a level opens: `horizon-gpu-terrain/src/density.rs` writes the density
functions of the live generator as SPIR-V, and `rules.rs` its surface rules. A data pack that changes noise or rules is then either done
right or refused, never guessed.

After a change to a shader:

```sh
python3 tools/gpu_shaders.py            # needs glslc and spirv-tools, of the versions in its TOOLS
python3 tools/gpu_shaders.py --check    # whether each .spv is listed with its sources; needs neither
python3 tools/gpu_shaders.py --rebuild  # whether the sources really give each .spv; CI runs it when they change
python3 tools/ci/fetch_glslc.py DIR     # gets those versions, for x86-64 Linux
```

## Check and measure

In the real game only. `HORIZON_CHECK_GPU_CHUNKS=1` compares everything the GPU makes with the CPU's and logs what
differs; load times come from the game after a teleport to fresh terrain.

When two saves differ, repeat the run with GPU Chunk Loading off, a few times. One difference is main's own: on seed
`1234`, after `/pregen start 400 square 50000 50000` in the Overworld, the air at `50175 13 49951` should have block light
0, but the CPU can save a leftover 1 there that no block explains. Main (`978da9b5399`) did so in 12 of 12 worlds. With
the CPU changes of #32483 it was right in 3 of 11, and one of the other 8 had a leftover 2 at `50175 13 49952`. The two
worlds made with the setting on were right. It was the only such light in the 2,401 chunks counted. The cause is still unknown.

Where the shaders are fast enough to change what is ready first, one more thing varies: decoration depends on the order
chunks are decorated in, as vanilla's does ([Decoration order](world-generation.md#decoration-order)). `/pregen` keeps a fixed order, so
its saves can be compared block by block. A player who teleports away while the first view is still loading leaves a band
of chunks at its edge that differs between the setting on and off, by about 21,000 blocks in one test. The GPU's results
are not the cause. A tool used during development, not kept, decorated such a view again on the CPU in the order each run logged: both
runs differ from their replay by the same amount (15,906 blocks on, 15,869 off), all of it water, lava, leaves, fences and
gravel that the running game changed afterwards. The chunks saved half-made, before the game could change them, match the replay exactly. The
`decorated_region` harness compares views left early with vanilla.

A Nether fortress is saved with a flag for each chest it still has to place. It changes when the chunk of the chest is
decorated, so its value depends on whether the fortress's own chunk was saved before that. With the setting on, more of them can
say "placed"; both values occur with it off too, and the chests are the same.

For throughput, run [`/pregen`](pregeneration.md) and look at two rates. The one it reports counts chunks *made*; the
last ones are still on their way to the disk then, so also count until the last region write. For each run:

1. Start with a new game folder and world (seed `1234`), the shader cache from an earlier run, a 60 FPS cap, offscreen.
2. Run `/pregen start 1600 square 50000 50000` and note the reported rate, and the time of the last region write.
3. Take turns between the builds, five rounds or more, with nothing else running: one other busy core costs about 7%.
4. Look in the log for "on the CPU" or "one terrain tile at a time": the GPU didn't do its share then.

### Each stage by itself

`HORIZON_GPU_STAGES` picks the stages, for measuring: `terrain` and `light`, with a comma between.
2026-12-31, Ryzen 5 5600X, RTX 4060, Linux, `fast` profile. Render distance 32, medians of three.

| | Off | Terrain | Terrain, light |
| --- | ---: | ---: | ---: |
| Teleport to new terrain, two places | 3.81 / 5.37 s | 2.15 / 2.52 s | 1.82 / 2.42 s |
| Flying: average / 1% low FPS | 780 / 257 | 803 / 291 | 788 / 286 |
| At rest: average / 1% low FPS | 1,039 / 562 | 1,039 / 580 | 1,030 / 549 |
| Peak video memory over idle | 529 MB | 788 MB | 826 MB |
| New world, first launch, until the whole view is drawn | 7.13 s | 7.33 s | 7.31 s |
| New world, shaders compiled | 5.12 s | 4.58 s | 4.67 s |

`/pregen` over 40,401 chunks, saved chunks a second, medians of two to six runs: 1,869 off, 3,985 with terrain, 4,450 with terrain and
light.

`VmRSS` counts the driver's host-visible memory twice, as file and as shared pages. Counted once (`RssAnon` + `RssFile`),
terrain takes 216 MB more RAM than the setting off at render distance 32.

### Flying very fast

In spectator mode at hundreds of blocks a second, chunks arrived in time and were drawn too late: at 400 and render
distance 32, 94% of the view was loaded but only 26% of the half ahead of the player was drawn. Meshes were made nearest
first, so half of that work went into terrain behind the player. Since `c7ae2bae033`, from about 64 blocks a second:

- jobs are ranked from a point up to three quarters of the view ahead of the player (`streaming/heading.rs`),
- half as many meshes again may wait at once, because the workers ran out of them before the next frame,
- with the setting on, the steps that make a chunk go before meshes.

At any speed, a worker that ends a decoration goes on with one that waited for it. Through the queue, the longest line of
decorations at 600 blocks a second spent 40% of its time waiting for a worker. None of this changes the order chunks are
decorated in.

2027-01-01, render distance 32, 60 FPS cap, 10 s flights, means of three in turn, Ryzen 5 5600X, RTX 4060. "In view"
counts chunks whose meshes are all made, against the full view at rest:

| Blocks a second, setting | In view ahead: before | after | Whole view: before | after | 1% low FPS: before | after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 400, on | 26% | 63% | 50% | 72% | 42 | 40 |
| 600, on | 9% | 23% | 35% | 34% | 40 | 40 |
| 400, off | 3% | 8% | 26% | 33% | 51 | 48 |

At 200 nothing changes: the view was full already. At 600 the processor is full. `/pregen` keeps its rate (4,849 saved
chunks a second against 4,908, three rounds) and its processor time.
