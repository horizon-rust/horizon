//! Render pipelines a client mod registers as plain data, and the quads it draws with them.
use crate::{Identifier, WorldDepth};

/// A pipeline registered by `Hooks::register_render_pipelines`: a fragment shader from the
/// mod's assets and the fixed state it draws with. This is a restricted form: the mod supplies
/// the fragment stage and the host fixes the rest. Vanilla requires a vertex shader and a
/// primitive type; this API fixes both. The engine builds every GPU object.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct RenderPipeline {
    owner: String,
    /// The pipeline's own name (`mymod:glow`), in a namespace the mod owns.
    pub id: Identifier,
    /// The fragment shader (`mymod:glow` is `assets/mymod/shaders/pipeline/glow.wgsl`), as the
    /// mod's assets or a resource pack supply it.
    pub fragment: Identifier,
    /// What the pipeline's draws are made of.
    pub vertex_format: PipelineVertexFormat,
    /// How the shader's result joins the frame.
    pub blend: PipelineBlend,
    /// Whether nearer world surfaces hide the draw.
    pub depth: WorldDepth,
    /// Whether fragments drawn by this pipeline write depth. Default `false`.
    pub depth_write: bool,
    /// Whether a resource load may go on without this pipeline (NeoForge's
    /// `registerOptionalPipeline`). A required pipeline (NeoForge's `registerPipeline`, the
    /// default) that a load cannot build fails the load: the game does not start, and a reload
    /// fails and keeps the previous resources. An optional one is logged once by id and resolves
    /// to [`RenderPipelineError::Invalid`] while the other pipelines draw.
    pub optional: bool,
    /// What the shader samples with `pipeline_texture(uv)`, if anything ([`Self::textured`]).
    /// `None`, the default, binds no texture: the shader reads only its input and `frame`.
    pub texture: Option<PipelineTexture>,
    /// What kind of world geometry this pipeline draws, used to select default shader-pack
    /// program fallback chains and pass slots when a shader pack is active.
    pub geometry_class: PipelineGeometryClass,
    /// Optional declarative shader-pack integration metadata (program fallback chain,
    /// preprocessor defines, auxiliary depth target, per-frame uniforms, GLSL vertex inputs).
    pub pack_binding: Option<PackBinding>,
}
impl RenderPipeline {
    /// Describe a required pipeline that draws [`PipelineVertexFormat::PositionTexColor`]
    /// geometry.
    pub fn new(
        id: Identifier,
        fragment: Identifier,
        blend: PipelineBlend,
        depth: WorldDepth,
    ) -> Self {
        Self {
            owner: String::new(),
            id,
            fragment,
            vertex_format: PipelineVertexFormat::PositionTexColor,
            blend,
            depth,
            depth_write: false,
            optional: false,
            texture: None,
            geometry_class: PipelineGeometryClass::Basic,
            pack_binding: None,
        }
    }
    /// The owning mod, assigned by the host after registration.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// Control whether this pipeline writes to the depth buffer.
    pub fn depth_write(mut self, write: bool) -> Self {
        self.depth_write = write;
        self
    }

    /// Let a resource load that cannot build this pipeline go on without it (NeoForge's
    /// `registerOptionalPipeline`).
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// Let the shader sample `texture` with `pipeline_texture(uv)` (vanilla's `Sampler0`, as
    /// `RenderPipeline.withSampler` declares it). A texture the load refuses
    /// ([`PipelineTextureError`]) refuses the pipeline as a missing shader does: a required one
    /// fails the load, an optional one is logged with the named cause and resolves to
    /// [`RenderPipelineError::Invalid`].
    pub fn textured(mut self, texture: PipelineTexture) -> Self {
        self.texture = Some(texture);
        self
    }

    /// Declare what kind of geometry this pipeline draws for shader-pack integration.
    pub fn geometry_class(mut self, class: PipelineGeometryClass) -> Self {
        self.geometry_class = class;
        self
    }

    /// Attach optional declarative shader-pack binding metadata to this pipeline.
    pub fn pack_binding(mut self, binding: PackBinding) -> Self {
        self.pack_binding = Some(binding);
        self
    }

    /// The ordered shader-pack program fallback chain for this pipeline: explicit
    /// [`PackBinding::programs`] when non-empty, otherwise
    /// [`PipelineGeometryClass::default_programs`].
    pub fn effective_pack_programs(&self) -> Vec<&str> {
        if let Some(binding) = &self.pack_binding
            && !binding.programs.is_empty()
        {
            return binding.programs.iter().map(String::as_str).collect();
        }
        self.geometry_class.default_programs().to_vec()
    }

    /// The shader-pack pass slot for this pipeline: explicit [`PackBinding::slot`] when set,
    /// otherwise [`PipelineGeometryClass::default_slot`].
    pub fn effective_pack_slot(&self) -> PackPassSlot {
        self.pack_binding
            .as_ref()
            .and_then(|binding| binding.slot)
            .unwrap_or_else(|| self.geometry_class.default_slot())
    }
}

/// What kind of world geometry a [`RenderPipeline`] draws, guiding default shader-pack program
/// fallback chains and pass ordering when a shader pack is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PipelineGeometryClass {
    /// Opaque terrain-like geometry.
    Terrain,
    /// Alpha-tested cutout terrain-like geometry.
    TerrainCutout,
    /// Water-like translucent terrain geometry.
    Water,
    /// General translucent geometry drawn after deferred passes.
    Translucent,
    /// Untextured sky geometry.
    SkyBasic,
    /// Textured sky / celestial geometry.
    SkyTextured,
    /// Cloud geometry.
    Clouds,
    /// Entity-like geometry.
    Entities,
    /// Basic geometry with minimal fallback chain (default).
    #[default]
    Basic,
}

impl PipelineGeometryClass {
    /// Default Iris/OptiFine `gbuffers_*` program fallback chain for this geometry class.
    pub fn default_programs(self) -> &'static [&'static str] {
        match self {
            Self::Terrain => &[
                "gbuffers_terrain",
                "gbuffers_textured_lit",
                "gbuffers_textured",
                "gbuffers_basic",
            ],
            Self::TerrainCutout => &[
                "gbuffers_terrain_cutout",
                "gbuffers_terrain",
                "gbuffers_textured_lit",
                "gbuffers_textured",
                "gbuffers_basic",
            ],
            Self::Water | Self::Translucent => &[
                "gbuffers_water",
                "gbuffers_textured_lit",
                "gbuffers_textured",
                "gbuffers_basic",
            ],
            Self::SkyBasic => &["gbuffers_skybasic", "gbuffers_basic"],
            Self::SkyTextured => &[
                "gbuffers_skytextured",
                "gbuffers_textured",
                "gbuffers_basic",
            ],
            Self::Clouds => &["gbuffers_clouds", "gbuffers_textured", "gbuffers_basic"],
            Self::Entities => &[
                "gbuffers_entities",
                "gbuffers_textured_lit",
                "gbuffers_textured",
                "gbuffers_basic",
            ],
            Self::Basic => &["gbuffers_basic"],
        }
    }

    /// Default shader-pack pass slot for this geometry class.
    pub fn default_slot(self) -> PackPassSlot {
        match self {
            Self::Terrain | Self::TerrainCutout | Self::Clouds | Self::Entities => {
                PackPassSlot::AfterOpaqueGbuffers
            }
            Self::Water | Self::Translucent | Self::Basic => PackPassSlot::AfterTranslucentGbuffers,
            Self::SkyBasic | Self::SkyTextured => PackPassSlot::AfterSky,
        }
    }
}

/// Where in a shader pack's frame a bound mod pipeline runs, ordered in frame execution order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PackPassSlot {
    /// During the pack's shadow pass.
    Shadow,
    /// After the pack's sky passes (`gbuffers_skybasic` / `gbuffers_skytextured`).
    AfterSky,
    /// After opaque gbuffers (terrain, entities, lines, clouds) and before `deferred`.
    AfterOpaqueGbuffers,
    /// After translucent gbuffers (water, late entities) and before `composite`.
    AfterTranslucentGbuffers,
    /// After the pack's weather pass and before `composite`.
    AfterWeather,
}

/// An optional auxiliary depth target exposed to shader-pack programs as a sampler.
/// Multiple pipelines owned by the same mod may share one `id`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct PackDepthTarget {
    /// Logical identifier for sharing this target across pipelines of the same mod.
    pub id: String,
    /// GLSL sampler name exposed to pack programs (e.g. `modAuxDepth`).
    pub sampler: String,
    /// Whether this pipeline writes depth into the auxiliary target.
    pub write_depth: bool,
}

impl PackDepthTarget {
    /// Declare an auxiliary pack-visible depth target.
    pub fn new(id: impl Into<String>, sampler: impl Into<String>, write_depth: bool) -> Self {
        Self {
            id: id.into(),
            sampler: sampler.into(),
            write_depth,
        }
    }
}

/// The GLSL value type of a mod-supplied shader-pack uniform ([`PackUniformDecl`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PackUniformType {
    /// GLSL `float`.
    Float,
    /// GLSL `int` or `bool`.
    Int,
    /// GLSL `vec2`.
    Vec2,
    /// GLSL `vec3`.
    Vec3,
    /// GLSL `vec4`.
    Vec4,
    /// GLSL `mat4`.
    Mat4,
}

/// Declaration of a per-frame shader-pack uniform supplied by a mod via
/// [`crate::WorldDrawContext::set_pack_uniform`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct PackUniformDecl {
    /// GLSL uniform name.
    pub name: String,
    /// Uniform value type.
    pub ty: PackUniformType,
    /// Optional GLSL uniform name automatically populated with the previous frame's value.
    pub previous_name: Option<String>,
}

impl PackUniformDecl {
    /// Declare a per-frame uniform without a previous-frame counterpart.
    pub fn new(name: impl Into<String>, ty: PackUniformType) -> Self {
        Self {
            name: name.into(),
            ty,
            previous_name: None,
        }
    }

    /// Also expose the previous frame's value under `previous_name`.
    pub fn with_previous(mut self, previous_name: impl Into<String>) -> Self {
        self.previous_name = Some(previous_name.into());
        self
    }
}

/// A per-frame uniform value passed to [`crate::WorldDrawContext::set_pack_uniform`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PackUniformValue {
    /// Scalar `float`.
    Float(f32),
    /// Scalar `int` (or `bool` as `0`/`1`).
    Int(i32),
    /// Two-component `vec2`.
    Vec2([f32; 2]),
    /// Three-component `vec3`.
    Vec3([f32; 3]),
    /// Four-component `vec4`.
    Vec4([f32; 4]),
    /// Column-major 4×4 `mat4`.
    Mat4([[f32; 4]; 4]),
}

impl PackUniformValue {
    /// The declared [`PackUniformType`] matching this value.
    pub fn ty(&self) -> PackUniformType {
        match self {
            Self::Float(_) => PackUniformType::Float,
            Self::Int(_) => PackUniformType::Int,
            Self::Vec2(_) => PackUniformType::Vec2,
            Self::Vec3(_) => PackUniformType::Vec3,
            Self::Vec4(_) => PackUniformType::Vec4,
            Self::Mat4(_) => PackUniformType::Mat4,
        }
    }
}

/// Optional GLSL vertex-input declarations and body statements injected when compiling a
/// shader-pack vertex program for a mod pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct PackGlslInput {
    /// GLSL declarations placed at the top of the translated vertex stage.
    pub declarations: String,
    /// GLSL statements placed in the translated vertex stage's `main()`.
    pub vertex_body: String,
}

impl PackGlslInput {
    /// Construct a GLSL vertex-input snippet pair.
    pub fn new(declarations: impl Into<String>, vertex_body: impl Into<String>) -> Self {
        Self {
            declarations: declarations.into(),
            vertex_body: vertex_body.into(),
        }
    }
}

/// Optional declarative shader-pack integration metadata attached to a [`RenderPipeline`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct PackBinding {
    /// Ordered fallback chain of shader-pack program names to try (without extension).
    /// When empty, [`PipelineGeometryClass::default_programs`] is used.
    pub programs: Vec<String>,
    /// Explicit pass slot; when `None`, [`PipelineGeometryClass::default_slot`] is used.
    pub slot: Option<PackPassSlot>,
    /// Preprocessor `#define` pairs `(NAME, VALUE)` injected when compiling the pack.
    pub defines: Vec<(String, String)>,
    /// Optional auxiliary depth target shared across same-mod pipelines and exposed to the pack.
    pub depth_target: Option<PackDepthTarget>,
    /// Per-frame uniforms supplied via [`crate::WorldDrawContext::set_pack_uniform`].
    pub frame_uniforms: Vec<PackUniformDecl>,
    /// Optional GLSL vertex-input declarations and body statements for pack vertex compilation.
    pub glsl_input: Option<PackGlslInput>,
}

impl PackBinding {
    /// Create an empty [`PackBinding`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the explicit pack program fallback chain.
    pub fn programs(mut self, programs: Vec<String>) -> Self {
        self.programs = programs;
        self
    }

    /// Set the explicit pass slot.
    pub fn slot(mut self, slot: PackPassSlot) -> Self {
        self.slot = Some(slot);
        self
    }

    /// Add a preprocessor define `(name, value)`.
    pub fn define(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.defines.push((name.into(), value.into()));
        self
    }

    /// Attach an auxiliary depth target.
    pub fn depth_target(mut self, target: PackDepthTarget) -> Self {
        self.depth_target = Some(target);
        self
    }

    /// Declare a per-frame uniform.
    pub fn uniform(mut self, uniform: PackUniformDecl) -> Self {
        self.frame_uniforms.push(uniform);
        self
    }

    /// Attach GLSL vertex-input snippets.
    pub fn glsl_input(mut self, input: PackGlslInput) -> Self {
        self.glsl_input = Some(input);
        self
    }

    /// Validate all identifiers, defines, program names, and uniform declarations for GLSL
    /// syntax safety.
    pub fn validate_syntax(&self) -> Result<(), String> {
        for program in &self.programs {
            if !is_valid_program_name(program) {
                return Err(format!("invalid pack program name `{program}`"));
            }
        }
        let mut define_names = std::collections::HashSet::new();
        for (name, value) in &self.defines {
            if !is_valid_glsl_ident(name) {
                return Err(format!("invalid pack define name `{name}`"));
            }
            if !define_names.insert(name.as_str()) {
                return Err(format!("duplicate pack define `{name}`"));
            }
            if !is_valid_define_value(value) {
                return Err(format!(
                    "invalid pack define value for `{name}`: must be single-line without comments or directives"
                ));
            }
        }
        if let Some(target) = &self.depth_target {
            if target.id.is_empty() || target.id.chars().any(char::is_whitespace) {
                return Err(format!("invalid pack depth target id `{}`", target.id));
            }
            if !is_valid_glsl_ident(&target.sampler) {
                return Err(format!(
                    "invalid pack depth target sampler `{}`",
                    target.sampler
                ));
            }
        }
        let mut uniform_names = std::collections::HashSet::new();
        for uniform in &self.frame_uniforms {
            if !is_valid_glsl_ident(&uniform.name) {
                return Err(format!("invalid pack uniform name `{}`", uniform.name));
            }
            if !uniform_names.insert(uniform.name.as_str()) {
                return Err(format!("duplicate pack uniform name `{}`", uniform.name));
            }
            if let Some(prev) = &uniform.previous_name {
                if !is_valid_glsl_ident(prev) {
                    return Err(format!("invalid pack previous uniform name `{prev}`"));
                }
                if prev == &uniform.name {
                    return Err(format!(
                        "pack uniform `{}` cannot use the same name for previous_name",
                        uniform.name
                    ));
                }
                if !uniform_names.insert(prev.as_str()) {
                    return Err(format!("duplicate pack uniform name `{prev}`"));
                }
            }
        }
        if let Some(glsl) = &self.glsl_input {
            for (label, text) in [
                ("declarations", &glsl.declarations),
                ("vertex_body", &glsl.vertex_body),
            ] {
                if text.contains('\0') {
                    return Err(format!("pack glsl_input.{label} contains NUL byte"));
                }
                if text.lines().any(|l| l.trim_start().starts_with("#version")) {
                    return Err(format!("pack glsl_input.{label} must not contain #version"));
                }
            }
        }
        Ok(())
    }
}

/// How an active shader pack is currently handling a [`RenderPipelineRef`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PackOverrideState {
    /// No shader pack is active in this view.
    Inactive,
    /// A shader pack is active and the pipeline draws into pack targets using its own shader.
    Fallback,
    /// A shader pack is active and compiled a pack-provided program for this pipeline.
    PackProgram,
}

fn is_valid_glsl_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    if !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return false;
    }
    !name.starts_with("gl_") && !name.contains("__")
}

fn is_valid_define_value(value: &str) -> bool {
    !value.contains('\n')
        && !value.contains('\r')
        && !value.contains('\0')
        && !value.contains("//")
        && !value.contains("/*")
        && !value.contains("*/")
        && !value.contains('#')
}

fn is_valid_program_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("..")
        && !name.starts_with('/')
        && !name.ends_with('/')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/'))
}

/// A texture a pipeline's shader samples ([`RenderPipeline::textured`]): always a rectangle of
/// the atlas the host binds, never a texture of its own. `pipeline_texture(uv)` maps `fract(uv)`
/// into that rectangle and loads one texel by integer coordinates at mip level 0 (nearest, no
/// filtering, so no neighbouring sprite's texel enters): `uv` 0 to 1 spans it once and beyond
/// that it repeats. It returns linear light (the mod render colour rule) with the texel's alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PipelineTexture {
    /// A sprite of the game's block or item atlas, by its texture id: `powah:block/energy_charge`
    /// is `assets/powah/textures/block/energy_charge.png` as the `minecraft:blocks` atlas holds
    /// it, `minecraft:item/diamond` an item sprite. An animated sprite animates. A sprite in
    /// neither atlas refuses the pipeline ([`PipelineTextureError::NoSuchSprite`]). A texture
    /// file of the mod's own, packed into the runtime atlas's slot pool (arismoko/horizon#4438) and drawn the
    /// same way, follows once that pool exists.
    Sprite(Identifier),
}

/// Why a pipeline's texture was refused: the named cause its refusal is logged with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PipelineTextureError {
    /// No sprite of that id in the block or item atlas.
    NoSuchSprite,
    /// No texture file of that id in the mod's assets or a resource pack.
    NoSuchTextureFile,
    /// The id names a file (a `textures/` path or a `.png` name), not a sprite key.
    NotASpriteKey,
    /// A texture file over the pool's cap of 1024 x 1024 pixels.
    OverCap,
    /// A texture file that isn't an image the game can decode.
    Undecodable,
    /// No free atlas slot, or over the mod's image budget.
    NoSlot,
}

impl std::fmt::Display for PipelineTextureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoSuchSprite => "no such sprite in the block or item atlas",
            Self::NoSuchTextureFile => "no such texture file",
            Self::NotASpriteKey => "the id names a file, not a sprite key",
            Self::OverCap => "the texture file is over 1024 x 1024 pixels",
            Self::Undecodable => "the texture file cannot be decoded",
            Self::NoSlot => "no free atlas slot, or over the mod's image budget",
        })
    }
}

impl std::error::Error for PipelineTextureError {}

/// The vertex data a pipeline's draws carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PipelineVertexFormat {
    /// A position, a texture coordinate and a colour: what [`PipelineQuad`] gives.
    PositionTexColor,
}

/// How a pipeline's fragments join the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PipelineBlend {
    /// Laid over the frame by the fragment's alpha, as [`crate::WorldQuad`] is.
    Translucent,
    /// Added to the frame, scaled by the fragment's alpha.
    Additive,
}

/// A registered pipeline as the current resources built it, resolved through
/// [`crate::RenderAssets::render_pipeline`]. Retain it between frames; resolve it again after a
/// successful resource reload.
// no wire: decoding from_parts rejects generation zero (an unpublished pipeline handle).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// exhaustive: private fields; only the engine resolves pipeline handles
pub struct RenderPipelineRef(pub(crate) u64, pub(crate) u32);

impl RenderPipelineRef {
    pub(crate) fn from_parts(generation: u64, slot: u32) -> Result<Self, &'static str> {
        if generation == 0 {
            return Err("unpublished pipeline generation");
        }
        Ok(Self(generation, slot))
    }
}

/// Why a pipeline could not be resolved or drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum RenderPipelineError {
    /// No mod registered a pipeline of this id.
    Unknown,
    /// The pipeline is registered, but the current resources give it no usable shader. The log
    /// names the pipeline and the reason.
    Invalid,
    /// A successful resource reload superseded the handle's generation.
    Stale,
}

/// A two-sided quad drawn by a mod pipeline. Corners run top left, bottom left, bottom right,
/// top right as seen from the front.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct PipelineQuad {
    /// Four world-space corners in blocks, before camera subtraction.
    pub corners: [[f64; 3]; 4],
    /// Each corner's texture coordinate, handed to the shader as given.
    pub uv: [[f32; 2]; 4],
    /// Packed 0xAARRGGBB colour in vanilla's space; the shader reads it as linear light.
    pub color: u32,
}
impl PipelineQuad {
    /// Describe a quad; the draw context validates it when submitting the batch.
    pub fn new(corners: [[f64; 3]; 4], uv: [[f32; 2]; 4], color: u32) -> Self {
        Self { corners, uv, color }
    }
    /// A quad whose texture coordinates span 0 to 1: (0, 0) at the top left corner and (1, 1)
    /// at the bottom right.
    pub fn spanning(corners: [[f64; 3]; 4], color: u32) -> Self {
        Self::new(
            corners,
            [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
            color,
        )
    }
}

/// Why a whole pipeline batch was refused; nothing from that batch was appended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PipelineDrawError {
    /// The handle is stale, or names no usable pipeline.
    Pipeline(RenderPipelineError),
    /// A coordinate is not finite, or a camera-relative coordinate overflows f32.
    NonFinite,
    /// The batch would exceed this view's quad capacity, which pipeline quads share with
    /// [`crate::WorldDrawContext::quads`].
    CapacityExceeded,
}

/// What `owner` added to `pipelines` in `register_render_pipelines`, checked as it returns: a
/// pipeline outside the mod's namespaces or whose id an earlier registration took is logged
/// with the mod and dropped.
pub(crate) fn validate_render_pipelines(
    owner: &str,
    previous: &[RenderPipeline],
    pipelines: &mut Vec<RenderPipeline>,
) {
    validate_in(owner, previous, pipelines, &|namespace| {
        crate::parts::owns_namespace(owner, namespace)
    });
}

fn validate_in(
    owner: &str,
    previous: &[RenderPipeline],
    pipelines: &mut Vec<RenderPipeline>,
    owns: &dyn Fn(&str) -> bool,
) {
    let added = pipelines.split_off(previous.len().min(pipelines.len()));
    for mut pipeline in added {
        let refusal = if !owns(pipeline.id.namespace()) {
            Some("its id is outside the mod's namespaces")
        } else if pipelines.iter().any(|kept| kept.id == pipeline.id) {
            Some("an earlier registration has that id")
        } else {
            None
        };
        match refusal {
            Some(reason) => log::warn!(
                "register_render_pipelines: mod {owner}: pipeline {} refused: {reason}",
                pipeline.id
            ),
            None => {
                pipeline.owner = owner.to_owned();
                pipelines.push(pipeline);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipeline(id: &str) -> RenderPipeline {
        let id = Identifier::parse(id).unwrap();
        RenderPipeline::new(
            id.clone(),
            id,
            PipelineBlend::Translucent,
            WorldDepth::Tested,
        )
    }
    fn ids(pipelines: &[RenderPipeline]) -> Vec<String> {
        pipelines.iter().map(|p| p.id.to_string()).collect()
    }

    #[test]
    fn a_mod_keeps_only_new_pipelines_in_its_own_namespace() {
        let previous = vec![pipeline("other:glow")];
        let mut pipelines = previous.clone();
        pipelines.extend([
            pipeline("mine:glow"),
            pipeline("other:beam"),
            pipeline("mine:glow"),
            pipeline("mine:beam"),
        ]);
        validate_in("owning_mod", &previous, &mut pipelines, &|namespace| {
            namespace == "mine"
        });
        assert_eq!(ids(&pipelines), ["other:glow", "mine:glow", "mine:beam"]);
        assert_eq!(pipelines[1].owner(), "owning_mod");
    }

    #[test]
    fn a_mod_cannot_take_an_id_registered_before_it() {
        let previous = vec![pipeline("shared:glow")];
        let mut pipelines = previous.clone();
        pipelines.push(pipeline("shared:glow"));
        validate_in("late", &previous, &mut pipelines, &|_| true);
        assert_eq!(pipelines, previous);
    }

    #[test]
    fn a_mod_can_register_more_than_vanillas_pipeline_count() {
        let mut pipelines: Vec<_> = (0..131).map(|i| pipeline(&format!("mine:p{i}"))).collect();
        validate_in("mine", &[], &mut pipelines, &|_| true);
        assert_eq!(pipelines.len(), 131);
        assert_eq!(pipelines.last().unwrap().id.to_string(), "mine:p130");

        let previous = pipelines.clone();
        pipelines.push(pipeline("next:glow"));
        validate_in("next", &previous, &mut pipelines, &|_| true);
        assert_eq!(pipelines.len(), 132);
    }

    #[test]
    fn geometry_class_defaults_and_pack_binding_overrides() {
        let base = pipeline("mine:terrain").geometry_class(PipelineGeometryClass::Terrain);
        assert_eq!(
            base.effective_pack_programs(),
            vec![
                "gbuffers_terrain",
                "gbuffers_textured_lit",
                "gbuffers_textured",
                "gbuffers_basic"
            ]
        );
        assert_eq!(
            base.effective_pack_slot(),
            PackPassSlot::AfterOpaqueGbuffers
        );

        let bound = base.pack_binding(
            PackBinding::new()
                .programs(vec!["gbuffers_custom".into(), "gbuffers_terrain".into()])
                .slot(PackPassSlot::AfterWeather),
        );
        assert_eq!(
            bound.effective_pack_programs(),
            vec!["gbuffers_custom", "gbuffers_terrain"]
        );
        assert_eq!(bound.effective_pack_slot(), PackPassSlot::AfterWeather);
        assert!(PackPassSlot::Shadow < PackPassSlot::AfterSky);
        assert!(PackPassSlot::AfterOpaqueGbuffers < PackPassSlot::AfterTranslucentGbuffers);
    }

    #[test]
    fn pack_binding_syntax_validation_rejects_unsafe_inputs() {
        let valid = PackBinding::new()
            .programs(vec!["gbuffers_mod_water".into()])
            .define("MOD_FEATURE", "1")
            .depth_target(PackDepthTarget::new("mod_aux", "modAuxDepth", true))
            .uniform(
                PackUniformDecl::new("modTime", PackUniformType::Float)
                    .with_previous("prevModTime"),
            )
            .glsl_input(PackGlslInput::new(
                "vec4 custom_v;",
                "custom_v = vec4(1.0);",
            ));
        assert!(valid.validate_syntax().is_ok());

        assert!(
            PackBinding::new()
                .programs(vec!["../escape".into()])
                .validate_syntax()
                .is_err()
        );
        assert!(
            PackBinding::new()
                .define("gl_Reserved", "1")
                .validate_syntax()
                .is_err()
        );
        assert!(
            PackBinding::new()
                .define("OK", "1\n#define BAD")
                .validate_syntax()
                .is_err()
        );
        assert!(
            PackBinding::new()
                .define("OK", "1 // comment")
                .validate_syntax()
                .is_err()
        );
        assert!(
            PackBinding::new()
                .depth_target(PackDepthTarget::new("bad id", "okSampler", true))
                .validate_syntax()
                .is_err()
        );
        assert!(
            PackBinding::new()
                .uniform(PackUniformDecl::new("u", PackUniformType::Float).with_previous("u"))
                .validate_syntax()
                .is_err()
        );
        assert!(
            PackBinding::new()
                .glsl_input(PackGlslInput::new("#version 450\n", ""))
                .validate_syntax()
                .is_err()
        );
        assert_eq!(
            PackUniformValue::Vec3([1.0, 2.0, 3.0]).ty(),
            PackUniformType::Vec3
        );
    }
}
