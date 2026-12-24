// What several passes compute alike: which faces show, a cell's models, fluids, light and quads.

// --- faces (`mesh_reusing`, `FaceVisibility::should_render_face`) ---
uint face_shape(uint state, uint d) {
    return COLD(state, 6u + d / 3u) >> (10u * (d % 3u)) & 1023u;
}
/// `Info::face`: 0 no occlusion shape, 1 the full block, 2 part of it.
uint face_class(uint state, uint d) {
    return COLD(state, 8u) >> (2u * d) & 3u;
}
bool skips(uint a, uint b, uint d) {
    uint rule = COLD(a, 0u);
    bool vertical = d < 2u, same = COLD(a, 4u) == COLD(b, 4u);
    switch (rule >> 16 & 7u) {
        case 1u: return same;
        case 2u: return (COLD(b, 0u) >> 20 & 1u) != 0u || same;
        case 3u: {
            uint mine = COLD(a, 5u), theirs = COLD(b, 5u), opposite = d ^ 1u;
            bool bars = ((rule & COLD(b, 0u)) >> 19 & 1u) != 0u && (theirs >> (8u + opposite) & 1u) != 0u;
            return (same || bars) && (vertical || ((mine >> d) & (theirs >> opposite) & 1u) != 0u);
        }
        case 5u: return FAMILY(hot[a]) == FAMILY(hot[b]);
        case 6u: return same && vertical;
        default: return false; // 0 never; 4 leaves: only opaque ones
    }
}
bool shows(uint state, uint neighbour, uint d) {
    if (neighbour == 0u) return true;
    uint theirs = face_shape(neighbour, d ^ 1u);
    if (theirs == 1u) return false;
    uint own = face_shape(state, d);
    if ((hot[state] & H_LEAVES) != 0u && own == 0u) return true;
    if (skips(state, neighbour, d)) return false;
    if (theirs == 0u || own == 0u) return true;
    uint i = own * SHAPES + theirs;
    return (joins[i >> 5] >> (i & 31u) & 1u) != 0u;
}

// --- models (`StateModels::each_slot_at`) ---
const uint64_t MULTIPLIER = 0x5DEECE66DUL, MASK = 0xFFFFFFFFFFFFUL;
uint64_t rng;
void seed(int64_t s) {
    rng = (uint64_t(s) ^ MULTIPLIER) & MASK;
}
int next_bits(int n) {
    rng = (rng * MULTIPLIER + 0xBUL) & MASK;
    return int(uint(rng >> (48 - n)));
}
int next_bound(int bound) {
    if ((bound & (bound - 1)) == 0) return int((int64_t(bound) * int64_t(next_bits(31))) >> 31);
    for (;;) {
        int bits = next_bits(31), value = bits % bound;
        // Java's `bits - value + (bound - 1) < 0` in 32 bits.
        if (bits - value <= 0x7FFFFFFF - (bound - 1)) return value;
    }
}
int64_t position_seed(ivec3 p) {
    int64_t mixed = int64_t(p.x * 3129871) ^ int64_t(p.z) * 116129781L ^ int64_t(p.y);
    return (mixed * mixed * 42317861L + mixed * 11L) >> 16;
}
/// The models of `state` at world position `p`; how many.
uint pick_models(uint state, ivec3 p, out uint picked[MAX_PARTS]) {
    uint at = COLD(state, 3u);
    if (at == 0u) return 0u;
    uint head = choices[at], n = head >> 8;
    at++;
    if ((head & 255u) == 0u) {
        picked[0] = choices[at + 3u];
        return 1u;
    }
    seed(position_seed(p));
    bool multipart = (head & 255u) == 2u;
    int64_t again = 0L;
    if (multipart) {
        int64_t high = int64_t(next_bits(32)) << 32;
        again = high + int64_t(next_bits(32));
    }
    for (uint i = 0u; i < n; i++) {
        int total = int(choices[at]);
        uint entries = choices[at + 1u], e = 0u;
        if (multipart) seed(again);
        if (total != 0) {
            int drawn = next_bound(total);
            while (int(choices[at + 2u + 2u * e]) <= drawn) e++;
        }
        picked[i] = choices[at + 3u + 2u * e];
        at += 2u + 2u * entries;
    }
    return n;
}
/// `column_offset` as the mesher adds it: each part rounded to `float` first.
vec3 model_origin(uint state, ivec3 g) {
    vec3 at = vec3(g & 15);
    if ((COLD(state, 0u) >> 14 & 1u) == 0u) return at;
    int64_t s = position_seed(ivec3(corner.x * 16 + g.x, 0, corner.y * 16 + g.z));
    double h = double(f(COLD(state, 16u))), v = double(f(COLD(state, 17u)));
    float a = float(uint(s) & 15u) / 15.0;
    float b = float(uint(s >> 4) & 15u) / 15.0;
    float c = float(uint(s >> 8) & 15u) / 15.0;
    double x = clamp((double(a) - 0.5LF) * 0.5LF, -h, h);
    double y = (double(b) - 1.0LF) * v;
    double z = clamp((double(c) - 0.5LF) * 0.5LF, -h, h);
    return vec3(at.x + float(x), at.y + float(y), at.z + float(z));
}

// --- a quad's place ---
struct Quad {
    vec3 pos[4];
    uint uv[4];    // u | v << 16
    uint light[4]; // sky | block << 8, 16x
    uint gray[4];
    uint tint;     // 0xRRGGBB
    uint alpha;
    uint layer;
};
/// The side `sides::bucket` puts a quad on.
uint bucket(vec3 p[4]) {
    const uint SIDE[6] = uint[](5u, 0u, 6u, 3u, 4u, 1u);
    for (uint axis = 0u; axis < 3u; axis++) {
        float c = p[0][axis];
        if (p[1][axis] != c || p[2][axis] != c || p[3][axis] != c) continue;
        uint u = (axis + 1u) % 3u, w = (axis + 2u) % 3u;
        float du1 = p[1][u] - p[0][u], dw1 = p[1][w] - p[0][w];
        float du2 = p[2][u] - p[0][u], dw2 = p[2][w] - p[0][w];
        float du3 = p[3][u] - p[0][u], dw3 = p[3][w] - p[0][w];
        float one = du1 * dw2 - dw1 * du2;
        float two = du2 * dw3 - dw2 * du3;
        bool positive = one >= 0.0 && two >= 0.0, negative = one <= 0.0 && two <= 0.0;
        if (positive == negative) return 2u;
        return SIDE[axis * 2u + uint(positive)];
    }
    return 2u;
}
const uint BUCKET_AXIS[7] = uint[](0u, 2u, 3u, 1u, 2u, 0u, 1u);

// --- light (`mesher::lighting`) ---
uint coords_of(uint h, uint packed_) {
    if ((h & H_EMISSIVE) != 0u) return 0x00F000F0u;
    return max(packed_ & 15u, h & 15u) << 4 | (packed_ >> 4) << 20;
}
uint coords_at(ivec3 g) {
    return coords_of(hot[block(g)], light(g));
}
uint with_min(uint c, uint block_, uint sky) {
    if (block_ == 0u && sky == 0u) return c;
    return max(c >> 4 & 15u, block_) << 4 | max(c >> 20 & 15u, sky) << 20;
}
uint pack_coords(uint c) {
    return (c >> 16 & 0xFFu) | (c & 0xFFu) << 8;
}
uint smooth_blend(uint a, uint b, uint c, uint center) {
    if ((center >> 20 & 15u) > 2u || (center >> 4 & 15u) > 2u) {
        uint sky = center & 0x00FF0000u;
        if (a == 0u) a = center;
        else if ((a >> 20 & 15u) == 0u) a |= sky;
        if (b == 0u) b = center;
        else if ((b >> 20 & 15u) == 0u) b |= sky;
        if (c == 0u) c = center;
        else if ((c >> 20 & 15u) == 0u) c |= sky;
    }
    return (a + b + c + center) >> 2 & 0x00FF00FFu;
}
uint weighted_blend(uint c[4], vec4 w) {
    vec4 low = vec4(c[0] & 255u, c[1] & 255u, c[2] & 255u, c[3] & 255u);
    vec4 high = vec4(c[0] >> 16 & 255u, c[1] >> 16 & 255u, c[2] >> 16 & 255u, c[3] >> 16 & 255u);
    float a = low.x * w.x + low.y * w.y + low.z * w.z + low.w * w.w;
    float b = high.x * w.x + high.y * w.y + high.z * w.z + high.w * w.w;
    return (uint(int(a)) & 0xFFu) | (uint(int(b)) & 0xFFu) << 16;
}
int gray_of(float brightness) {
    float v = brightness * 255.0;
    int whole = int(v);
    return float(whole) > v ? whole - 1 : whole;
}
uint scale(int channel, float by) {
    return uint(clamp(int(float(channel) * by), 0, 255));
}
const float DARK = 0.2;
/// `compute_ao`: each vertex's brightness and light. `f_` is the face.
void ambient_occlusion(ivec3 g, uint own, uint f_, out float brightness[4], out uint lit[4]) {
    uint meta = FACE(f_, 16u), d = meta >> 3 & 7u;
    bool cubic = (meta >> ((hot[own] & H_FULL) != 0u ? 16u : 15u) & 1u) != 0u;
    ivec3 normal = NORMAL[d], base = cubic ? g + normal : g;
    uint shape = corners(d);
    ivec3 to[4];
    uint c[4];
    float s[4];
    bool open[4];
    [[unroll]] for (uint i = 0u; i < 4u; i++) {
        to[i] = NORMAL[shape >> (3u * i) & 7u];
        uint h = hot[block(base + to[i])];
        c[i] = coords_of(h, light(base + to[i]));
        s[i] = (h & H_DARK) != 0u ? DARK : 1.0;
        open[i] = (hot[block(base + to[i] + normal)] & H_PERMEABLE) != 0u;
    }
    // The diagonals between corners 0 and 1 and corners 2 and 3.
    uint dc[4];
    float ds[4];
    [[unroll]] for (uint i = 0u; i < 4u; i++) {
        uint a = i >> 1, b = 2u + (i & 1u);
        if (open[a] || open[b]) {
            ivec3 p = base + to[a] + to[b];
            uint h = hot[block(p)];
            dc[i] = coords_of(h, light(p));
            ds[i] = (h & H_DARK) != 0u ? DARK : 1.0;
        } else {
            dc[i] = c[0];
            ds[i] = s[0];
        }
    }
    uint next = hot[block(g + normal)];
    uint center = cubic || (next & H_SOLID) == 0u ? coords_of(next, light(g + normal)) : coords_of(hot[own], light(g));
    float shade = ((cubic ? next : hot[own]) & H_DARK) != 0u ? DARK : 1.0;
    float ao[4] = float[](
        (s[3] + s[0] + ds[1] + shade) * 0.25, (s[2] + s[0] + ds[0] + shade) * 0.25,
        (s[2] + s[1] + ds[2] + shade) * 0.25, (s[3] + s[1] + ds[3] + shade) * 0.25);
    uint blended[4] = uint[](
        smooth_blend(c[3], c[0], dc[1], center), smooth_blend(c[2], c[0], dc[0], center),
        smooth_blend(c[2], c[1], dc[2], center), smooth_blend(c[3], c[1], dc[3], center));
    bool partial = (meta >> 14 & 1u) != 0u;
    [[unroll]] for (uint k = 0u; k < 4u; k++) {
        uint vertex = shape >> (12u + 2u * k) & 3u;
        if (partial) {
            uint at = weights(d * 4u + k);
            float b[8];
            for (uint i = 0u; i < 8u; i++) b[i] = f(FACE(f_, 20u + (at >> (4u * i) & 15u)));
            vec4 w = vec4(b[0] * b[1], b[2] * b[3], b[4] * b[5], b[6] * b[7]);
            brightness[vertex] = clamp(ao[0] * w.x + ao[1] * w.y + ao[2] * w.z + ao[3] * w.w, 0.0, 1.0);
            lit[vertex] = weighted_blend(blended, w);
        } else {
            brightness[vertex] = ao[k];
            lit[vertex] = blended[k];
        }
    }
}

// --- tints (`Tints`) ---
/// The biome colour kind (1..4, `gpu_tables::tint`) of a job's cell.
bool uniform_tint(uint biome, uint kind) {
    return biome != NO_BIOME && !(kind == 1u && colors[biome * 5u + 4u] != 0u);
}
uint biome_tint(uint job, uint cell, uint kind) {
    uint biome = JOB(job, J_BIOME);
    if (uniform_tint(biome, kind)) return colors[biome * 5u + kind - 1u];
    uint layer = (job * 16u + (cell >> 8)) * 2u;
    uint plane = bitCount(layers[layer] & ((1u << kind) - 1u));
    return tints[layers[layer + 1u] + plane * 256u + (cell & 255u)];
}
/// The kind of face `f_`'s tint on `state`, 0 for none.
uint tint_kind(uint state, uint meta) {
    uint index = meta >> 10 & 15u;
    uint head = COLD(state, 0u);
    if (index == 0u || index > (head >> 12 & 3u)) return 0u;
    return head >> (index == 1u ? 4u : 8u) & 15u;
}

// --- colours (`emitting`, `giving_off`) ---
uint alpha_of(uint tier, uint level) {
    uint base = min(tier & 7u, 4u);
    uint code = base > 0u && (tier & 8u) != 0u ? base + 4u : base;
    return (15u - code) | (15u - level) << 4;
}
/// Vertex `i`'s colour: red in the low byte.
uint color_of(uint gray, uint tint, uint alpha) {
    uvec3 rgb = gray * uvec3(tint >> 16 & 255u, tint >> 8 & 255u, tint & 255u) / 255u;
    return rgb.r | rgb.g << 8 | rgb.b << 16 | alpha << 24;
}

/// `face_with_tint` but for the positions and UVs: face `f_` of the block at `g`.
void shade_face(uint job, uint cell, ivec3 g, uint state, uint f_, bool ao, inout Quad q) {
    uint meta = FACE(f_, 16u), look = FACE(f_, 17u), h = hot[state];
    float directional = (meta >> 9 & 1u) != 0u ? 1.0 : f(shades(meta >> 6 & 7u));
    uint lit[4];
    if (ao) {
        float brightness[4];
        ambient_occlusion(g, state, f_, brightness, lit);
        [[unroll]] for (uint i = 0u; i < 4u; i++) q.gray[i] = scale(gray_of(brightness[i]), directional);
    } else {
        uint cull = meta & 7u;
        bool cubic = (meta >> ((h & H_FULL) != 0u ? 16u : 15u) & 1u) != 0u;
        ivec3 from = cull != 7u ? g + NORMAL[cull] : cubic ? g + NORMAL[meta >> 3 & 7u] : g;
        uint c = coords_of(h, light(from)), gray = uint(gray_of(directional));
        [[unroll]] for (uint i = 0u; i < 4u; i++) {
            lit[i] = c;
            q.gray[i] = gray;
        }
    }
    [[unroll]] for (uint i = 0u; i < 4u; i++)
        q.light[i] = pack_coords(with_min(lit[i], meta >> 17 & 15u, meta >> 21 & 15u));
    uint kind = tint_kind(state, meta);
    q.tint = kind == 0u ? 0xFFFFFFu
        : kind == 5u ? COLD(state, (meta >> 10 & 15u) == 1u ? 1u : 2u)
                     : biome_tint(job, cell, kind);
    uint tier = COLD(state, 0u) & 15u;
    q.alpha = alpha_of(max(tier & 7u, look >> 16 & 15u) | (tier & 8u), h & 15u);
    q.layer = look & 0xFFFFu;
}
Quad model_quad(uint job, uint cell, ivec3 g, uint state, uint f_, bool ao) {
    Quad q;
    vec3 origin = model_origin(state, g);
    [[unroll]] for (uint i = 0u; i < 4u; i++) {
        q.pos[i] = vec3(f(FACE(f_, 3u * i)), f(FACE(f_, 3u * i + 1u)), f(FACE(f_, 3u * i + 2u))) + origin;
        q.uv[i] = FACE(f_, 12u + i);
    }
    shade_face(job, cell, g, state, f_, ao, q);
    return q;
}

// --- fluids (`mesher::fluid`, `fluid_flow::flow_at`) ---
const float EPSILON = 0.001;
float own_height(uint state) {
    return f(COLD(state, 9u));
}
float cover(uint state, uint d) {
    return f(COLD(state, 10u + d));
}
bool occluded_by(uint d, float height, uint state) {
    uint o = d ^ 1u, c = face_class(state, o);
    if (c == 0u) return false;
    if (c == 1u) return d != 1u || height == 1.0;
    if (d == 1u) return double(height) >= 1.0LF - 1e-7LF && cover(state, 0u) >= 1.0;
    if (d == 0u) return cover(state, 1u) >= 1.0;
    return double(height) <= double(cover(state, o)) + 1e-7LF;
}
bool occluded_by_self(uint state, uint d) {
    uint c = face_class(state, d);
    return c == 1u || c == 2u && cover(state, d) >= 1.0;
}
/// The fluid of a cell: `drawn` has a bit per quad, in the order they come: the top, its back, the
/// bottom, then north, south, west and east, each with its back.
struct Fluid {
    uint family;
    uint drawn;
    uint overlay; // bit d: side d shows the overlay sprite
    float nw, ne, sw, se;
};
uint fluid_family;
float fluid_height(ivec3 g) {
    uint s = block(g), h = hot[s];
    if (FAMILY(h) == fluid_family)
        return FAMILY(hot[block(g + ivec3(0, 1, 0))]) == fluid_family ? 1.0 : own_height(s);
    return (h & H_LEGACY_SOLID) == 0u ? 0.0 : -1.0;
}
void add_height(float h, inout float sum, inout float n) {
    if (h >= 0.8) {
        sum += h * 10.0;
        n += 10.0;
    } else if (h >= 0.0) {
        sum += h;
        n += 1.0;
    }
}
float average(float own, float h2, float h1, ivec3 corner_) {
    if (h1 >= 1.0 || h2 >= 1.0) return 1.0;
    float sum = 0.0, n = 0.0;
    if (h1 > 0.0 || h2 > 0.0) {
        float hc = fluid_height(corner_);
        if (hc >= 1.0) return 1.0;
        add_height(hc, sum, n);
    }
    add_height(own, sum, n);
    add_height(h1, sum, n);
    add_height(h2, sum, n);
    return sum / n;
}
bool side_shows(uint me, uint n, uint d) {
    return FAMILY(hot[n]) != fluid_family && face_class(n, d ^ 1u) != 1u && !occluded_by_self(me, d);
}
Fluid fluid_of(ivec3 g, uint me) {
    Fluid o;
    o.family = FAMILY(hot[me]);
    o.drawn = 0u;
    o.overlay = 0u;
    o.nw = o.ne = o.sw = o.se = 1.0;
    fluid_family = o.family;
    uint near[6];
    bool same = true;
    [[unroll]] for (uint d = 0u; d < 6u; d++) {
        near[d] = block(g + NORMAL[d]);
        same = same && near[d] == me;
    }
    if (same) return o;
    bool up = FAMILY(hot[near[1]]) != fluid_family;
    bool down = FAMILY(hot[near[0]]) != fluid_family && !occluded_by_self(me, 0u) && !occluded_by(0u, 0.8888889, near[0]);
    bool side[4], any_side = false;
    [[unroll]] for (uint i = 0u; i < 4u; i++) {
        side[i] = side_shows(me, near[2u + i], 2u + i);
        any_side = any_side || side[i];
    }
    if (up || any_side) {
        float own = fluid_height(g);
        if (own < 1.0) {
            float n = fluid_height(g + NORMAL[2]), s = fluid_height(g + NORMAL[3]);
            float w = fluid_height(g + NORMAL[4]), e = fluid_height(g + NORMAL[5]);
            o.ne = average(own, n, e, g + ivec3(1, 0, -1));
            o.nw = average(own, n, w, g + ivec3(-1, 0, -1));
            o.se = average(own, s, e, g + ivec3(1, 0, 1));
            o.sw = average(own, s, w, g + ivec3(-1, 0, 1));
        }
    }
    if (up && !occluded_by(1u, min(min(o.nw, o.sw), min(o.se, o.ne)), near[1])) {
        o.nw -= EPSILON;
        o.sw -= EPSILON;
        o.se -= EPSILON;
        o.ne -= EPSILON;
        bool back = (hot[near[1]] & H_SOLID) == 0u;
        for (int i = 0; i < 9 && !back; i++) {
            uint h = hot[block(g + ivec3(i % 3 - 1, 1, i / 3 - 1))];
            back = i != 4 && FAMILY(h) != fluid_family && (h & H_SOLID) == 0u;
        }
        o.drawn |= back ? 3u : 1u;
    }
    if (down) o.drawn |= 4u | 0x800u;
    [[unroll]] for (uint i = 0u; i < 4u; i++) {
        if (!side[i]) continue;
        float h0 = i == 0u ? o.nw : i == 1u ? o.se : i == 2u ? o.sw : o.ne;
        float h1 = i == 0u ? o.ne : i == 1u ? o.sw : i == 2u ? o.nw : o.se;
        uint d = 2u + i, n = near[d];
        if (occluded_by(d, max(h0, h1), n)) continue;
        bool overlay = o.family == 1u && (hot[n] & H_OVERLAY) != 0u;
        o.overlay |= uint(overlay) << d;
        o.drawn |= (overlay ? 1u : 3u) << (3u + 2u * i);
    }
    return o;
}
/// Bit 11 of `drawn` says the bottom is drawn (the sides then end above it); the rest are quads.
#define FLUID_QUADS 0x7FFu

double math_f64(uint i) {
    return packDouble2x32(uvec2(math_[i], math_[i + 1u]));
}
double atan2_(double y, double x) {
    double bias = int64BitsToDouble(4805340802404319232L);
    double d2 = x * x + y * y;
    bool negative_y = y < 0.0LF, negative_x = x < 0.0LF;
    if (negative_y) y = -y;
    if (negative_x) x = -x;
    bool steep = y > x;
    if (steep) {
        double t = x;
        x = y;
        y = t;
    }
    double half_ = 0.5LF * d2;
    double r = int64BitsToDouble(6910469410427058090L - (doubleBitsToInt64(d2) >> 1));
    r = r * (1.5LF - half_ * r * r);
    x = x * r;
    y = y * r;
    double yp = bias + y;
    uint index = unpackDouble2x32(yp).x;
    double s_phi = yp - bias;
    double sd = y * math_f64(264u + 514u + 2u * index) - x * s_phi;
    double theta = math_f64(264u + 2u * index) + (6.0LF + sd * sd) * sd * 0.16666666666666666LF;
    if (steep) theta = 1.57079632679489661923LF - theta;
    if (negative_x) theta = 3.14159265358979323846LF - theta;
    if (negative_y) theta = -theta;
    return theta;
}
float sine(double scaled) {
    return f(math_[1292u + uint(int64_t(scaled) & 65535L)]);
}
const double SCALE = 10430.378350470453LF;
float sin_(double a) {
    return a >= 0.0LF ? sine(a * SCALE + 0.5LF) : -sine((-a) * SCALE + 0.5LF);
}
float cos_(double a) {
    return sine((a >= 0.0LF ? a : -a) * SCALE + 16384.0LF + 0.5LF);
}
dvec3 normal_of(dvec3 v) {
    double length_ = sqrt(v.x * v.x + v.y * v.y + v.z * v.z);
    return length_ < 9.999999747378752e-6LF ? dvec3(0.0LF) : dvec3(v.x / length_, v.y / length_, v.z / length_);
}
bool affects(uint state) {
    uint family = FAMILY(hot[state]);
    return family == 0u || family == fluid_family;
}
bool solid_face(ivec3 g, uint d) {
    uint h = hot[block(g)];
    return FAMILY(h) != fluid_family && (h & H_ICE) == 0u && STURDY(h, d);
}
dvec2 flow_at(ivec3 g, uint me) {
    const uint ROUND[4] = uint[](2u, 5u, 3u, 4u);
    float own = own_height(me);
    double x = 0.0LF, z = 0.0LF;
    for (uint i = 0u; i < 4u; i++) {
        ivec3 n = NORMAL[ROUND[i]];
        uint s = block(g + n);
        if (!affects(s)) continue;
        float height = own_height(s), difference = 0.0;
        if (height == 0.0) {
            if ((hot[s] & H_BLOCKS_FLOW) == 0u) {
                uint below = block(g + n - ivec3(0, 1, 0));
                if (affects(below)) {
                    height = own_height(below);
                    if (height > 0.0) difference = own - (height - 0.8888889);
                }
            }
        } else if (height > 0.0) {
            difference = own - height;
        }
        if (difference != 0.0) {
            x += double(float(n.x) * difference);
            z += double(float(n.z) * difference);
        }
    }
    dvec3 result = dvec3(x, 0.0LF, z);
    if (FALLING(hot[me])) {
        for (uint i = 0u; i < 4u; i++) {
            uint d = ROUND[i];
            if (solid_face(g + NORMAL[d], d) || solid_face(g + NORMAL[d] + ivec3(0, 1, 0), d)) {
                result = normal_of(result) + dvec3(0.0LF, -6.0LF, 0.0LF);
                break;
            }
        }
    }
    return normal_of(result).xz;
}
uint uv_steps(vec2 uv) {
    vec2 v = clamp(uv * 32768.0, 0.0, 65535.0);
    uvec2 whole = uvec2(v);
    whole.x += uint(v.x - float(whole.x) >= 0.5);
    whole.y += uint(v.y - float(whole.y) >= 0.5);
    return whole.x | whole.y << 16;
}
uint fluid_light(ivec3 g) {
    uint a = coords_at(g), b = coords_at(g + ivec3(0, 1, 0));
    return pack_coords(max(a >> 4 & 15u, b >> 4 & 15u) << 4 | max(a >> 20 & 15u, b >> 20 & 15u) << 20);
}
void turn(inout Quad q) {
    vec3 p = q.pos[1];
    uint uv = q.uv[1];
    q.pos[1] = q.pos[3];
    q.uv[1] = q.uv[3];
    q.pos[3] = p;
    q.uv[3] = uv;
}
/// The corners of quad `n` of a fluid cell.
void fluid_corners(ivec3 g, Fluid o, uint n, out vec3 pos[4]) {
    vec3 at = vec3(g & 15);
    float bottom = at.y + ((o.drawn & 0x800u) != 0u ? EPSILON : 0.0);
    if (n < 2u) {
        pos[0] = vec3(at.x, at.y + o.nw, at.z);
        pos[1] = vec3(at.x, at.y + o.sw, at.z + 1.0);
        pos[2] = vec3(at.x + 1.0, at.y + o.se, at.z + 1.0);
        pos[3] = vec3(at.x + 1.0, at.y + o.ne, at.z);
    } else if (n == 2u) {
        pos[0] = vec3(at.x, bottom, at.z);
        pos[1] = vec3(at.x + 1.0, bottom, at.z);
        pos[2] = vec3(at.x + 1.0, bottom, at.z + 1.0);
        pos[3] = vec3(at.x, bottom, at.z + 1.0);
    } else {
        uint i = (n - 3u) / 2u;
        float h0 = i == 0u ? o.nw : i == 1u ? o.se : i == 2u ? o.sw : o.ne;
        float h1 = i == 0u ? o.ne : i == 1u ? o.sw : i == 2u ? o.nw : o.se;
        vec2 a, b;
        if (i == 0u) {
            a = vec2(at.x, at.z + EPSILON);
            b = vec2(at.x + 1.0, at.z + EPSILON);
        } else if (i == 1u) {
            a = vec2(at.x + 1.0, at.z + 1.0 - EPSILON);
            b = vec2(at.x, at.z + 1.0 - EPSILON);
        } else if (i == 2u) {
            a = vec2(at.x + EPSILON, at.z + 1.0);
            b = vec2(at.x + EPSILON, at.z);
        } else {
            a = vec2(at.x + 1.0 - EPSILON, at.z);
            b = vec2(at.x + 1.0 - EPSILON, at.z + 1.0);
        }
        pos[0] = vec3(a.x, at.y + h0, a.y);
        pos[1] = vec3(b.x, at.y + h1, b.y);
        pos[2] = vec3(b.x, bottom, b.y);
        pos[3] = vec3(a.x, bottom, a.y);
    }
    if (n == 1u || n > 2u && (n & 1u) == 0u) {
        vec3 p = pos[1];
        pos[1] = pos[3];
        pos[3] = p;
    }
}
/// The sprite of quad `n`: its layer, and its animation's number from bit 16.
bool still_top(ivec3 g, uint me, out dvec2 flow) {
    flow = dvec2(0.0LF);
    bool flat_ = !FALLING(hot[me]) && own_height(me) > 0.0;
    for (uint d = 2u; d < 6u && flat_; d++) flat_ = block(g + NORMAL[d]) == me;
    if (flat_) return true;
    flow = flow_at(g, me);
    return flow.x == 0.0LF && flow.y == 0.0LF;
}
uint fluid_sprite(Fluid o, uint n, bool still) {
    bool water = o.family == 1u;
    if (n > 2u) {
        if ((o.overlay >> (2u + (n - 3u) / 2u) & 1u) != 0u) return WATER_OVERLAY;
        still = false;
    }
    if (n == 2u) still = true;
    return still ? (water ? WATER_STILL : LAVA_STILL) : (water ? WATER_FLOW : LAVA_FLOW);
}
Quad fluid_quad(uint job, uint cell, ivec3 g, uint me, uint n) {
    Fluid o = fluid_of(g, me);
    Quad q;
    fluid_corners(g, o, n, q.pos);
    bool still = true, back = n == 1u || n > 2u && (n & 1u) == 0u;
    vec2 uv[4] = vec2[](vec2(0.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0), vec2(1.0, 0.0));
    uint d = n < 2u ? 1u : n == 2u ? 0u : 2u + (n - 3u) / 2u;
    if (n < 2u) {
        dvec2 flow;
        still = still_top(g, me, flow);
        if (!still) {
            float angle = float(atan2_(flow.y, flow.x)) - f(0x3FC90FDBu);
            float s = sin_(double(angle)) * 0.25, c = cos_(double(angle)) * 0.25;
            uv[0] = vec2(0.5 + (-c - s), 0.5 + (-c + s));
            uv[1] = vec2(0.5 + (-c + s), 0.5 + (c + s));
            uv[2] = vec2(0.5 + (c + s), 0.5 + (c - s));
            uv[3] = vec2(0.5 + (c - s), 0.5 + (-c - s));
        }
    } else if (n == 2u) {
        uv[1] = vec2(1.0, 0.0);
        uv[3] = vec2(0.0, 1.0);
    } else {
        uint i = d - 2u;
        float h0 = i == 0u ? o.nw : i == 1u ? o.se : i == 2u ? o.sw : o.ne;
        float h1 = i == 0u ? o.ne : i == 1u ? o.sw : i == 2u ? o.nw : o.se;
        uv[0] = vec2(0.0, (1.0 - h0) * 0.5);
        uv[1] = vec2(0.5, (1.0 - h1) * 0.5);
        uv[2] = vec2(0.5, 0.5);
        uv[3] = vec2(0.0, 0.5);
    }
    if (back) {
        vec2 t = uv[1];
        uv[1] = uv[3];
        uv[3] = t;
    }
    uint lit = fluid_light(n == 2u ? g - ivec3(0, 1, 0) : g);
    bool water = o.family == 1u;
    uint tint = water ? biome_tint(job, cell, 4u) : 0xFFFFFFu;
    float by = f(fluid_shades(d));
    // The channels are scaled apart: kept as the "tint", at full grey.
    q.tint = scale(int(tint >> 16 & 255u), by) << 16 | scale(int(tint >> 8 & 255u), by) << 8 | scale(int(tint & 255u), by);
    [[unroll]] for (uint i = 0u; i < 4u; i++) {
        q.uv[i] = uv_steps(uv[i]);
        q.light[i] = lit;
        q.gray[i] = 255u;
    }
    q.alpha = alpha_of(water ? 0u : LAVA_TIER, water ? 0u : 15u) & ~8u; // `as_fluid`
    uint sprite = fluid_sprite(o, n, still), animation = sprite >> 16;
    // `cells` leaves the top's to this: only its flow tells which it is.
    if (n == 0u && animation != 0u) atomicOr(JOB(job, J_ANIMATED + (animation >> 5)), 1u << (animation & 31u));
    q.layer = sprite & 0xFFFFu;
    return q;
}

// --- records (`mesher::packed`) ---
#define RECORD 0u
#define BOXED 1u
#define WHOLE 2u
bool uv_word(uint uv[4], out uint word) {
    uvec2 c[4], lo = uvec2(~0u), hi = uvec2(0u);
    bool ok = true;
    for (uint i = 0u; i < 4u; i++) {
        uvec2 raw = uvec2(uv[i] & 0xFFFFu, uv[i] >> 16);
        ok = ok && ((raw.x | raw.y) & 1023u) == 0u;
        c[i] = raw >> 10;
        lo = min(lo, c[i]);
        hi = max(hi, c[i]);
    }
    word = lo.x | hi.x << 6 | lo.y << 12 | hi.y << 18;
    for (uint i = 0u; i < 4u; i++) {
        if (c[i].x == hi.x && c[i].x != lo.x) word |= 1u << (24u + 2u * i);
        else if (c[i].x != lo.x) ok = false;
        if (c[i].y == hi.y && c[i].y != lo.y) word |= 1u << (25u + 2u * i);
        else if (c[i].y != lo.y) ok = false;
    }
    return ok;
}
/// A quad's record and, for a box, its second slot; which of the three layouts it takes.
uint pack(Quad q, out uint w[6], out uint ends[6]) {
    for (uint i = 0u; i < 6u; i++) w[i] = ends[i] = 0u;
    uint uv;
    bool uv_ok = uv_word(q.uv, uv), light_ok = true, even = true;
    uint colors_[4];
    for (uint i = 0u; i < 4u; i++) {
        light_ok = light_ok && (q.light[i] & 0x0303u) == 0u;
        colors_[i] = color_of(q.gray[i], q.tint, q.alpha);
        even = even && colors_[i] == colors_[0];
    }
    // `pack_quad`: on the 1/16 grid, in the section, a rectangle across one axis.
    bool grid_ok = uv_ok;
    uvec3 p[4];
    for (uint i = 0u; i < 4u; i++) {
        vec3 v = q.pos[i], s = v * 16.0;
        uvec3 bits = floatBitsToUint(v);
        for (uint k = 0u; k < 3u; k++) {
            bool inside = v[k] >= 0.0 && v[k] <= 16.0;
            p[i][k] = inside ? uint(s[k]) : 0u;
            grid_ok = grid_ok && inside && floatBitsToUint(s[k]) == floatBitsToUint(float(p[i][k]));
        }
    }
    if (grid_ok) {
        uint axis = 3u;
        for (uint k = 0u; k < 3u && axis == 3u; k++)
            if (p[1][k] == p[0][k] && p[2][k] == p[0][k] && p[3][k] == p[0][k]) axis = k;
        if (axis < 3u) {
            uint u = (axis + 1u) % 3u, v = (axis + 2u) % 3u;
            uint lo_u = min(min(p[0][u], p[1][u]), min(p[2][u], p[3][u]));
            uint hi_u = max(max(p[0][u], p[1][u]), max(p[2][u], p[3][u]));
            uint lo_v = min(min(p[0][v], p[1][v]), min(p[2][v], p[3][v]));
            uint hi_v = max(max(p[0][v], p[1][v]), max(p[2][v], p[3][v]));
            uint ext_u = hi_u - lo_u, ext_v = hi_v - lo_v, plane = p[0][axis];
            bool cube = ((plane | lo_u | lo_v) & 15u) == 0u && ext_u == 16u && ext_v == 16u;
            bool ok = ext_u != 0u && ext_u <= 16u && ext_v != 0u && ext_v <= 16u && (cube ? light_ok : even);
            uint step_[4];
            for (uint i = 0u; i < 4u; i++) {
                ok = ok && (p[i][u] == lo_u || p[i][u] == hi_u) && (p[i][v] == lo_v || p[i][v] == hi_v);
                uint du = uint(p[i][u] != lo_u), dv = uint(p[i][v] != lo_v);
                step_[i] = dv << 1 | (du ^ dv);
            }
            uint start = step_[0];
            bool one = step_[1] == (start + 1u & 3u) && step_[2] == (start + 2u & 3u) && step_[3] == (start + 3u & 3u);
            bool two = step_[1] == (start + 3u & 3u) && step_[2] == (start + 2u & 3u) && step_[3] == (start + 1u & 3u);
            if (ok && (one || two)) {
                uint dir = one ? 0u : 1u;
                w[2] = uv;
                if (cube) {
                    uvec3 at;
                    uint side = plane >> 8;
                    at[axis] = (plane >> 4) - side;
                    at[u] = lo_u >> 4;
                    at[v] = lo_v >> 4;
                    uint l[4];
                    for (uint i = 0u; i < 4u; i++) l[i] = (q.light[i] & 0xFFu) >> 2 | (q.light[i] >> 10) << 6;
                    w[0] = q.tint | q.alpha << 24;
                    w[1] = q.gray[0] | q.gray[1] << 8 | q.gray[2] << 16 | q.gray[3] << 24;
                    w[3] = q.layer | l[0] << 16;
                    w[4] = l[1] | l[2] << 12;
                    w[5] = l[3] | (at.x | at.y << 4 | at.z << 8 | axis << 12 | side << 14 | start << 15 | dir << 17) << 12;
                } else {
                    w[0] = colors_[0];
                    w[1] = plane | lo_u << 9 | lo_v << 18 | (ext_u - 1u) << 27;
                    w[3] = q.layer | q.light[0] << 16;
                    w[4] = q.light[1] | q.light[2] << 16;
                    w[5] = q.light[3] | (ext_v - 1u) << 16 | axis << 20 | start << 22 | dir << 24 | 1u << 30;
                }
                return RECORD;
            }
        }
    }
    // `pack_box`: at most two positions on each axis.
    bool box = uv_ok && light_ok;
    uint sides_ = 0u;
    for (uint k = 0u; k < 3u; k++) {
        uint lo = floatBitsToUint(q.pos[0][k]), hi = lo;
        for (uint i = 1u; i < 4u; i++) {
            uint at = floatBitsToUint(q.pos[i][k]);
            if (at == lo) continue;
            if (hi != lo && at != hi) box = false;
            hi = at;
            sides_ |= 1u << (3u * i + k);
        }
        ends[k] = lo;
        ends[k + 3u] = hi;
    }
    if (!box) return WHOLE;
    uint l[4];
    for (uint i = 0u; i < 4u; i++) l[i] = (q.light[i] & 0xFFu) >> 2 | (q.light[i] >> 10) << 6;
    w[0] = even ? colors_[0] : q.tint | q.alpha << 24;
    w[1] = even ? 0u : q.gray[0] | q.gray[1] << 8 | q.gray[2] << 16 | q.gray[3] << 24;
    w[2] = uv;
    w[3] = q.layer | l[0] << 16 | (l[3] >> 8) << 28;
    w[4] = l[1] | l[2] << 12 | (l[3] & 255u) << 24;
    w[5] = 3u << 30 | uint(!even) << 29 | sides_ << 16;
    return BOXED;
}

// --- items ---
#define ITEM_FACE(w) ((w) & 0xFFFFFFu)
#define ITEM_PART(w) ((w) >> 24 & 15u)
#define ITEM_FLUID 0x10000000u
Quad item_quad(uint job, uint cell, uint word, bool ao) {
    ivec3 g = origin_of(JOB(job, J_KEY)) + cell_of(cell);
    uint state = block(g);
    return (word & ITEM_FLUID) != 0u ? fluid_quad(job, cell, g, state, ITEM_FACE(word))
                                     : model_quad(job, cell, g, state, ITEM_FACE(word), ao);
}
uvec4 vertex_xyzu(Quad q, uint i) {
    return uvec4(floatBitsToUint(q.pos[i]), q.uv[i]);
}
void write_vertices(uint slot, Quad q) {
    [[unroll]] for (uint i = 0u; i < 4u; i++) {
        uint at = (slot + i) * 6u;
        uvec4 v = vertex_xyzu(q, i);
        arena[at] = v.x;
        arena[at + 1u] = v.y;
        arena[at + 2u] = v.z;
        arena[at + 3u] = v.w;
        arena[at + 4u] = q.layer | q.light[i] << 16;
        arena[at + 5u] = color_of(q.gray[i], q.tint, q.alpha);
    }
}
uint offset_in(uint job, uint part, uint rank) {
    return SLICE(JOB(job, J_SLICES) + (rank >> 16 & 63u), S_OFFSETS + part) + (rank & 0xFFFFu);
}
/// The slot of an item: its section's first plus its slice's first of its part.
uint slot_of(uint job, uint part, uint rank) {
    return JOB(job, J_BASE) + offset_in(job, part, rank);
}
