// Horizon's section mesher (src/mesher.rs and mesher/) as compute shaders. Every pass binds the same buffers and push
// constants. The tables come from `mesher/gpu_tables.rs`, whose constants are in `consts.glsl`. A cell is named by its
// block position in the batch's grid of GRID x GRID columns (`ivec3 g`, y from the world's floor), a section by `key` =
// column x | column z << 8 | section << 16. What a section holds is at its slot: the CPU gives every one the jobs read a
// slot, and equal ones the same.
#extension GL_EXT_scalar_block_layout : require
#extension GL_ARB_gpu_shader_int64 : require
#extension GL_EXT_control_flow_attributes : enable
#include "consts.glsl"

#define BUFFER(n, name) layout(scalar, set = 0, binding = n) buffer B##n { uint name[]; }
#define READ(n, name) layout(scalar, set = 0, binding = n) readonly buffer B##n { uint name[]; }
READ(0, blocks);   // u16 states: slot, y z x
READ(1, lights);   // u8: sky << 4 | block, the same order
READ(2, biomes);   // a word a slot: bit 31 | its one biome, or where its u16 a block start
READ(3, hot);      // a word a state
READ(4, cold);     // 20 words a state
READ(5, choices);  // the model lists states draw from
READ(6, models);   // first face, faces, flags
READ(7, faces);    // 32 words a baked face
READ(8, joins);    // bits: own shape * SHAPES + neighbour's
READ(9, colors);   // grass, foliage, dry foliage, water, swamp: per biome
READ(10, math_);   // the swamp noise, atan2's and the sine tables
BUFFER(11, rows);  // two words per row of 16 cells of each slot: solid | not air << 16, full water blocks
BUFFER(12, counts);
BUFFER(13, jobs);  // 64 words a section
BUFFER(14, active_); // a word per row of each job: the cells that may show something | how many come before << 16
BUFFER(15, slices); // job << 6 | which 64 of its active cells
BUFFER(16, sliced); // 32 words per slice
BUFFER(17, cubes);  // items: job << 12 | cell, face | part << 24, rank | slice of the job << 16 | ao << 31
BUFFER(18, others);
BUFFER(19, clears); // the translucent quads; a fluid's "face" is the quad's number in its cell
BUFFER(20, tintwork); // the layers (job << 4 | y) that need blended colours
BUFFER(21, tints);
BUFFER(22, specials); // key, cell | kinds << 12, state
BUFFER(23, centres);
BUFFER(24, arena);  // 6 words a slot
BUFFER(26, layers); // per layer: the kinds of blended colours it needs, the first of them
BUFFER(25, shaded); // 13 words per item of `others`: its record, a box's ends, its layout
READ(27, slots);   // the grid's first chunk in the world (x, z), then each grid section's slot
READ(28, keys);    // the sections to mesh

layout(push_constant, scalar) uniform Push {
    uint cap_jobs, cap_slices, cap_cubes, cap_others, cap_clears, cap_tintwork, cap_tints, cap_specials,
        cap_centres, cap_arena;
    uint phase;
};
#define corner ivec2(int(slots[0]), int(slots[1]))
#define SLOT(at) slots[2u + (at)]
// counts: the CPU sets the first, how many slots there are, and their groups
#define N_JOBS 0
#define N_SPECIALS 1
#define N_SLICES 2
#define N_CUBES 3
#define N_OTHERS 4
#define N_CLEARS 5
#define N_TINTWORK 6
#define N_TINTS 7
#define N_SLOTS 8
#define N_CENTRES 9
#define N_ERRORS 10
#define ERR_FULL 1u     // a buffer was too small
#define ERR_SUBGROUP 2u // a workgroup without full subgroups
#define N_USED 11
#define ARGS 16
// jobs
#define J_KEY 0
#define J_CPU 1        // why the CPU must mesh it
#define J_VISIBILITY 2
#define J_ENDS 4
#define J_SOLID 18
#define J_CLEAR 19
#define J_BASE 20
#define J_CLEAR_AT 21
#define J_FULL 22
#define J_BOX 23
#define J_PLANES 24
#define J_BOUNDS 31
#define J_ANIMATED 37
#define J_SLOTS 41
#define J_CENTRES 42
#define J_BIOME 43     // the one biome its tints read, or NO_BIOME
#define J_FULL_AT 44
#define J_BOX_AT 45
#define J_BOXED 46     // box quads may use their short distance
#define J_SLICES 47    // its first slice
#define J_ACTIVE 48    // its active cells
#define J_WORDS 64
#define NO_BIOME 0xFFFFFFFFu
// sliced: 8 words of 16-bit quad counts by part (14: translucent), then what `layout` folds;
// from S_OFFSETS on it leaves each part's first quad of this slice.
#define S_COUNTS 0
#define S_BOUNDS 8
#define S_PLANES 14
#define S_SEEN 20      // bit b: bucket b has a plane; bit 7: the bounds hold something
#define S_ANIMATED 21
#define S_OFFSETS 8
#define S_WORDS 32
#define CLEAR 14u      // the translucent "part"

#define H_DARK 0x10u
#define H_PERMEABLE 0x20u
#define H_SOLID 0x40u
#define H_EMISSIVE 0x80u
#define H_FULL 0x100u
#define H_MODEL 0x200u
#define H_BLOCK_ENTITY 0x400u
#define H_LEAVES 0x800u
#define H_LEGACY_SOLID 0x1000u
#define H_OVERLAY 0x2000u
#define H_BLOCKS_FLOW 0x4000u
#define H_ICE 0x8000u
#define FAMILY(h) ((h) >> 22 & 3u)
#define FALLING(h) (((h) >> 24 & 1u) != 0u)
#define STURDY(h, d) (((h) >> (16 + (d)) & 1u) != 0u)
#define COLD(s, i) cold[(s) * 20u + (i)]
#define FACE(f, i) faces[(f) * 32u + (i)]
#define JOB(j, i) jobs[(j) * J_WORDS + (i)]
#define SLICE(s, i) sliced[(s) * S_WORDS + (i)]

// Directions in the game's order: down, up, north, south, west, east.
const ivec3 NORMAL[6] = ivec3[](ivec3(0, -1, 0), ivec3(0, 1, 0), ivec3(0, 0, -1), ivec3(0, 0, 1), ivec3(-1, 0, 0),
                                ivec3(1, 0, 0));
#define HEIGHT 384
#define MIN_Y (-64)

ivec3 origin_of(uint key) {
    return ivec3(key & 255u, key >> 16, key >> 8 & 255u) * 16;
}
ivec3 cell_of(uint cell) {
    return ivec3(cell & 15u, cell >> 8, cell >> 4 & 15u);
}
uint slot_at(ivec3 g) {
    return SLOT(uint(((g.z >> 4) * GRID + (g.x >> 4)) * 24 + (g.y >> 4)));
}
uint place(ivec3 g) {
    return slot_at(g) * 4096u
        + uint((g.y & 15) << 8 | (g.z & 15) << 4 | (g.x & 15));
}
uint block(ivec3 g) {
    if (uint(g.y) >= HEIGHT) return 0u;
    uint i = place(g);
    return blocks[i >> 1] >> ((i & 1u) * 16u) & 0xFFFFu;
}
/// Sky << 4 | block, as stored; none below the world, full sky above it.
uint light(ivec3 g) {
    if (uint(g.y) >= HEIGHT) return g.y < 0 ? 0u : 0xF0u;
    uint i = place(g);
    return lights[i >> 2] >> ((i & 3u) * 8u) & 0xFFu;
}
float f(uint bits) {
    return uintBitsToFloat(bits);
}
uint biome(ivec3 g) {
    uint at = biomes[slot_at(g)];
    if ((at & 0x80000000u) != 0u) return at & 0xFFFFu;
    uint i = uint((g.y & 15) << 8 | (g.z & 15) << 4 | (g.x & 15));
    return biomes[at + (i >> 1)] >> ((i & 1u) * 16u) & 0xFFFFu;
}
