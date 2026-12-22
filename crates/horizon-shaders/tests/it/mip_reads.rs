//! Static mip-read analysis tests (`module_mip_read_bindings`) across synthetic GLSL shaders and
//! real shader packs.

use std::io::{Cursor, Write};
use std::path::Path;

use horizon_shaders::{
    BUFFERS, Group, Macros, Pack, Target, buffer_index, dimension_folder, discover, load_post,
    module_mip_read_bindings, preprocess, read_properties, translate_composite,
};

fn make_zip(files: &[(&str, &str)]) -> Pack {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, src) in files {
        zip.start_file(
            format!("shaders/{name}"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(src.as_bytes()).unwrap();
    }
    Pack::from_zip_bytes("mip-reads-test.zip", zip.finish().unwrap().into_inner()).unwrap()
}

const FULL_VSH: &str = "#version 330 compatibility\n\
    varying vec2 uv;\n\
    void main() { uv = gl_MultiTexCoord0.xy; gl_Position = ftransform(); }\n";

fn mip_read_names(fsh: &str) -> Vec<String> {
    let pack = make_zip(&[("composite.vsh", FULL_VSH), ("composite.fsh", fsh)]);
    let macros = Macros::standard();
    let prog = translate_composite(
        &preprocess(&pack, "composite.vsh", &macros),
        &preprocess(&pack, "composite.fsh", &macros),
        Target::Buffers,
    )
    .unwrap();
    let mut read = module_mip_read_bindings(&prog.vertex);
    read.extend(module_mip_read_bindings(&prog.fragment));
    let mut names: Vec<String> = prog
        .interface
        .samplers
        .iter()
        .filter(|s| read.contains(&(0, s.binding)))
        .map(|s| s.name.clone())
        .collect();
    names.sort();
    names
}

#[test]
fn level_zero_reads_do_not_require_mipmaps() {
    let fsh = "#version 400 compatibility\n\
        uniform sampler2D colortex0;\n\
        uniform sampler2D colortex1;\n\
        uniform sampler2D colortex2;\n\
        uniform sampler2D colortex3;\n\
        uniform sampler2D colortex4;\n\
        varying vec2 uv;\n\
        vec4 fetch_zero(sampler2D s, vec2 p) { return textureLod(s, p, float(0)); }\n\
        void main() {\n\
            vec4 a = texelFetch(colortex0, ivec2(gl_FragCoord.xy), 0);\n\
            vec4 b = textureLod(colortex1, uv, 0.0);\n\
            vec4 c = textureLod(colortex2, uv, -1.0);\n\
            vec4 d = fetch_zero(colortex3, uv);\n\
            vec4 e = textureGather(colortex4, uv, 0);\n\
            ivec2 sz = textureSize(colortex0, 0);\n\
            gl_FragData[0] = a + b + c + d + e + vec4(float(sz.x) * 0.001);\n\
        }\n";
    assert_eq!(mip_read_names(fsh), Vec::<String>::new());
}

#[test]
fn nonzero_lod_auto_bias_grad_num_levels_and_wrapping_casts_require_mipmaps() {
    let fsh = "#version 430 compatibility\n\
        uniform sampler2D colortex0;\n\
        uniform sampler2D colortex1;\n\
        uniform sampler2D colortex2;\n\
        uniform sampler2D colortex3;\n\
        uniform sampler2D colortex4;\n\
        uniform sampler2D colortex5;\n\
        uniform sampler2D colortex6;\n\
        uniform sampler2D colortex7;\n\
        uniform sampler2D colortex8;\n\
        uniform sampler2D colortex9;\n\
        varying vec2 uv;\n\
        vec4 inner_helper(sampler2D s, vec2 p) { return textureLod(s, p, 2.0); }\n\
        vec4 outer_helper(sampler2D s, vec2 p) { return inner_helper(s, p); }\n\
        void main() {\n\
            vec4 r0 = texture(colortex0, uv);\n\
            vec4 r1 = outer_helper(colortex1, uv);\n\
            vec4 r2 = texelFetch(colortex2, ivec2(gl_FragCoord.xy), 1);\n\
            vec4 r3 = textureGrad(colortex3, uv, dFdx(uv), dFdy(uv));\n\
            ivec2 s4 = textureSize(colortex4, 1);\n\
            vec4 r5 = texture(colortex5, uv, 0.5);\n\
            int lv6 = textureQueryLevels(colortex6);\n\
            vec4 r7 = textureLod(colortex7, uv, float(uint(-1)));\n\
            vec2 q8 = textureQueryLod(colortex8, uv);\n\
            vec4 r9 = texelFetch(colortex9, ivec2(gl_FragCoord.xy), 0);\n\
            gl_FragData[0] = r0 + r1 + r2 + r3 + vec4(float(s4.x + lv6) + q8.x) + r5 + r7 + r9;\n\
        }\n";
    assert_eq!(
        mip_read_names(fsh),
        vec![
            "colortex0",
            "colortex1",
            "colortex2",
            "colortex3",
            "colortex4",
            "colortex5",
            "colortex6",
            "colortex7",
            "colortex8",
        ]
    );
}

#[test]
fn helper_specializes_distinct_image_arguments() {
    let fsh = "#version 330 compatibility\n\
        uniform sampler2D colortex0;\n\
        uniform sampler2D colortex1;\n\
        uniform sampler2D colortex2;\n\
        varying vec2 uv;\n\
        vec4 mip_sample(sampler2D s, vec2 p) { return textureLod(s, p, 3.0); }\n\
        void main() {\n\
            vec4 a = mip_sample(colortex0, uv);\n\
            vec4 b = mip_sample(colortex1, uv);\n\
            vec4 c = texelFetch(colortex2, ivec2(gl_FragCoord.xy), 0);\n\
            gl_FragData[0] = a + b + c;\n\
        }\n";
    assert_eq!(mip_read_names(fsh), vec!["colortex0", "colortex1"]);
}

#[test]
fn real_packs_mipmap_pruning_corpus() {
    let Some(dir) = std::env::var_os("HORIZON_TEST_SHADER_PACKS") else {
        return;
    };
    let mut saw_any_pack = false;
    let mut pruned_any = false;
    for found in discover(Path::new(&dir)) {
        if found.problem.is_some() {
            continue;
        }
        saw_any_pack = true;
        let pack = Pack::open(&found.path).unwrap();
        let mut macros = Macros::standard();
        macros.define_renderer(4);
        let (props, _) = read_properties(&pack, &mut macros);
        let folder = dimension_folder(&pack, 0);
        let post = load_post(&pack, &folder, &props, &macros, &Default::default());

        let program_mip_reads = |p: &horizon_shaders::PostProgram| -> u16 {
            let mut mask = 0u16;
            if let Some(prog) = &p.program {
                let mut bindings = module_mip_read_bindings(&prog.vertex);
                bindings.extend(module_mip_read_bindings(&prog.fragment));
                for s in &prog.interface.samplers {
                    if bindings.contains(&(0, s.binding))
                        && let Some(b) = buffer_index(&s.name)
                    {
                        mask |= 1u16 << b;
                    }
                }
            }
            for (_, c) in &p.compute {
                let bindings = module_mip_read_bindings(&c.module);
                for s in &c.interface.samplers {
                    if bindings.contains(&(0, s.binding))
                        && let Some(b) = buffer_index(&s.name)
                    {
                        mask |= 1u16 << b;
                    }
                }
            }
            mask
        };

        let mut opaque_mip_reads = 0u16;
        for p in [
            &post.terrain,
            &post.terrain_cutout,
            &post.sky,
            &post.sky_textured,
            &post.clouds,
            &post.lines,
            &post.entities,
            &post.block,
            &post.damaged_block,
            &post.hand,
        ]
        .into_iter()
        .flatten()
        {
            opaque_mip_reads |= program_mip_reads(p);
        }
        let mut translucent_mip_reads = 0u16;
        for p in [
            &post.water,
            &post.weather,
            &post.hand_water,
            &post.entities_translucent,
            &post.block_translucent,
            &post.particles,
            &post.particles_translucent,
            &post.beacon_beam,
        ]
        .into_iter()
        .flatten()
        {
            translucent_mip_reads |= program_mip_reads(p);
        }

        let mut total_decls = 0usize;
        let mut live_decls = 0usize;
        for (i, p) in post.programs.iter().enumerate() {
            if p.mipmaps == 0 {
                continue;
            }
            for b in 0..BUFFERS {
                if p.mipmaps & (1 << b) == 0 {
                    continue;
                }
                total_decls += 1;
                if program_mip_reads(p) & (1 << b) != 0 {
                    live_decls += 1;
                    continue;
                }
                if p.program.is_some() && p.buffers.iter().any(|&buf| buf as usize == b) {
                    continue;
                }
                let mut checked_opaque =
                    !matches!(p.group, Group::Setup | Group::Begin | Group::Prepare);
                let mut checked_translucent = !matches!(
                    p.group,
                    Group::Setup | Group::Begin | Group::Prepare | Group::Deferred
                );
                let mut live = false;
                let mut killed = false;
                for q in &post.programs[i + 1..] {
                    if !checked_opaque
                        && !matches!(q.group, Group::Setup | Group::Begin | Group::Prepare)
                    {
                        checked_opaque = true;
                        if opaque_mip_reads & (1 << b) != 0 {
                            live = true;
                            break;
                        }
                    }
                    if !checked_translucent && matches!(q.group, Group::Composite | Group::Final) {
                        checked_translucent = true;
                        if translucent_mip_reads & (1 << b) != 0 {
                            live = true;
                            break;
                        }
                    }
                    if program_mip_reads(q) & (1 << b) != 0 {
                        live = true;
                        break;
                    }
                    let writes_b = q.group != Group::Setup
                        && q.program.is_some()
                        && q.buffers.iter().any(|&buf| buf as usize == b);
                    if writes_b {
                        killed = true;
                        break;
                    }
                }
                if !live && !killed {
                    if !checked_opaque && opaque_mip_reads & (1 << b) != 0 {
                        live = true;
                    }
                    if !checked_translucent && translucent_mip_reads & (1 << b) != 0 {
                        live = true;
                    }
                }
                if live {
                    live_decls += 1;
                }
            }
        }
        assert!(live_decls <= total_decls);
        if live_decls < total_decls {
            pruned_any = true;
        }
    }
    assert!(saw_any_pack, "HORIZON_TEST_SHADER_PACKS contained no packs");
    assert!(
        pruned_any,
        "expected at least one real pack in corpus to prune a dead mipmap declaration"
    );
}
