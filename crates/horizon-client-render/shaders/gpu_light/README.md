# Light of whole columns on the GPU

Block and sky light of new columns in compute shaders, equal to `light_chunk` (`crates/horizon-client-render/src/light.rs`)
cell for cell. `streaming/gpu_light.rs` in the same crate runs them while a world loads
([docs/gpu-chunk-loading.md](../../../../docs/gpu-chunk-loading.md)).

## What light is

A cell's light is the largest of its own (block light: what it emits; sky light: 15 from the top of the world down to
the first cell with dampening or the first closed face) and, for each neighbour, that neighbour's light minus
`max(1, dampening)`, unless the two cells' faces together close the square between them. Every step loses at least 1, so
exactly one assignment satisfies this, and any order of propagation ends there. Light crosses at most 14 cells: a
column needs the blocks of its 8 neighbours, and nothing of their light.

The game's 37,840 states dampen by 0, 1 or 15 only, so light loses exactly 1 a step or doesn't enter. "Light of at least n" is
then one bit a cell, and a step is shifts, ands and ors on 32 cells at once. `gpu_light.rs` refuses tables with another
dampening (a mod could add one) and states with `dynamic_light`; those columns belong on the CPU.

## Passes

| Shader | Does |
| --- | --- |
| `unpack` | per section that isn't one plain state: stored blocks to bit sets (open, clear to the sky, closed faces to +x, +y, +z, the emitted light's 4 bits) |
| `sky` | down each column: where the sky reaches |
| `active`, `args` | lists the sections light can move in, sky and block light apart |
| `spread` | 15 rounds: the sources of 15, then the cells of at least 14, 13, ... 1 |
| `pack` | the light as nibbles in `NibbleRows` order; a section of one value is just that value |
