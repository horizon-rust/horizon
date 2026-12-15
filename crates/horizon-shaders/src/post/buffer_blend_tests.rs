use super::*;
#[test]
fn buffer_blends_use_colortex_numbers_and_preserve_explicit_off() {
    let props = Properties::parse(
        "blend.gbuffers_water=off\nblend.gbuffers_water.colortex13=ONE ONE_MINUS_SRC_ALPHA ONE ONE_MINUS_SRC_ALPHA\nblend.gbuffers_water.colortex2=off\n",
        &Macros::standard(),
    );
    let overrides = buffer_blends(&props, "gbuffers_water");
    assert_eq!(blend(&props, "gbuffers_water"), Some(None));
    assert_eq!(
        overrides,
        vec![
            (
                13,
                Some([
                    Factor::One,
                    Factor::OneMinusSrcAlpha,
                    Factor::One,
                    Factor::OneMinusSrcAlpha
                ])
            ),
            (2, None)
        ]
    );
}

#[test]
fn water_defaults_blend_colour_only_and_respect_overrides() {
    let pack = Pack::from_zip_bytes(
        "water-blending",
        crate::pack::tests::zip(&[
            ("shaders/gbuffers_water.vsh", "#version 120\nvoid main() { gl_Position = ftransform(); }"),
            ("shaders/gbuffers_water.fsh", "#version 120\n/* DRAWBUFFERS:320 */\nvoid main() { gl_FragData[0] = vec4(0.5); gl_FragData[1] = vec4(0.5); gl_FragData[2] = vec4(0.5); }"),
        ]),
    ).unwrap();
    let macros = Macros::standard();
    let inputs = GameInputs {
        terrain: Some(GbuffersInputs::default()),
        ..Default::default()
    };
    let load = |properties: &str| {
        load_post(
            &pack,
            "",
            &Properties::parse(properties, &macros),
            &macros,
            &inputs,
        )
        .water
        .unwrap()
    };
    let effective = |p: &PostProgram, n| {
        p.buffer_blends
            .iter()
            .find(|(buffer, _)| *buffer == n)
            .map_or(p.blend, |(_, blend)| *blend)
    };
    let p = load("");
    assert_eq!(p.buffers, vec![3, 2, 0]);
    assert_eq!(effective(&p, 0), Some(TRANSLUCENT_BLEND));
    assert_eq!(effective(&p, 2), None);
    assert_eq!(effective(&p, 3), None);
    let p = load(
        "blend.gbuffers_water.colortex2=ONE ONE ZERO ONE\nblend.gbuffers_water.colortex0=off\n",
    );
    assert_eq!(effective(&p, 0), None);
    assert_eq!(
        effective(&p, 2),
        Some([Factor::One, Factor::One, Factor::Zero, Factor::One])
    );
    assert_eq!(effective(&p, 3), None);
    let p = load("blend.gbuffers_water=ONE ONE ZERO ONE\nblend.gbuffers_water.colortex2=off\n");
    assert_eq!(
        effective(&p, 0),
        Some([Factor::One, Factor::One, Factor::Zero, Factor::One])
    );
    assert_eq!(effective(&p, 2), None);
    assert_eq!(
        effective(&p, 3),
        Some([Factor::One, Factor::One, Factor::Zero, Factor::One])
    );
}
