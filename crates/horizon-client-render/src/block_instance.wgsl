// One falling block's vertices, kept once per model, and one instance per block: where it is
// (camera-relative), its light and which model. The vertex is `vs_entity`'s, so the fragments are
// the ones the same vertices in the entity stream would have made.

// Two vectors a vertex: position and u; v, colour, normal and a spare word.
@group(1) @binding(0) var<uniform> block_meshes: array<vec4<u32>, 3072>;

@vertex fn vs_block_instance(@builtin(vertex_index) corner: u32,
    @location(0) origin: vec3<f32>, @location(1) light_mesh: vec2<u32>) -> Out {
    let at = (light_mesh.y * 24u + corner) * 2u;
    let a = block_meshes[at];
    let b = block_meshes[at + 1u];
    let light = vec4(light_mesh.x & 0xffu, (light_mesh.x >> 8u) & 0xffu, 0u, 0u);
    let uv = bitcast<vec2<f32>>(vec2(a.w, b.x));
    var out = entity_vertex(bitcast<vec3<f32>>(a.xyz) + origin, uv, 0u, unpack4x8unorm(b.y), light,
        unpack4x8snorm(b.z));
    out.uv_glint = vec4(uv, 0.0, 0.0);
    return out;
}
