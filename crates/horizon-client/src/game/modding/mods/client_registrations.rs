// Included in modding/mods/mod.rs to preserve its existing module scope.

#[derive(Clone)]
struct NativeDeclared {
    errors: Vec<String>,
    blocks: Vec<horizon_mod_package::content::Block>,
    items: Vec<horizon_mod_package::content::Item>,
    types: Vec<horizon_mod_package::content::BlockEntityType>,
    fluids: Vec<horizon_mod_package::content::FluidLook>,
    /// Vanilla block shapes from code, each with the mod that declared it.
    vanilla_shapes: Vec<(
        &'static str,
        horizon_mod_package::content::VanillaBlockShapes,
    )>,
}

/// The same native declarations serve startup and every pack reload.
fn native_declared() -> std::borrow::Cow<'static, NativeDeclared> {
    let collect = || {
        let (mut blocks, mut items) = (Vec::new(), Vec::new());
        let context = RegistrationContext::new();
        Game::native_blocks(&context, &mut blocks);
        Game::native_items(&context, &mut items);
        let mut shapes = Vec::new();
        Game::native_vanilla_block_shapes(&context, &mut shapes);
        let mut errors = mod_api::__private::take_declaration_refusals(&context);
        let types = super::api_values::block_entity_declarations();
        use super::api_values::TryIntoEngine;
        let mut blocks: Vec<horizon_mod_package::content::Block> = blocks
            .iter()
            .filter_map(|v| {
                v.try_into_engine(&())
                    .map_err(|e| {
                        errors.push(format!(
                            "native blocks and items of {}: {e}",
                            v.id.split(':').next().unwrap_or("")
                        ))
                    })
                    .ok()
            })
            .collect();
        let items: Vec<horizon_mod_package::content::Item> = items
            .iter()
            .filter_map(|v| {
                v.try_into_engine(&())
                    .map_err(|e| {
                        errors.push(format!(
                            "native blocks and items of {}: {e}",
                            v.id.split(':').next().unwrap_or("")
                        ))
                    })
                    .ok()
            })
            .collect();
        let vanilla_shapes = shapes
            .iter()
            .filter_map(|answered| {
                answered
                    .answer
                    .try_into_engine(&())
                    .map(|shapes| (answered.mod_id, shapes))
                    .map_err(|e| {
                        errors.push(format!("vanilla block shapes of {}: {e}", answered.mod_id))
                    })
                    .ok()
            })
            .collect();
        let fluids: Vec<_> = mod_api::__private::declared_world_fluids()
            .iter()
            .map(|draft| draft.try_into_engine(&()).unwrap())
            .collect();
        blocks.extend(fluids.iter().filter_map(|f| f.world_block()));
        NativeDeclared {
            errors,
            blocks,
            items,
            types,
            fluids,
            vanilla_shapes,
        }
    };
    // Production freezes one loaded mod set for startup and reload. Tests replace
    // that set in thread-local scopes, so a process-wide snapshot would retain
    // whichever fixture reached content loading first, even on another thread.
    #[cfg(not(test))]
    {
        static DECLARED: std::sync::OnceLock<NativeDeclared> = std::sync::OnceLock::new();
        std::borrow::Cow::Borrowed(DECLARED.get_or_init(collect))
    }
    #[cfg(test)]
    {
        std::borrow::Cow::Owned(collect())
    }
}
/// The native mods' standalone models (`native_standalone_models`), set once
/// before the resources first load.
pub(super) fn register_standalone_models(role: ExecutionRole) {
    if let Some(names) = collect_standalone_models(role) {
        horizon_client::models::register_standalone(names);
    }
    register_fluid_models(role);
}

/// Recollect before each resource bake, retaining registration-phase attribution.
pub(super) fn register_fluid_models(role: ExecutionRole) {
    if let Some(models) = collect_fluid_models(role) {
        horizon_client::fluid_models::register(models);
    }
}

fn collect_fluid_models(
    role: ExecutionRole,
) -> Option<Vec<horizon_mod_package::content::FluidModel>> {
    if !role.is_client() {
        return None;
    }
    let mut models = Vec::new();
    Game::native_register_fluid_models(&RegistrationContext::new(), &mut models);
    Some(
        models
            .into_iter()
            .map(|model| horizon_mod_package::content::FluidModel {
                fluid: model.fluid,
                still: model.still,
                flowing: model.flowing,
                overlay: model.overlay,
                tint: model.tint,
            })
            .collect(),
    )
}

pub(super) fn collect_key_mappings<'declared>(
    role: ExecutionRole,
    declared: &'declared [(&'static str, mod_api::KeyRegistration)],
) -> &'declared [(&'static str, mod_api::KeyRegistration)] {
    if role.is_client() { declared } else { &[] }
}

/// The native mods' entity model layers (`native_register_layer_definitions`), kept
/// once at start for `bake_layer`, then their skull types (`native_create_skull_models`), baked
/// once from those layers (or vanilla's under `vanilla_root`), so `minecraft:head` item models may
/// name their kinds.
pub(super) fn register_layer_definitions(role: ExecutionRole, vanilla_root: &std::path::Path) {
    if !role.is_client() {
        return;
    }
    let mut layers = Vec::new();
    Game::native_register_layer_definitions(&RegistrationContext::new(), &mut layers);
    horizon_client::mobs::model_layers::register(layers);
    let mut models = Vec::new();
    Game::native_create_skull_models(&RegistrationContext::new(), &mut models);
    horizon_client::skull_models::register(models, vanilla_root);
}
/// The native mods' F3 debug entries (`native_register_debug_entries`), kept once at start.
pub(super) fn register_debug_entries(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut entries = Vec::new();
    Game::native_register_debug_entries(&RegistrationContext::new(), &mut entries);
    horizon_client::debug_entries::register(entries);
}
/// The native mods' map decoration types (`native_map_decoration_types`), frozen once at start on
/// every side.
pub(super) fn register_map_decoration_types() {
    let mut types = Vec::new();
    Game::native_map_decoration_types(&RegistrationContext::new(), &mut types);
    horizon_client::map_decoration_types::register(types, Game::is_vanilla_decoration_sprite);
}
/// The native mods' HUD layers (`native_register_gui_layers`) and elements
/// (`native_register_hud_elements`), placed among vanilla's once at start.
pub(super) fn register_gui_layers(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut layers = Vec::new();
    Game::native_register_gui_layers(&RegistrationContext::new(), &mut layers);
    let mut elements = Vec::new();
    Game::native_register_hud_elements(&RegistrationContext::new(), &mut elements);
    horizon_client::gui_layers::register(layers, elements);
}
/// The native mods' debug renderers now (`native_register_debug_renderers`), asked at each
/// refresh of the list (`Game::refresh_debug_renderers`).
pub(super) fn debug_renderers(role: ExecutionRole) -> Vec<mod_api::DebugRenderer> {
    let mut renderers = Vec::new();
    if role.is_client() {
        Game::native_register_debug_renderers(&RegistrationContext::new(), &mut renderers);
    }
    renderers
}
/// The native mods' numeric item model properties
/// (`native_register_range_select_item_model_property`), kept once at start, before
/// resources load, so `range_dispatch` models on them read the mod's number.
pub(super) fn register_range_select_item_model_properties(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut properties = Vec::new();
    Game::native_register_range_select_item_model_property(
        &RegistrationContext::new(),
        &mut properties,
    );
    horizon_assets::item_model::register_range_properties(properties);
}
/// The native mods' categorical item model properties
/// (`native_register_select_item_model_property`), kept once at start, before resources
/// load, so `select` models on them read the mod's value.
pub(super) fn register_select_item_model_properties(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut properties = Vec::new();
    Game::native_register_select_item_model_property(&RegistrationContext::new(), &mut properties);
    horizon_assets::item_model::register_select_properties(properties);
}
/// The types native mods register for resource definitions, kept once at start, before
/// resources load: item tint sources (`native_register_item_tint_sources`), so `tints` entries on
/// them read the mod's colour; atlas sprite sources (`native_register_sprite_sources`), so atlas
/// definitions' entries on them list the mod's sprites; model loaders
/// (`native_register_model_loaders`), so models naming one get the mod's quads; item model node
/// types (`native_register_item_models`), so item definitions' nodes of them draw what the mod
/// answers; and animation targets and interpolations (`native_register_json_animation_types`), so
/// animation files may name them.
/// Block-state
/// definition types (`native_register_block_state_models`), so blockstate files naming one get
/// the models the mod picks; and special item model renderers
/// (`native_register_special_model_renderer`), so special models of their types draw what the
/// mod answers.
pub(super) fn register_resource_sources(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut sources = Vec::new();
    Game::native_register_item_tint_sources(&RegistrationContext::new(), &mut sources);
    horizon_assets::item_model::register_tint_sources(sources);
    let mut sources = Vec::new();
    Game::native_register_sprite_sources(&RegistrationContext::new(), &mut sources);
    horizon_client_render::mod_sprite_sources::register(sources);
    let mut loaders = Vec::new();
    Game::native_register_model_loaders(&RegistrationContext::new(), &mut loaders);
    horizon_client_render::mod_model_loaders::register(loaders);
    let mut models = Vec::new();
    Game::native_register_item_models(&RegistrationContext::new(), &mut models);
    horizon_assets::item_model::register_item_models(models);
    let mut types = Vec::new();
    Game::native_register_json_animation_types(&RegistrationContext::new(), &mut types);
    horizon_client_render::mod_animations::register(types);
    let mut definitions = Vec::new();
    Game::native_register_block_state_models(&RegistrationContext::new(), &mut definitions);
    horizon_client_render::mod_block_state_models::register(definitions);
    register_special_model_renderers();
}
/// The native mods' special item model renderers (`native_register_special_model_renderer`),
/// kept once at start, before resources load: their types are what a `minecraft:special` model
/// may name besides vanilla's, or in place of one. A later registration of a type replaces the
/// earlier one, and the log names both mods.
fn register_special_model_renderers() {
    let mut registry = mod_api::SpecialModelRendererRegistry::default();
    Game::native_register_special_model_renderer(&RegistrationContext::new(), &mut registry);
    for (kind, owner) in registry.initial_owners() {
        if horizon_assets::item_model::SpecialModel::is_builtin_type(kind) {
            log::warn!(
                "Horizon: special model type {kind} registered by the game is replaced by {}'s registration",
                owner.unwrap_or("the game")
            );
        }
    }
    let (mut renderers, replaced) = registry.into_renderers_with_context();
    for replaced in replaced {
        let name = |id: Option<&str>| id.unwrap_or("the game").to_owned();
        log::warn!(
            "Horizon: special model type {} registered by {} is replaced by {}'s registration",
            replaced.kind,
            name(replaced.earlier),
            name(replaced.later)
        );
    }
    // In slot order: the types' models resolve to these slots as they decode.
    let kept = horizon_assets::item_model::register_special_model_types(
        renderers.keys().cloned().collect(),
    );
    super::native_special_renderers::register_with_context(
        kept.into_iter()
            .filter_map(|kind| {
                renderers
                    .remove(&kind)
                    .map(|(context, renderer)| (kind, context, renderer))
            })
            .collect(),
    );
}
/// The client presentation registrations, kept once at start, before resources load: the
/// dimension transition screens, the entity spectator shaders, the render pipelines and the entity
/// renderers.
pub(super) fn register_client_presentations(role: ExecutionRole) {
    register_preset_editors(role);
    register_dimension_transition_screens(role);
    register_entity_spectator_shaders(role);
    register_render_pipelines(role);
    register_entity_render_state_modifiers(role);
    register_entity_renderers(role);
    register_world_warp(role);
}

/// Install a mod's world warp once at start, before the first renderer builds the world shaders
/// with it (`gfx::world_warp::install`). A shape the renderer refuses is logged and the world is
/// drawn flat.
fn register_world_warp(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let Some(shape) = Game::world_warp_shape() else {
        return;
    };
    if let Err(error) = horizon_client::gfx::world_warp::install(shape) {
        log::error!("Horizon: the world warp a mod supplies is not installed: {error}");
    }
}

/// Resolve client dimension-transition registrations once, before the first level opens.
fn register_dimension_transition_screens(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut screens = Vec::new();
    Game::native_register_dimension_transition_screen(&RegistrationContext::new(), &mut screens);
    horizon_client_render::dimension_transition::register(screens);
}

/// Resolve client spectator post-effect registrations once, before the first level opens.
pub(super) fn register_entity_spectator_shaders(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut shaders = Vec::new();
    Game::native_register_entity_spectator_shaders(&RegistrationContext::new(), &mut shaders);
    horizon_client_render::spectator_shaders::register(shaders);
}

pub(super) fn register_preset_editors(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut editors = Vec::new();
    Game::native_register_preset_editors(&RegistrationContext::new(), &mut editors);
    horizon_client::title::preset_editors::register(editors);
}

/// Keep the mods' render pipeline registrations once at startup, before resources load: every
/// load builds them from its own shader files.
pub(super) fn register_render_pipelines(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut pipelines = Vec::new();
    Game::native_register_render_pipelines(&RegistrationContext::new(), &mut pipelines);
    horizon_client_render::mod_pipelines::register(pipelines);
}

/// The native mods' meshing registrations, kept once at start, before resources load: colour
/// resolvers, then the block tint sources that read them, then section geometry renderers and
/// face sprite pickers.
pub(super) fn register_meshing(role: ExecutionRole) {
    register_color_resolvers(role);
    register_block_tint_sources(role);
    add_section_geometry(role);
    register_face_sprite_pickers(role);
    register_skin_processors(role);
}

/// The native mods' colour resolvers (`native_register_color_resolvers`), kept once at start,
/// before the block tint sources that read them and before resources load.
fn register_color_resolvers(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut registry = mod_api::ColorResolverRegistry::default();
    Game::native_register_color_resolvers(&RegistrationContext::new(), &mut registry);
    horizon_client::mesher::register_color_resolvers(registry.into_resolvers());
}

/// The native mods' block tint sources (`native_register_block_tint_sources`), kept once at
/// start, before resources load; every resource load applies them to its mesh tables.
fn register_block_tint_sources(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut registry = mod_api::BlockTintRegistry::default();
    Game::native_register_block_tint_sources(&RegistrationContext::new(), &mut registry);
    horizon_client::mesher::register_block_tint_sources(registry.into_layers());
}
/// The native mods' section geometry renderers (`native_add_section_geometry`), kept once at
/// start, before resources load; every mesh of a section asks them to add their quads.
fn add_section_geometry(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut registry = mod_api::SectionGeometryRegistry::default();
    Game::native_add_section_geometry(&RegistrationContext::new(), &mut registry);
    horizon_client::mesher::register_section_geometry(registry.into_renderers());
}
/// The native mods' face sprite pickers (`native_register_face_sprite_pickers`), kept once at
/// start, before resources load; every resource load puts their sprites in the block atlas and
/// every mesh of a section asks them for their blocks' faces.
fn register_face_sprite_pickers(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut registry = mod_api::FaceSpritePickerRegistry::default();
    Game::native_register_face_sprite_pickers(&RegistrationContext::new(), &mut registry);
    horizon_client::mesher::register_face_sprite_pickers(registry.into_registrations());
}
/// The native mods' entity render-state modifiers, kept once at start, before resources load.
fn register_entity_render_state_modifiers(role: ExecutionRole) {
    if role.is_client() {
        super::native_entity_render_state_modifiers::register_from_mods();
    }
}
/// The native mods' skin processors (`native_register_skin_processors`), kept once at start, before
/// resources load; every skin the game refuses is offered to them.
fn register_skin_processors(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut registry = mod_api::SkinProcessorRegistry::default();
    Game::native_register_skin_processors(&RegistrationContext::new(), &mut registry);
    horizon_client::skins::register_skin_processors(registry.into_processors());
}
/// The native mods' entity renderers (`native_register_entity_renderers`), kept once at start,
/// before resources load; every resource load resolves each type's renderer.
pub(super) fn register_entity_renderers(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut registry = mod_api::EntityRendererRegistry::default();
    Game::native_register_entity_renderers(&RegistrationContext::new(), &mut registry);
    super::native_entity_renderers::register(registry.into_renderers());
}
/// The native mods' particle providers (`native_register_particle_providers`) and render groups
/// (`native_register_particle_groups`), kept once at start, before resources load; every particle
/// sprite-set load resolves each type's provider and group.
pub(super) fn register_particles(role: ExecutionRole) {
    if !role.is_client() {
        return;
    }
    let mut registry = mod_api::ParticleProviderRegistry::default();
    Game::native_register_particle_providers(&RegistrationContext::new(), &mut registry);
    horizon_client::particles::register_particle_providers(registry.into_providers());
    let mut groups = Vec::new();
    Game::native_register_particle_groups(&RegistrationContext::new(), &mut groups);
    horizon_client::particles::register_particle_groups(groups);
}
