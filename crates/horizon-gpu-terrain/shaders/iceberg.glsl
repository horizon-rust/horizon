// frozen_ocean_with_melt and the biome temperature it asks for. The simplex noises have fixed seeds.
const ivec3 SIMPLEX[12] = ivec3[](ivec3(1, 1, 0), ivec3(-1, 1, 0), ivec3(1, -1, 0), ivec3(-1, -1, 0), ivec3(1, 0, 1), ivec3(-1, 0, 1),
    ivec3(1, 0, -1), ivec3(-1, 0, -1), ivec3(0, 1, 1), ivec3(0, -1, 1), ivec3(0, 1, -1), ivec3(0, -1, -1));
double simplex_corner(uint table, int i, int j, dvec2 at) {
    double left = 0.5lf - at.x * at.x - at.y * at.y;
    if (left < 0.0lf) return 0.0lf;
    uint inner = permutation[table * 256u + uint(j & 255)] & 255u;
    ivec3 g = SIMPLEX[(permutation[table * 256u + ((uint(i & 255) + inner) & 255u)] & 255u) % 12u];
    double squared = left * left;
    return squared * squared * (double(g.x) * at.x + double(g.y) * at.y);
}
float simplex(uint table, double x, double y) {
    double shift = (x + y) * SKEW;
    int i = floor_i32(x + shift), j = floor_i32(y + shift);
    shift = double(i + j) * UNSKEW;
    double dx = x - (double(i) - shift), dy = y - (double(j) - shift);
    int a = dx > dy ? 1 : 0, b = 1 - a;
    double first = simplex_corner(table, i, j, dvec2(dx, dy));
    double second = simplex_corner(table, i + a, j + b, dvec2(dx - double(a) + UNSKEW, dy - double(b) + UNSKEW));
    double third = simplex_corner(table, i + 1, j + 1, dvec2(dx - 1.0lf + 2.0lf * UNSKEW, dy - 1.0lf + 2.0lf * UNSKEW));
    return float(70.0lf * (first + second + third));
}
bool warm_patch() {  // where the frozen modifier gives 0.2
    double x = double(p.x), z = double(p.z);
    float frozen = 0.0;
    for (uint k = 0u; k < 3u; k++) {
        double frequency = k == 0u ? 1.0lf : k == 1u ? 0.5lf : 0.25lf;
        frozen += SEVENTHS[k] * simplex(TABLE_FROZEN + k, x * F64_0_05 * frequency, z * F64_0_05 * frequency);
    }
    return widen(frozen * 7.0) + widen(simplex(TABLE_INFO, x * F64_0_2, z * F64_0_2)) < F64_0_3
        && widen(simplex(TABLE_INFO, x * F64_0_09, z * F64_0_09)) < F64_0_8;
}
void iceberg(uint biome, int surface_y) {
    double amplitude = java_min_f64(abs(widen(column_noise(K_ICEBERG_SURFACE)) * 8.25lf),
        widen(column_noise(K_ICEBERG_PILLAR) * 15.0));
    if (amplitude <= F64_1_8) return;
    double roof = abs(widen(column_noise(K_ICEBERG_PILLAR_ROOF)) * 1.5lf);
    double height_ = java_min_f64(amplitude * amplitude * F64_1_2, ceil(roof * 40.0lf) + 14.0lf);
    if (biome == B_DEEP_FROZEN_OCEAN ? MELTS_DEEP_FROZEN_OCEAN || warm_patch() : MELTS_FROZEN_OCEAN || warm_patch()) height_ -= 2.0lf;
    if (height_ <= 2.0lf) return;
    int low = to_i32(63.0lf - height_ - 7.0lf), high = to_i32(height_ + 63.0lf);
    p.y = 0;
    Xoroshiro r = random_at(root, p);
    uint snow_limit = 2u + next_int_bound(r, 4u), snow = 0u;
    int snow_height = 81 + int(next_int_bound(r, 10u));
    uint base = column * 96u;
    for (int y = max(surface_y, high + 1); y >= minimum_surface; y--) {
        int i = y + 64;
        if (i > 383) continue;
        if (i < 0) break;
        uint word = result_blocks[base + uint(i >> 2)], block = word >> ((i & 3) * 8) & 255u;
        bool fill = block == AIR && y < high && next_double(r) > F64_0_01;
        if (!fill) fill = block == WATER && y > low && y < 63 && next_double(r) > F64_0_15;
        if (!fill) continue;
        uint state = PACKED_ICE;
        if (snow <= snow_limit && y > snow_height) {
            snow++;
            state = SNOW_BLOCK;
        }
        if ((mask[chunk * 3072u + (column & 255u) * 12u + uint(i >> 5)] >> (i & 31) & 1u) == 0u)
            result_blocks[base + uint(i >> 2)] = (word & ~(255u << ((i & 3) * 8))) | state << ((i & 3) * 8);
    }
    unset = 63u;
    for (uint k = 0u; k < 6u; k++) heights[chunk * 1536u + k * 256u + (column & 255u)] = 0u;
    for (int i = 383; i >= 0 && unset != 0u; i--) {
        uint block = result_blocks[base + uint(i >> 2)] >> ((i & 3) * 8) & 255u;
        if (block != AIR) height(i, block);
    }
}
