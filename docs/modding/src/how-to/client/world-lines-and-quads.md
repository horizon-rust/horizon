# World lines and quads

Draw unlit lines and quads at world positions from any hook that is given a
`WorldDrawContext`, such as `submit_custom_geometry` or `render_level_stage`.
`lines` and `quads` take one colour each. `gradient_lines` and `gradient_quads` take a
colour per end or per corner, and blend between them as vanilla blends vertex colours.

```rust,ignore
fn submit_custom_geometry(&self, _: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
    // A path that fades from red to blue.
    let _ = event.draw.gradient_lines(&[WorldGradientLine::new(
        [0.5, 65.0, 0.5],
        [8.5, 65.0, 0.5],
        0xffff0000,
        0xff0000ff,
        3.0,
        WorldDepth::Tested,
    )]);
    // A wall of light, half transparent at the floor and gone at the top. Corners run top left,
    // bottom left, bottom right, top right, and each colour is for the corner at its place.
    let _ = event.draw.gradient_quads(&[WorldGradientQuad::new(
        [
            [0.5, 68.0, 2.5],
            [0.5, 64.0, 2.5],
            [8.5, 64.0, 2.5],
            [8.5, 68.0, 2.5],
        ],
        [0x0000ff00, 0x8000ff00, 0x8000ff00, 0x0000ff00],
        WorldDepth::Tested,
    )]);
}
```

Colours are `0xAARRGGBB`, and alpha blends without writing depth. A line's width is in
screen pixels. A quad is two triangles, corners 0, 1, 2 and 0, 2, 3, so four unrelated
colours show the seam between them, as they do in vanilla.

Plain and gradient batches share the view's capacity (4,096 lines and 4,096 quads by
default, reported by `usage()`). Within a stage, lines of one depth mode draw in the order
submitted, and so do quads of one depth mode. A line and a quad, or two items of different
depth modes, do not keep their submission order. A batch with a coordinate or width that is
not finite, a width of zero or less, or more items than there is room for is refused whole
with a `DrawError`.
