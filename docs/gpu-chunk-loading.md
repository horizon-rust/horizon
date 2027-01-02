# Chunk loading on the GPU

**GPU Chunk Loading (Experimental)** (Performance, "Chunk loading"; `gpuChunkLoading` in `horizon-graphics.txt`; off by default)
makes new terrain and lights new columns in compute shaders, and compresses the chunks `/pregen` saves there. The results
are the CPU's: every block, biome, heightmap and light level. Chunks compressed on the GPU hold the same data in other
bytes: any zlib reader opens them, and the files are about 2% bigger. It applies from the next world load.

| Step | Where | Falls back to the CPU |
| --- | --- | --- |
| Terrain: density, aquifers, ore veins, carvers, biomes, surface rules, heightmaps | `horizon-gpu-terrain` | mods' dimensions, changed worldgen the shaders don't know, chunks next to ones from before 1.18 |
| Structures and features (ores, trees, ...): decoration | CPU | always there |
| Light of whole new columns | `horizon-client-render/src/streaming/gpu_light.rs` | light changes in loaded chunks, columns of more than 24 sections, blocks with a dampening other than 0, 1 and 15 |
| `/pregen`'s saves: zlib of chunk records, in batches of up to 128 | `horizon-gpu-deflate`, fed by `horizon-client/src/save/batched.rs` | dedicated servers, saves while no `/pregen` runs, other `region-file-compression` values, batches of fewer than 8 chunks, entities and points of interest, while the shaders compile |

The Overworld, the Nether and the End each have their own shaders, opened when the level first loads.

In single player the server's level makes and lights the chunks. The client's level meshes them, on the CPU.

The shaders write and read sections in the layouts the CPU stores them in (palette and packed indices, block biomes),
so a worker only copies words. A light job that finds every batch in use waits for one, rather than go to the CPU.

Terrain is made in tiles, two at a time: a tile's passes wait for each other, so one alone leaves the GPU partly idle.
The second has buffers and a queue of its own (`Kit::twin`). Without memory for it, tiles are made one at a time.

## Saving

While `/pregen` runs with the setting on, an encoder thread in front of the region writer makes the chunks' NBT on the save pool and sends it
to the deflate thread in batches. The shaders find the matches and count the symbols, the CPU makes each stream's Huffman
codes, and the shaders write the bits. The writer still gets every save in the order it was made, and compresses on the CPU
whatever came back without a result. The levels of a world share one deflater. When the task pauses or ends, the thread
finishes what is queued, and later saves go straight to the writer.

Flying and teleporting save chunks too, but far fewer than the CPU can compress. The deflater's bursts then only took GPU
time from the frames: with it, flights had 3% fewer frames a second than with the setting off, and a 17% lower 1% low at rest ([below](#each-stage-by-itself)).

Up to 4,096 chunk writes may be under way (512 without batches) before the server waits for them. A new region file's
name reaches the disk with the world's next flush, unless `sync-chunk-writes` is on; see [Long runs](#long-runs).

## What it needs

`horizon-gpu-compute` opens a Vulkan device of its own, whatever the renderer draws with, and only uses a compute-only
queue, so frames don't wait for it. It takes a discrete GPU with 6 GB or more on Vulkan 1.3 that can do `f32` rounded to
even with signed zeros, infinities and NaN kept, `f64` and 64-bit integers. Anything else keeps
the CPU, and the log says why. macOS always does.

The first world load compiles the shaders in the background, which takes seconds; the CPU makes the chunks until
they are ready. The driver's cache in `.horizon-cache/gpu` makes later loads quick. After 10 seconds without work the
video memory is given back, one buffer every 5 ms: freeing it all at once held up a frame. New work ends that at once.

The deflater takes about 140 MB of video memory and the second terrain tile 140 to 212 MB.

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
- **Every compressed chunk is verified.** Before the writer can replace a saved chunk, the CPU inflates the
  complete GPU stream, checks its checksum and compares every byte with the original NBT. A mismatch sends
  the whole batch to CPU compression and disables the GPU deflater on this device and driver.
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

### Current figures

2026-12-31, `76c3a871aa2` against main `978da9b5399`, Ryzen 5 5600X, RTX 4060, Linux, `fast` profile. Medians, the builds taking
turns; five rounds for `/pregen`, three for the rest.

| | Main | Off | On |
| --- | ---: | ---: | ---: |
| `/pregen`, 40,401 chunks: saved chunks a second | 1,791 | 1,857 | 4,903 |
| Render distance 32: teleport to new terrain, two places | 3.83 / 5.36 s | 3.80 / 5.15 s | 1.81 / 2.30 s |
| Flying: average / 1% low FPS | 805 / 297 | 811 / 283 | 814 / 295 |
| At rest: average / 1% low FPS | 1,069 / 610 | 1,066 / 610 | 1,059 / 601 |
| Peak RAM (`VmHWM`) | 1,164 MB | 1,158 MB | 1,537 MB |
| Peak video memory over idle | 526 MB | 521 MB | 857 MB |
| Render distance 64: teleport to new terrain, two places | not measured | 16.4 / 19.9 s | 6.9 / 7.8 s |
| Peak RAM (`VmHWM`) | not measured | 1,888 MB | 2,427 MB |
| Peak video memory over idle | not measured | 1,082 MB | 1,419 MB |

The five `/pregen` runs with it on: 4,735, 4,792, 4,903, 4,904 and 4,969. Runs during which other programs took over half a core,
or a game was played, were repeated; the seven of those with it on had a median of 4,731 and a lowest of 4,470.

Two small caches, one of written block states and one of the chunk a decoration waits for, were removed after that because
they gained nothing. On 2027-01-01, five rounds in turn with the setting on: 4,788 saved chunks a second with them, 4,842
without, and 66.1 and 66.3 s of processor time.

### Each stage by itself

`HORIZON_GPU_STAGES` picks the stages, for measuring: `terrain`, `light` and `saves`, with commas between.
2026-12-31, Ryzen 5 5600X, RTX 4060, Linux, `fast` profile, before the last fixes to saving. Render distance 32,
medians of three; "saves" here compressed every save on the GPU, not only `/pregen`'s, which is why it no longer does.

| | Off | Terrain | Terrain, light | Terrain, saves |
| --- | ---: | ---: | ---: | ---: |
| Teleport to new terrain, two places | 3.81 / 5.37 s | 2.15 / 2.52 s | 1.82 / 2.42 s | 2.02 / 2.53 s |
| Flying: average / 1% low FPS | 780 / 257 | 803 / 291 | 788 / 286 | 753 / 252 |
| At rest: average / 1% low FPS | 1,039 / 562 | 1,039 / 580 | 1,030 / 549 | 1,017 / 468 |
| Peak video memory over idle | 529 MB | 788 MB | 826 MB | 973 MB |
| New world, first launch, until the whole view is drawn | 7.13 s | 7.33 s | 7.31 s | not measured |
| New world, shaders compiled | 5.12 s | 4.58 s | 4.67 s | not measured |

`/pregen` over 40,401 chunks, saved chunks a second, medians of two to six runs: 1,869 off, 3,985 with terrain, 4,450 with terrain and
light, 4,472 with terrain and saves, 4,843 with all three.

`VmRSS` counts the driver's host-visible memory twice, as file and as shared pages. Counted once (`RssAnon` + `RssFile`),
terrain takes 216 MB more RAM than the setting off at render distance 32, and all three stages 368 MB.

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

### Long runs

Runs of 160,801 chunks used to vary from 3,950 to 5,814 saved chunks a second. The slow ones used no more CPU: the region writer
stood still in the kernel (`jbd2_log_wait_commit`). The first chunk of a new region file synced the region folder, which on
ext4 commits the journal and first writes out everything the system still holds back. In one run that was 4.5 s, 1.8 s of it in
one piece, and the server waits too once 4,096 writes are under way. With the world in RAM the waits were gone. A new file's folder now waits for the world's next
flush, unless `sync-chunk-writes` is on.

Runs in turn with it on, saved chunks a second:

| | Runs, in order | Median |
| --- | --- | ---: |
| Folder synced at once | 5,709 / 4,495 / 4,906 / 5,526 / 4,967 | 4,967 |
| Left to the flush | 5,707 / 5,771 / 5,854 / 5,834 / 5,769 | 5,771 |

### What each change did

| Change | Measured |
| --- | --- |
| Check the GPU's streams on the save pool while the next batch deflates | saved 4,107 → 4,736 chunks/s |
| Count a section's palette slots many at a time | saved 4,969 → 5,027, CPU 67.2 → 64.0 s |
| Keep each block state's encoded palette entry | save pool 10% less CPU in every round; no change in the rate |
| Give an idle program's memory back a buffer at a time | no frame over 20 ms after a flight; before, one of 28–38 ms in each of six games |

## What limits it

The CPU. Of the 63 CPU seconds in a run, the workers take 46, about 70% of that for decoration, spread so thin that no
single function is above 2%. The server thread takes 5.5, the save pool 4.9, the deflate thread 1.4 and the region
writer 1.1. The six cores are full while the GPU is busy about 76% of the time. Compressing a chunk takes 0.08 ms of GPU
time: 0.030 to index, 0.021 to match, 0.018 to parse and 0.009 to write the bits. The other programs don't log GPU times.

Tried in the real game and left out:

- **Decoration on the GPU.** Correct, but many times slower: features depend on the ones before them, so little of it runs
  side by side. Ores alone took 0.37 ms of GPU time a chunk at best.
- **More workers, a wider band, or no core kept for the server.** No gain: the cores are full.
- **Deflate shaders with less work.** 35% shorter by the GPU's clock, yet the game was 4% slower. Judge a shader by the
  game's rate: its clock misleads while programs overlap.
- **Placing ores by layers, or keeping what jigsaw pieces face.** No gain beyond the noise (jigsaw: 5,031 saved against 5,093).
- **A verifier of our own that compares a stream while decoding it.** The full zlib check now runs beside the deflater and
  doesn't hold it up, so a second decoder to trust isn't worth it.
- **Terrain further ahead of a fast player.** It was ready within 4 to 11 ms already.
- **More decorations waiting at once, or fewer.** At 600 blocks a second 704 is about right: with 264 the view was emptier, with
  2,816 no fuller.
- **Twice the meshes for a fast player.** The same view as with half as many again, at a lower 1% low (36 against 42 FPS).
- **Full LTO and a higher inline limit.** Neither improved saved throughput consistently.

## What to measure next

1. **Decoration.** It is most of what is left. No single check or lookup is worth much, so a gain has to come from
   doing less per feature. Keep the order of random draws and writes, including across chunk boundaries.
2. **The end of a run.** About 2,700 chunks are still to be saved when the last one is made, which takes half a second.
   It is a fixed cost, so it matters for a teleport's saves more than for a long pregeneration.
3. **Memory.** Terrain takes 216 of the 368 MB of extra RAM at render distance 32. What else holds it is not split up yet.
4. **Other GPUs.** Everything here is from one RTX 4060 on Linux.
5. **Meshing on the GPU.** It worked and made teleports faster still (1.58 / 1.84 s against 1.92 / 2.25 s), but cost about 200 MB of RAM and
   240 MB of video memory, so it is not part of this.
