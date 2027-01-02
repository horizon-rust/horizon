// Zlib streams on the GPU: `src/lib.rs` runs these. A stream is cut into pieces of 8 KiB with a lane each, which may
// also match into the three pieces before (deflate reaches 32 KiB back).
#extension GL_EXT_shader_16bit_storage : require
layout(push_constant) uniform Push {
    uint count;  // pieces
};
const uint PIECE = 8192u, NONE = 0xFFFFu, HEADS = 4096u;
// A piece's row of `hist`: 286 literals and lengths, 30 distances, then these two.
const uint SYMBOLS = 320u, DISTS = 286u, EXTRA = 316u, TOKENS = 317u;
const uint MATCH = 0x80000000u;  // a token: a literal, or this | (length - 3) << 16 | (distance - 1)
struct Piece {
    uint start;  // byte in `data`, as are the places in `prev_` and `best`
    uint len;
    uint end;  // the stream's end
    uint k;  // which of its stream's pieces
};
layout(std430, binding = 0) readonly buffer Data { uint data[]; };
layout(std430, binding = 1) readonly buffer Pieces { Piece pieces[]; };
layout(std430, binding = 2) buffer Heads { uint16_t heads[]; };  // the newest place in its piece of each hash
layout(std430, binding = 3) buffer Prev { uint16_t prev_[]; };   // the place before with the same hash, in the piece
layout(std430, binding = 4) buffer Best { uint best[]; };        // a place's match, len << 16 | distance; then the tokens
layout(std430, binding = 5) buffer Hist { uint hist[]; };
uint byte_at(uint p) { return data[p >> 2] >> ((p & 3u) * 8u) & 255u; }
uint load4(uint p) {
    uint w = p >> 2, s = (p & 3u) * 8u;
    return s == 0u ? data[w] : data[w] >> s | data[w + 1u] << (32u - s);
}
uint hash4(uint v) { return v * 2654435761u >> 20; }
// Deflate's codes for a length - 3 and a distance - 1, and how many bits follow them.
uint length_bits(uint v) { return v < 8u || v == 255u ? 0u : uint(findMSB(v)) - 2u; }
uint length_code(uint v) {
    uint e = length_bits(v);
    return v == 255u ? 285u : v < 8u ? 257u + v : 261u + 4u * e + (v >> e & 3u);
}
uint distance_bits(uint d) { return d < 4u ? 0u : uint(findMSB(d)) - 1u; }
uint distance_code(uint d) {
    uint e = distance_bits(d);
    return d < 4u ? d : 2u * e + 2u + (d >> e & 1u);
}
