// What the shaders need to know of the game's tables, set when a world is opened (`mesher/gpu_tables.rs`): the numbers
// written here are only so that they compile. A sprite's layer has its animated layer's number above bit 16.
layout(constant_id = 0) const uint SHAPES = 1u;         // face shapes that `joins` knows
layout(constant_id = 1) const uint PLAINS = 0u;
layout(constant_id = 2) const uint WATER_STATE = 0u;    // the full water block
layout(constant_id = 3) const uint MAX_PARTS = 1u;      // the most models one state draws
layout(constant_id = 4) const uint WATER_STILL = 0u;
layout(constant_id = 5) const uint WATER_FLOW = 0u;
layout(constant_id = 6) const uint WATER_OVERLAY = 0u;
layout(constant_id = 7) const uint LAVA_STILL = 0u;
layout(constant_id = 8) const uint LAVA_FLOW = 0u;
layout(constant_id = 9) const uint LAVA_TIER = 0u;
#define GRID 128

// Written by the game too: per direction, how light a block's and a fluid's face is, and the mesher's neighbour tables.
uint shades(const uint d) { return d; }
uint fluid_shades(const uint d) { return d; }
uint corners(const uint d) { return d; }
uint weights(const uint k) { return k; }  // four a direction
