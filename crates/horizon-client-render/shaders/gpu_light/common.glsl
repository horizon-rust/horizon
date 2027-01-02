// Block and sky light of whole columns on bit sets: `streaming/gpu_light.rs` runs these.
//
// A section's cells are 128 words: word `y * 8 + z / 2` holds x 0-15 of the even z in its low half and of the odd z
// in its high half, so 32 cells in index order (`y << 8 | z << 4 | x`) are one word.
layout(push_constant) uniform Push {
    uint round_;
    uint max_active;
    uint max_packed;  // words
    uint first;  // the first item of a dispatch that was cut
};
#define H sections_high  // the level's sections a column (`Args`)
const uint W = 128u, NONE = 0xffffffffu;
// `Section.flags`
const uint BITS = 63u, GLOBAL = 64u, PASS = 256u, CLEAR = 512u, EMITS = 1024u, EDGES = 2048u;
struct Section {
    uint flags;  // storage bits, then the constants above
    uint words;  // where its packed words start in `data`
    uint palette;  // where its palette starts, or the one state's light info
    uint slot;
};
layout(std430, binding = 0) readonly buffer Sections { Section sections[]; };
layout(std430, binding = 1) readonly buffer Data { uint data[]; };
layout(std430, binding = 2) readonly buffer Info { uint info[]; };    // a state's emission << 16 | type << 4 | dampening
layout(std430, binding = 3) readonly buffer Masks { uint types; uint masks[]; };  // a byte a pair of types
layout(std430, binding = 4) buffer Bits { uint bits_[]; };    // 9 sets a slot
layout(std430, binding = 5) buffer Source { uint source[]; };  // sky sources, every section
layout(std430, binding = 6) buffer Lit { uint lit[]; };       // 1: holds sky sources, 2: holds other cells
layout(std430, binding = 7) buffer Place { uint place[]; };    // a section's place in `active_`, sky then block
layout(std430, binding = 8) buffer Active { uint active_[]; };   // section | block << 31
layout(std430, binding = 9) buffer Levels { uint levels[]; };   // 15 sets an active entry: light >= 15, 14, ... 1
layout(std430, binding = 10) buffer Mixed { uint mixed[]; };   // as `active_`: what may not be one value
layout(std430, binding = 11) buffer Head { uint head[]; };      // 2 words a section (sky, block): a value, or 1 << 31 | place
layout(std430, binding = 12) buffer Packed { uint packed_[]; };
layout(std430, binding = 13) buffer Args {  // the CPU sets the last three
    uint active_args[3];
    uint mixed_args[3];
    uint packed_words;
    uint overflow;
    uint active_sky;
    uint unpack_args[9];  // three parts of at most 4096
    uint sky_args[3];
    uint sections_args[3];
    uint columns;  // ring included
    uint sections_high;
    uint sky_lit;  // 0 in a level without sky light
};
// Ten words a column: the columns around it by z, then x (its own is the fifth), and whether its light is wanted.
layout(std430, binding = 15) readonly buffer Near { uint near[]; };
// Section `sy` of the column at `dx`, `dz` from that of section `id`, or NONE.
uint around(uint id, int dx, int dz, uint sy) {
    uint column = near[id / H * 10u + uint((dz + 1) * 3 + dx + 1)];
    return column == NONE ? NONE : column * H + sy;
}
// A slot's sets.
const uint OPEN = 0u, SKY = 1u, BLOCK_X = 2u, BLOCK_Y = 3u, BLOCK_Z = 4u, EMIT = 5u, SETS = 9u;

uint bits_at(uint slot, uint set, uint w) { return bits_[(slot * SETS + set) * W + w]; }
