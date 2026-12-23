//! Mod HUD layers in a real game: where `register_gui_layers` puts them among vanilla's layers
//! as the HUD pass draws, and another mod hiding one as it hides a vanilla layer.
use super::{
    execution_role::ExecutionRole,
    mods,
    native_entity_refs::tests::{run_fresh_cases, with_client_game},
};
use horizon_client::hud::HudBatch;
use mod_api::{
    ClientHost, Flow, GuiLayer, GuiLayerDrawEvent, GuiLayerPlacement, GuiLayerPostEvent,
    GuiLayerPreEvent, Hooks, HudElement, ModEntry, RegisterGuiLayersEvent,
    RegisterHudElementsEvent,
};
use std::sync::Mutex;

/// What the HUD pass did, in order: `pre <id>`, `draw <id>`, `post <id>`, and `vanilla <id>`
/// for a vanilla layer's own drawing.
static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn log(entry: String) {
    LOG.lock().unwrap().push(entry);
}

/// Registers its layers around the hotbar and above everything, and draws them.
struct Compass;
#[mod_api::__subscriptions]
impl Hooks for Compass {
    fn register_gui_layers(
        &self,
        _: &mod_api::RegistrationContext,
        event: &mut RegisterGuiLayersEvent<'_>,
    ) {
        use GuiLayerPlacement::*;
        for (id, placement) in [
            (
                "compass:under_crosshair",
                Below("minecraft:crosshair".into()),
            ),
            ("compass:bar", Above("minecraft:hotbar".into())),
            ("compass:top", AboveAll),
        ] {
            event.layers.push(GuiLayer {
                id: id.into(),
                placement,
            });
        }
    }
    fn register_hud_elements(
        &self,
        _: &mod_api::RegistrationContext,
        event: &mut RegisterHudElementsEvent<'_>,
    ) {
        use GuiLayerPlacement::*;
        for (id, placement, parent) in [
            (
                "compass:badge",
                Above("compass:bar".into()),
                "compass:bar",
            ),
            (
                "compass:badge_child",
                Above("compass:badge".into()),
                "compass:badge",
            ),
            (
                "compass:early",
                Below("minecraft:crosshair".into()),
                "compass:bar",
            ),
            (
                "compass:hotbar_child",
                Below("minecraft:crosshair".into()),
                "minecraft:hotbar",
            ),
            (
                "compass:effects_child",
                Below("minecraft:hotbar".into()),
                "minecraft:effects",
            ),
            (
                "compass:orphan_badge",
                Above("minecraft:hotbar".into()),
                "minecraft:vehicle_health",
            ),
            ("compass:root", AboveAll, "compass:top"),
            (
                "compass:mid",
                Below("compass:root".into()),
                "compass:root",
            ),
            (
                "compass:leaf",
                Below("compass:mid".into()),
                "compass:mid",
            ),
        ] {
            event.elements.push(HudElement {
                id: id.into(),
                placement,
                parent: parent.into(),
            });
        }
    }
    fn gui_layer_pre(&self, _: &dyn ClientHost, event: &mut GuiLayerPreEvent<'_>) -> Flow {
        log(format!("pre {}", event.layer));
        Flow::Continue
    }
    fn gui_layer_draw(&self, _: &dyn ClientHost, event: &mut GuiLayerDrawEvent<'_>) {
        if event.layer.starts_with("compass:") {
            log(format!("draw {}", event.layer));
        }
    }
    fn gui_layer_post(&self, _: &dyn ClientHost, event: &mut GuiLayerPostEvent<'_>) {
        log(format!("post {}", event.layer));
    }
}

/// Hides the compass's bar, as it would hide a vanilla layer.
struct Hider;
#[mod_api::__subscriptions]
impl Hooks for Hider {
    fn gui_layer_pre(&self, _: &dyn ClientHost, event: &mut GuiLayerPreEvent<'_>) -> Flow {
        if event.layer == "compass:bar"
            || event.layer == "compass:root"
            || event.layer == "minecraft:effects"
        {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

/// One vanilla layer through `gui_layer`, as the HUD pass draws it.
fn vanilla(game: &mut super::Game<'_>, batch: &mut HudBatch, id: &'static str) {
    game.gui_layer(id, batch, |_, _| log(format!("vanilla {id}")));
}

fn take() -> Vec<String> {
    std::mem::take(&mut *LOG.lock().unwrap())
}

#[test]
#[ignore = "daily"]
fn mod_layers_draw_in_their_place_and_hide_like_vanilla_layers() {
    // The layer order is kept once per process.
    if run_fresh_cases(
        "game::gui_layer_tests::mod_layers_draw_in_their_place_and_hide_like_vanilla_layers",
        "HORIZON_GUI_LAYER_FIXTURE",
        &["run"],
    ) {
        return;
    }
    with_client_game(|game| {
        mod_platform::__private::install(
            vec![
                ModEntry::new("compass", Box::new(Compass)),
                ModEntry::new("hider", Box::new(Hider)),
            ]
            .into(),
        );
        mods::register_gui_layers(ExecutionRole::Client);
        let mut batch = HudBatch::new([320, 240], game.settings.gui_scale_inputs());

        // One visibility rule: an element draws only when every ancestor drew and was not
        // canceled. The crosshair is not drawn, so `compass:under_crosshair` still draws, and
        // it draws before the hotbar. `compass:hotbar_child` is placed before vanilla
        // `minecraft:hotbar` and is only asked after the hotbar resolves visible. `bar` posts
        // pre at its own place after the hotbar and is canceled there, so `early`, `badge` and
        // `badge_child` are never asked. `minecraft:effects` is canceled, so `effects_child`
        // placed before it is never asked and there is no vanilla effects line.
        // `orphan_badge` is never asked because `minecraft:vehicle_health` never drew. `root` is
        // canceled, so `leaf` and `mid` are never asked.
        game.begin_hud_layers(true, &mut batch);
        vanilla(game, &mut batch, "minecraft:hotbar");
        vanilla(game, &mut batch, "minecraft:effects");
        vanilla(game, &mut batch, "minecraft:chat");
        game.draw_mod_gui_layers(None, &mut batch);
        assert_eq!(
            take(),
            [
                "pre compass:under_crosshair",
                "draw compass:under_crosshair",
                "post compass:under_crosshair",
                "pre minecraft:hotbar",
                "vanilla minecraft:hotbar",
                "post minecraft:hotbar",
                "pre compass:hotbar_child",
                "draw compass:hotbar_child",
                "post compass:hotbar_child",
                "pre compass:bar",
                "post compass:bar",
                "pre minecraft:effects",
                "post minecraft:effects",
                "pre minecraft:chat",
                "vanilla minecraft:chat",
                "post minecraft:chat",
                "pre compass:top",
                "draw compass:top",
                "post compass:top",
                "pre compass:root",
                "post compass:root",
            ]
        );

        // With the HUD hidden (F1), vanilla's sleep overlay still draws, and no mod layer.
        game.begin_hud_layers(false, &mut batch);
        vanilla(game, &mut batch, "minecraft:sleep_overlay");
        game.draw_mod_gui_layers(None, &mut batch);
        assert_eq!(
            take(),
            [
                "pre minecraft:sleep_overlay",
                "vanilla minecraft:sleep_overlay",
                "post minecraft:sleep_overlay",
            ]
        );
    });
}
