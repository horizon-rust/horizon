// What the shaders need to know of the game's data. The constants are set when a world is opened (`src/world.rs`); the
// numbers written here are only so that they compile. `DEPTHS` and the block numbers are fixed, and checked there.
layout(constant_id = 0) const uint COLUMNS = 10u;           // values of a column (`columns_at`); climate's come first
layout(constant_id = 1) const uint LATTICES = 8u;           // values of a cell's corner
layout(constant_id = 2) const uint COLUMN_NOISES = 16u;     // the surface's 2D noises
layout(constant_id = 3) const uint NEAR_COUNT = 4u;         // noise layers sampled block by block
layout(constant_id = 4) const uint TABLE_FROZEN = 0u;       // the frozen oceans' three permutations
layout(constant_id = 5) const uint B_ERODED_BADLANDS = 0u;  // biomes
layout(constant_id = 6) const uint B_FROZEN_OCEAN = 1u;
layout(constant_id = 7) const uint B_DEEP_FROZEN_OCEAN = 2u;
layout(constant_id = 8) const bool MELTS_FROZEN_OCEAN = false;
layout(constant_id = 9) const bool MELTS_DEEP_FROZEN_OCEAN = false;
layout(constant_id = 10) const uint MAX_ELLIPSOIDS = 1u;    // room in the lists
layout(constant_id = 11) const uint MAX_TUNNELS = 1u;
layout(constant_id = 12) const uint MAX_CANYONS = 1u;
layout(constant_id = 13) const uint MAX_PACKED = 1u;
layout(constant_id = 14) const float VEIN_CHANCE_0 = 0.0;   // of a raw ore block
layout(constant_id = 15) const float VEIN_CHANCE_1 = 0.0;
#define TABLE_INFO (TABLE_FROZEN + 3u)
#define DEPTHS 4u           // depth intervals of the climate boxes

#define SEA_LEVEL 63
#define CELL_LEVELS 35u     // the aquifer's grid along Y, and where it starts
#define CELL_LOW -7
#define VEIN_TOP 51
#define HEIGHT_MAPS uvec3(0u, 2u, 4u)  // the three of the six heightmaps that differ

#define AIR 0u
#define WATER 1u
#define LAVA 2u
#define STONE 3u
#define PACKED_ICE 4u
#define SNOW_BLOCK 5u

#define C_OFFSET 0u         // places in `columns`
#define C_TEMPERATURE 1u
#define C_VEGETATION 2u
#define C_CONTINENTS 3u
#define C_EROSION 4u
#define C_RIDGES 5u

#define K_SURFACE 0u        // places in `column_noises`
#define K_SURFACE_SECONDARY 1u
#define K_CLAY_BANDS_OFFSET 2u
#define K_BADLANDS_SURFACE 3u
#define K_BADLANDS_PILLAR 4u
#define K_BADLANDS_PILLAR_ROOF 5u
#define K_ICEBERG_SURFACE 6u
#define K_ICEBERG_PILLAR 7u
#define K_ICEBERG_PILLAR_ROOF 8u

// Doubles as their two words: GLSL has no f64 literal that is sure to be the nearest.
#define SKEW f64(0xd0b09954u, 0x3fd76cf5u)
#define UNSKEW f64(0x74df99c8u, 0x3fcb0cb1u)
#define F64_0_05 f64(0x9999999au, 0x3fa99999u)
#define F64_0_09 f64(0x70a3d70au, 0x3fb70a3du)
#define F64_1_2 f64(0x33333333u, 0x3ff33333u)
#define F64_0_01 f64(0x47ae147bu, 0x3f847ae1u)
#define F64_0_15 f64(0x33333333u, 0x3fc33333u)
#define F64_0_2 f64(0x9999999au, 0x3fc99999u)
#define F64_1_8 f64(0xcccccccdu, 0x3ffcccccu)
const float SEVENTHS[3] = float[](uintBitsToFloat(0x3e124925u), uintBitsToFloat(0x3e924925u), uintBitsToFloat(0x3f124925u));
