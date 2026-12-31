// Native mod `BlockEntityDrawContext` drawing callbacks and model-part helpers.

/// Helpers for drawing mod block entities, kept as stable as the hook points: the
/// methods of `BlockEntityDrawContext`.
// Native mods use these; nothing in Horizon does.
#[allow(dead_code)]
impl Game<'_> {
    /// `PoseStack.pushPose`: `pop` comes back to the pose as it is now.
    pub(super) fn native_draw_push(&self, draw: &mut BlockEntityDraw) {
        draw.push();
    }
    /// `PoseStack.popPose`; the block's own pose is never popped.
    pub(super) fn native_draw_pop(&self, draw: &mut BlockEntityDraw) {
        draw.pop();
    }
    /// Moves what is drawn next by `by`, in blocks.
    pub(super) fn native_draw_translate(&self, draw: &mut BlockEntityDraw, by: [f32; 3]) {
        draw.translate(by);
    }
    /// Turns what is drawn next by `degrees` about `axis` (counterclockwise
    /// seen from the axis' positive end, as `Axis.rotationDegrees`) through
    /// `pivot`, in blocks from the pose's origin: `[0.5; 3]` is the block's centre.
    pub(super) fn native_draw_rotate_about(
        &self,
        draw: &mut BlockEntityDraw,
        axis: [f32; 3],
        degrees: f32,
        pivot: [f32; 3],
    ) {
        draw.rotate_about(axis, degrees, pivot);
    }
    /// Scales what is drawn next by `by` about the pose's origin.
    pub(super) fn native_draw_scale(&self, draw: &mut BlockEntityDraw, by: [f32; 3]) {
        draw.scale(by);
    }
    /// What is drawn next turns by itself on the animation clock (`BlockEntityDraw::spin`).
    pub(super) fn native_draw_spin(
        &self,
        draw: &mut BlockEntityDraw,
        axis: [f32; 3],
        pivot: [f32; 3],
        degrees_per_tick: f32,
        phase: f32,
    ) {
        draw.spin(axis, pivot, degrees_per_tick, phase);
    }
    /// What is drawn next stands still again, after `spin`.
    pub(super) fn native_draw_still(&self, draw: &mut BlockEntityDraw) {
        draw.still();
    }
    /// Keeps what this call drew, with neither `native_block_entity_submit` nor
    /// `native_block_entity_render_bounding_box` called until its dimension, state, block entity,
    /// light, font glyph cache, or resource packs/renderer atlas change, the world is left, or it
    /// goes undrawn for `KEPT_FOR` (100) game ticks (or game time jumps backwards) and is swept.
    /// Parts marked with `spin` keep turning on the animation clock; other geometry stays as
    /// submitted. Do not bake frame-dependent values into kept vertices: item glint and
    /// time-dependent item models stop where they were; neighboring blocks do not invalidate it.
    pub(super) fn native_draw_keep(&self, draw: &mut BlockEntityDraw) {
        draw.keep();
    }
    /// The frame's partial tick, 0 to 1 (`BlockEntityRenderState`).
    pub(super) fn native_draw_partial(&self, draw: &BlockEntityDraw) -> f32 {
        draw.partial
    }
    /// The pose of the entity being drawn, if any (`BlockEntityDraw::with_entity_transform`).
    pub(super) fn native_draw_entity_transform(
        &self,
        draw: &BlockEntityDraw,
    ) -> Option<mod_api::EntityTransform> {
        draw.entity_transform
    }
    /// The level's game time, for animations.
    pub(super) fn native_draw_game_time(&self, draw: &BlockEntityDraw) -> i64 {
        draw.game_time
    }
    /// The frame on this client's animation clock, in ticks with the partial tick
    /// (`Game::animation_time`): what turns `spin` parts.
    pub(super) fn native_draw_animation_time(&self, draw: &BlockEntityDraw) -> f64 {
        draw.animation
    }
    /// The light the helpers draw with: the block's own
    /// (`LevelRenderer.getLightCoords`), 16 times sky light in bits 0..8 and
    /// 16 times block light in bits 8..16.
    pub(super) fn native_draw_light(&self, draw: &BlockEntityDraw) -> u32 {
        draw.light
    }
    /// Lights what is drawn next with `light` (as `native_draw_light` reads it).
    pub(super) fn native_draw_set_light(&self, draw: &mut BlockEntityDraw, light: u32) {
        draw.light = light;
    }
    /// What is drawn next shows the enchanted armour glint, as an enchanted piece of armour does
    /// (`RenderTypes.armorCutoutNoCullGlint`: `enchanted_glint_armor` scrolling over the quads'
    /// own texture coordinates), until `native_draw_set_glint(false)`: quads, boxes, blocks,
    /// models and model parts, not items (an item's own foil), text, terrain models or fluids.
    pub(super) fn native_draw_set_glint(&self, draw: &mut BlockEntityDraw, glint: bool) {
        draw.glint = glint;
    }
    /// `RenderTypes.text`: what is drawn next is lit by its light and tint alone, as text is, with
    /// no shading by the way it faces, until `native_draw_set_shade(true)`: quads, boxes, blocks,
    /// models and model parts. Text and fluid boxes are never shaded by direction, terrain models
    /// have their own option and items their own lighting.
    pub(super) fn native_draw_shade_hand(
        &self,
        draw: &mut BlockEntityDraw,
        pipeline: mod_api::RenderPipelineRef,
    ) -> Result<(), mod_api::RenderPipelineError> {
        if !draw.hand {
            return Err(mod_api::RenderPipelineError::Invalid);
        }
        draw.hand_shade = Some(self.hand_pipeline_slot(pipeline)?);
        Ok(())
    }

    pub(super) fn native_draw_set_shade(&self, draw: &mut BlockEntityDraw, shade: bool) {
        draw.shade = shade;
    }
    /// What is drawn next is full bright with no directional shading while `on`, until
    /// `native_draw_unlit(false)` or the end of the draw: vanilla's `RenderTypes.eyes`
    /// (`EMISSIVE`, `NO_CARDINAL_LIGHTING`: every face the texture times the tint) and
    /// NeoForge's unlit render types. Quads, boxes, blocks, models, model parts and items, lit
    /// at full light (15 block, 15 sky) whatever `native_draw_light` says; text keeps its own
    /// `glowing`, and terrain models and fluids are unchanged.
    pub(super) fn native_draw_unlit(&self, draw: &mut BlockEntityDraw, on: bool) {
        draw.unlit = on;
    }
    /// In an entity layer's draw, multiplies the current pose by the step to vanilla's model
    /// frame of the entity (`LivingEntityRenderer`'s pose for the model and its layers): true.
    /// False, with the pose unchanged, in a draw that has no such step.
    pub(super) fn native_draw_model_frame(&self, draw: &mut BlockEntityDraw) -> bool {
        draw.model_frame()
    }
    /// Draws a quad with `corners` in blocks under `draw`'s pose, in a model
    /// face's order (top left, bottom left, bottom right, top right as seen
    /// from its front), textured with the `uv` rectangle (u0, v0, u1, v1 in
    /// texels of 16 per side) of `sprite` (`mymod:entity/screen`,
    /// `mymod:block/casing`, `block/stone`) times the 0xRRGGBB `tint`
    /// (0xFFFFFF for none). False for an unknown sprite.
    pub(super) fn native_draw_quad(
        &self,
        draw: &mut BlockEntityDraw,
        sprite: &str,
        corners: [[f32; 3]; 4],
        uv: [f32; 4],
        tint: u32,
    ) -> bool {
        let Some(rect) = self.gui.atlas.sprites.get(sprite).copied() else {
            return false;
        };
        let [u0, v0, u1, v1] = uv.map(|t| t / 16.0);
        let start = draw.vertices.len();
        draw.quad(
            corners,
            [[u0, v0], [u0, v1], [u1, v1], [u1, v0]],
            rect,
            tint,
        );
        draw.glint_from(start);
        draw.unlit_from(start);
        true
    }

    /// Draws `text` under `draw`'s pose as vanilla's `Font.drawInBatch` draws a
    /// component in the world (a sign's line, a text display's): in the pose's
    /// x-y plane, one unit a font pixel, y down, its left end at `at`, facing
    /// +z. Scale the pose first as a sign does (`draw.scale([1.0 / 64.0,
    /// -1.0 / 64.0, 1.0 / 64.0])` for its letters, 8 pixels high). It is drawn
    /// with its styles, through the path name tags and text displays use
    /// (`HudBatch::text_styled_world`): each span's colour (the rest in the
    /// 0xRRGGBB `color`), bold, italic, underline, strikethrough, obfuscated,
    /// its font, inline objects and `§` codes, right-to-left text in visual
    /// order. `glowing` text is full bright (a glow ink sac's), the rest lit by
    /// `draw.light`. With `outline`, a 0xRRGGBB colour (`Some(0)` is black),
    /// each glyph is ringed with it as glowing sign text is
    /// (`Font.drawInBatch8xOutline`). Returns the width drawn, in font pixels
    /// (`Font.width`): centre a line by starting it at minus half its width.
    /// Obfuscated glyphs change only when the block is drawn again, so kept
    /// text (`keep`) stands still. API @API:draw_text@.
    pub(super) fn native_draw_text(
        &self,
        draw: &mut BlockEntityDraw,
        text: &Text,
        at: [f32; 2],
        color: u32,
        glowing: bool,
        outline: Option<u32>,
    ) -> f32 {
        let opaque =
            |c: u32| horizon_client::hud::rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, 255);
        let atlas = &self.gui.atlas;
        let mut batch = horizon_client::hud::HudBatch::scratch([1, 1]);
        let (width, front) = match outline {
            Some(ring) => batch.text_styled_outline_world(
                atlas,
                text,
                at[0],
                at[1],
                opaque(color),
                opaque(ring),
            ),
            None => (
                batch.text_styled_world(atlas, text, at[0], at[1], opaque(color), false),
                0,
            ),
        };
        // Glyphs new to the atlas upload with this frame (`Game::text_patches`).
        self.text_patches.borrow_mut().append(&mut batch.patches);
        let light = if glowing { 240 | 240 << 8 } else { draw.light };
        let pose = draw.pose();
        for (i, quad) in batch.vertices.as_chunks::<6>().0.iter().enumerate() {
            // The text sits a hair in front of its outline, as a sign's does
            // (`TEXT_OVER_OUTLINE`): one mesh, so no polygon offset.
            let lift = if outline.is_some() && i * 6 >= front {
                TEXT_OVER_OUTLINE
            } else {
                0.0
            };
            let corners = horizon_client::text_display::CORNERS.map(|c| quad[c]);
            let at = corners.map(|v| {
                pose.transform_point3(Vec3::new(v.pos[0], v.pos[1], v.depth + lift))
                    .to_array()
            });
            if !super::draw_boundary::quad_allowed(
                at,
                corners.map(|v| v.uv),
                draw.vertices.len(),
                super::draw_boundary::MAX_DRAW_VERTICES,
            ) {
                continue;
            }
            for (pos, v) in at.into_iter().zip(corners) {
                let layer = if v.text == 0 {
                    0
                } else if outline.is_some() && i * 6 >= front {
                    horizon_client::gfx::WORLD_TEXT_POLYGON_OFFSET_OVERLAY
                } else {
                    horizon_client::gfx::WORLD_TEXT_OVERLAY
                };
                draw.vertices.push(v.world_text_vertex(pos, layer, light));
            }
        }
        width.ceil()
    }
    /// The width of `text` in font pixels, as `draw_text` draws it, styles
    /// included (`Font.width`), to lay a line out before drawing it.
    pub(super) fn native_draw_text_width(&self, _draw: &BlockEntityDraw, text: &Text) -> f32 {
        self.gui.atlas.font.width_text(text)
    }

    /// Draws a unit-UV quad under a memoized dynamic-texture [`mod_api::RenderTypeRef`].
    pub(super) fn native_draw_textured_quad(
        &self,
        draw: &mut BlockEntityDraw,
        render_type: mod_api::RenderTypeRef,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        tint: u32,
    ) -> bool {
        let render_types = self.dynamic_render_types.borrow();
        let Some((kind, name)) = render_types.get(render_type) else {
            return false;
        };
        let Some((handle, _)) = self.dynamic_textures.lookup(name) else {
            return false;
        };
        draw.dynamic_textured_quad(kind, handle, corners, uv, tint)
    }

    /// Draws a box from `from` to `to` (texels of 16 per block, as a block
    /// model's element) under `draw`'s pose, with the faces given, by
    /// `Direction` (down, up, north, south, west, east), baked as a model
    /// element's are (`FaceBakery`), times the 0xRRGGBB `tint`. A turned box
    /// is drawn under a turned pose (`BlockEntityDraw::rotate_about`). False
    /// when a face's sprite is unknown; that face is left out.
    pub(super) fn native_draw_cube(
        &self,
        draw: &mut BlockEntityDraw,
        from: [f32; 3],
        to: [f32; 3],
        faces: [Option<CubeFace<'_>>; 6],
        tint: u32,
    ) -> bool {
        let mut all = true;
        let start = draw.vertices.len();
        for (direction, face) in Direction::ALL.into_iter().zip(faces) {
            let Some(face) = face else { continue };
            let Some(rect) = self.gui.atlas.sprites.get(face.sprite).copied() else {
                all = false;
                continue;
            };
            let uv = face.uv.unwrap_or_else(|| default_uv(from, to, direction));
            let material = Material {
                sprite: String::new(),
                force_translucent: false,
            };
            if let Ok(quad) = bake_flat_face(from, to, uv, direction, material, -1) {
                draw.quad(quad.positions, quad.uv, rect, tint);
            }
        }
        draw.glint_from(start);
        draw.unlit_from(start);
        all
    }

    /// Draws block `block`'s model (`mymod:cog`, any block with a model) in
    /// the state with `properties` (`[("axis", "x")]`, the rest default)
    /// under `draw`'s pose, as vanilla's `submitBlockModel` draws a block in
    /// an entity's place: a block's baked model, with its default tints, plus
    /// its default special-renderer geometry (chests, shulker boxes, banners,
    /// heads, bells, conduits, decorated pots, enchanting table books, copper
    /// golem statues, end portals, and end gateways) with no block entity
    /// data. A moving part that is no block is a standalone model
    /// (`native_draw_model`). False for an unknown block or property.
    pub(super) fn native_draw_block(
        &self,
        draw: &mut BlockEntityDraw,
        block: &str,
        properties: &[(&str, &str)],
    ) -> bool {
        let registry = &self.pack.assets.registry;
        let Some(mut state) = registry
            .default_state(block)
            .and_then(|id| registry.state(id))
            .cloned()
        else {
            return false;
        };
        for (key, value) in properties {
            match state.properties.get_mut(*key) {
                Some(v) => *v = (*value).to_owned(),
                None => return false,
            }
        }
        let Some(id) = registry.id(&state) else {
            return false;
        };
        let pose = draw.pose();
        let start = draw.vertices.len();
        self.block_model_vertices(
            id,
            super::minecarts::BLOCK_MODEL_SEED,
            pose,
            draw.light,
            true,
            &mut draw.vertices,
        );
        if state
            .name
            .strip_prefix("minecraft:")
            .is_some_and(super::text_displays::has_special_model)
        {
            self.special_block_model(
                id,
                pose,
                super::minecarts::special_light(draw.light),
                &mut draw.vertices,
            );
        }
        draw.shade_from(start);
        draw.glint_from(start);
        draw.unlit_from(start);
        true
    }

    /// Draws the mod block entity `entity` of a block in state `state` under
    /// `draw`'s pose, as the world draws it: its block's part submits a copy
    /// of it into a frame of its own (this frame's clocks, light and block
    /// position, no pose), whose `spin` parts are turned to now and whose
    /// vertices are then posed into `draw`. `keep` does nothing there. False
    /// for an unknown state, when no part drew anything (or nothing fitted
    /// into `draw`), and inside such a draw: a block entity drawing itself
    /// would never end.
    pub(super) fn native_draw_block_entity(
        &self,
        draw: &mut BlockEntityDraw,
        state: mod_api::BlockState,
        entity: &mod_api::SceneBlockEntity,
    ) -> bool {
        let Ok(id) =
            super::api_values::block_state::current().and_then(|index| index.to_engine(state))
        else {
            return false;
        };
        let Some(_nested) = NestedBlockEntity::enter() else {
            return false;
        };
        let name = &*self.res.facts().get(id).name;
        let copy = mod_api::ModBlockEntity::new(entity.id.to_string(), entity.fields.clone());
        let mut inner = draw.nested();
        self.native_block_entity_submit(draw.block, name, id, &copy, &mut inner);
        let time = inner.animation();
        let (drawn, spins) = inner.into_turning();
        if drawn.is_empty() {
            return false;
        }
        let mut turned = Vec::with_capacity(drawn.len());
        place_turning(&drawn, &spins, time, Vec3::ZERO, &mut turned);
        // The inner frame inherited this frame's glint, so its eligible
        // helpers already marked their vertices; text, item and fluid
        // overlays are not rewritten here. Nothing appended (the frame is
        // full, or every quad is non-finite under the pose) drew nothing.
        draw.append_posed(&turned) > 0
    }

    /// Resolve a registered standalone model once in `client_setup` and again in
    /// `client_resources_reloaded`, not each frame. Resource-pack overrides and other
    /// namespaces use the normal shared model store; no resource is read or baked here.
    pub(super) fn native_model(&self, id: &Identifier) -> Result<ModelRef, ModelError> {
        self.pack.render.model(id)
    }

    /// Resolve a block state as one drawable `ModelRef` (seed 42, default tints baked into the
    /// faces). Cached per resource generation so repeated draws avoid re-collecting faces.
    pub(super) fn native_block_state_model(
        &self,
        state: BlockStateId,
    ) -> Result<ModelRef, ModelError> {
        if state.0 >= BLOCK_STATE_SLOT_BIT {
            return Err(ModelError::UnknownModel);
        }
        self.ensure_block_state_model(state)
            .ok_or(ModelError::UnknownModel)?;
        Ok(mod_api::__private::built::model_ref(
            self.standalone_geometry.generation(),
            BLOCK_STATE_SLOT_BIT | state.0,
        ))
    }

    /// Populate and return the slot metadata for a block state model if the state is bound.
    pub(super) fn ensure_block_state_model(&self, state: BlockStateId) -> Option<InstanceSlot> {
        let mut cache = self.standalone_geometry.block_states.borrow_mut();
        if let Some(cached) = cache.get(&state) {
            return Some(InstanceSlot {
                translucent: cached.translucent,
                block_state: true,
                bounds: cached.bounds,
            });
        }
        let models = self
            .pack
            .render
            .model_catalog
            .collect_seeded(state, super::minecarts::BLOCK_MODEL_SEED)
            .ok()?;
        let mut faces = Vec::new();
        for (_, model) in models {
            for face in &model.faces {
                let mut copy = face.clone();
                let quad = &mut copy.quad;
                if quad.tint_index >= 0
                    && let Some(rgb) = self.default_block_tint(state, quad.tint_index)
                {
                    let base = quad.color.map_or(u32::MAX, |v| v as u32);
                    let r = ((base >> 16) & 0xff) * ((rgb >> 16) & 0xff) / 255;
                    let g = ((base >> 8) & 0xff) * ((rgb >> 8) & 0xff) / 255;
                    let b = (base & 0xff) * (rgb & 0xff) / 255;
                    let a = (base >> 24) & 0xff;
                    quad.color = Some(((a << 24) | (r << 16) | (g << 8) | b) as i32);
                }
                faces.push(copy);
            }
        }
        let translucent = faces.iter().any(|face| {
            face.translucent
                || face.quad.material.force_translucent
                || matches!(
                    face.quad.render_type,
                    Some(horizon_assets::bake::RenderType::Translucent)
                )
        });
        let bounds = baked_face_bounds(&faces);
        cache.insert(
            state,
            CachedBlockStateModel {
                faces,
                translucent,
                bounds,
            },
        );
        Some(InstanceSlot {
            translucent,
            block_state: true,
            bounds,
        })
    }

    /// Resolve a `ModelRef` slot (standalone or block state) to its `InstanceSlot`.
    pub(super) fn resolve_instance_slot(&self, slot: u32) -> Option<InstanceSlot> {
        if let Some(state) = block_state_from_slot(slot) {
            return self.ensure_block_state_model(state);
        }
        self.standalone_geometry.instance_slot(slot)
    }

    /// Draws the resolved standalone model under `draw`'s pose: unturned, from
    /// the block's lower north-west corner, lit by `draw.light`. Faces with a tint
    /// index are multiplied by `tint` (`0xAARRGGBB`, the same as `WorldQuad::color`;
    /// `0xFFFFFFFF` for none), alpha included. Faces with no tint index stay opaque.
    /// A stale generation or absent slot returns an error without appending geometry.
    pub(super) fn native_draw_model(
        &self,
        draw: &mut BlockEntityDraw,
        model: ModelRef,
        tint: u32,
    ) -> Result<(), ModelError> {
        use mod_api::__private::game::Fields;
        let fields = model.fields();
        if fields.generation != self.standalone_geometry.generation() {
            return Err(ModelError::StaleModel);
        }
        if let Some(state) = block_state_from_slot(fields.slot) {
            self.ensure_block_state_model(state)
                .ok_or(ModelError::UnknownModel)?;
            let start = draw.vertices.len();
            self.block_model_vertices(
                state,
                super::minecarts::BLOCK_MODEL_SEED,
                draw.pose(),
                draw.light,
                true,
                &mut draw.vertices,
            );
            draw.glint_from(start);
            draw.unlit_from(start);
            return Ok(());
        }
        let faces = self
            .standalone_geometry
            .slots
            .get(fields.slot as usize)
            .and_then(Option::as_ref)
            .ok_or(ModelError::UnknownModel)?;
        if draw.defer_model(fields.slot, fields.generation, tint) {
            return Ok(());
        }
        let light = draw.light;
        let start = draw.vertices.len();
        super::minecarts::emit_model_faces(
            faces.iter().copied().map(|face| (face, light)),
            draw.pose(),
            true,
            |index| (index >= 0).then_some(tint & 0xFF_FFFF),
            &mut draw.vertices,
        );
        super::minecarts::scale_tint_alpha(&mut draw.vertices[start..], faces, tint);
        draw.shade_from(start);
        draw.glint_from(start);
        draw.unlit_from(start);
        Ok(())
    }

    /// Draws model part `part` and the parts under it under `draw`'s pose, as
    /// vanilla's `ModelPart.render` does: each part moved to its place (in
    /// texels, 16 to a block), turned about z, then y, then x, and scaled,
    /// its faces textured from `sprite` (`mymod:entity/golem`, a content
    /// mod's `assets/mymod/textures/entity/golem.png`, or vanilla's
    /// `entity/zombie/zombie`) times the 0xRRGGBB `tint`. A part that isn't
    /// `visible` draws nothing, one that skips drawing (`skip_draw`) only its
    /// children. A mob's model is built in the model's own frame (+y down,
    /// its front towards -z, its feet 24 texels down): in `native_render_living_pre`,
    /// `draw.scale([1.0, -1.0, -1.0])` then `draw.translate([0.0, -1.501,
    /// 0.0])` first, as `LivingEntityRenderer` does. False for an unknown
    /// sprite. API @API:model_layers@.
    pub(super) fn native_draw_model_part(
        &self,
        draw: &mut BlockEntityDraw,
        part: &ModelPart,
        sprite: &str,
        tint: u32,
        hurt: bool,
    ) -> bool {
        let Some(rect) = self.gui.atlas.sprites.get(sprite).copied() else {
            return false;
        };
        let start = draw.vertices.len();
        draw_model_part(draw, part, rect, tint);
        draw.model_overlay_from(start, hurt);
        draw.unlit_from(start);
        true
    }

    /// Entity model layer `layer` baked into its `ModelPart` tree, each part
    /// at its pose, as `EntityModelSet.bakeLayer` bakes it: one a native mod
    /// registered (`native_register_layer_definitions`), or vanilla's, by the name
    /// `entity-models.json` gives it (`minecraft:zombie#main`,
    /// `minecraft:player#main`). The tree is the caller's own copy: bake it
    /// once, as a renderer does, and set its parts' poses each frame. None
    /// for a layer neither has. A vanilla layer no mob has (a player's, a
    /// chest's) is read from the resources each call, so slow. API
    /// @API:model_layers@.
    pub(super) fn bake_layer(&self, layer: &str) -> Option<ModelPart> {
        if let Some(definition) = model_layers::registered(layer) {
            return Some(definition.bake_root());
        }
        let key = layer.strip_prefix("minecraft:")?;
        if let Some(part) = self.res.mob_types().values().find_map(|t| t.layer(key)) {
            return Some(model_layers::from_part(part));
        }
        let models = horizon_client::mobs::EntityModelDocument::load(&self.vanilla_root()).ok()?;
        models
            .model(layer)
            .map(|part| model_layers::from_part(&part))
    }

    /// Draws `stack` under `draw`'s pose as an item is drawn in the world
    /// (`ItemModelResolver.updateForTopItem` and `ItemStackRenderState.submit`), centred on the
    /// pose's origin, in its model's `display` transform: `Fixed` as a
    /// campfire's or an item frame's, `Ground` as a dropped item's. `seed`
    /// picks among random models (a campfire passes its slot plus its
    /// position's hash). `owner_yaw` makes the block entity the item's
    /// owner (`ItemOwner`), at the block's centre and turned that many
    /// degrees (`getVisualRotationYInDegrees`), as a shelf is: a compass on
    /// it points to its target from there. None draws it with no owner, as
    /// a campfire does. False for an empty stack or one with no model. The
    /// client's copy of a block entity has no item slots (`entity.items` is
    /// empty there): send the stacks you draw in
    /// `native_block_entity_update_tag` and read them from `entity.nbt`.
    pub(super) fn native_draw_item(
        &self,
        draw: &mut BlockEntityDraw,
        stack: &ItemStack,
        display: DisplayContext,
        owner_yaw: Option<f32>,
        seed: i32,
    ) -> bool {
        // ShelfBlockEntity.position(): Vec3.atCenterOf(getBlockPos()).
        let owner = owner_yaw
            .map(|yaw| super::item_draw::owner_at(draw.block.map(|c| f64::from(c) + 0.5), yaw, ""));
        let item = self.resolve_item(stack, display, owner.as_ref(), seed);
        if item.is_empty() {
            return false;
        }
        let pose = draw.pose();
        if draw.unlit {
            let full = horizon_client::mobs::render::FULL_BRIGHT;
            self.submit_item_unlit(&item, pose, full, &mut draw.vertices);
        } else {
            self.submit_item_world(&item, pose, draw.light, &mut draw.vertices);
        }
        true
    }

    /// [`Self::native_draw_item`] with every vertex colour multiplied by straight-alpha `argb`
    /// (`0xAARRGGBB`). Below full alpha, plain and foil quads move to the translucent item sheet.
    #[inline(always)]
    pub(super) fn native_draw_item_tinted(
        &self,
        draw: &mut BlockEntityDraw,
        stack: &ItemStack,
        display: DisplayContext,
        owner_yaw: Option<f32>,
        seed: i32,
        argb: u32,
    ) -> bool {
        if argb >> 24 == 0 {
            return false;
        }
        let start = draw.vertices.len();
        if !self.native_draw_item(draw, stack, display, owner_yaw, seed) {
            return false;
        }
        if argb != 0xFFFF_FFFF {
            tint_item_vertices(&mut draw.vertices[start..], argb);
        }
        true
    }

    /// Property `key` of block state `state` (a machine's `facing`, from the
    /// `state` `native_block_entity_submit` gets), if it has one: no lookup in
    /// the world, so cheap each frame.
    pub(super) fn block_state_property(&self, state: BlockStateId, key: &str) -> Option<&str> {
        self.pack
            .assets
            .registry
            .state(state)?
            .properties
            .get(key)
            .map(String::as_str)
    }
    /// The block `state` is a state of: its name, as `GameLevel`'s helper of
    /// the same name gives it for the hooks that get a state in the world.
    pub(super) fn native_state_block(&self, state: BlockStateId) -> Option<&str> {
        self.pack.assets.registry.state(state).map(|s| &*s.name)
    }
}

/// Multiplies every vertex emitted by `native_draw_item` by straight-alpha `argb` (`0xAARRGGBB`),
/// switching plain (`0`) and foil (`7` and the translucent glint sheet) quads to the translucent
/// item sheet below full alpha. Foil quads take `FADED_GLINT_ITEM_OVERLAY`, whose glint adds its
/// shimmer without the alpha floor that would stop a fade at the glint strength.
fn tint_item_vertices(vertices: &mut [Vertex], argb: u32) {
    let [a, r, g, b] = argb.to_be_bytes();
    let tint_abgr = u32::from(a) << 24 | u32::from(b) << 16 | u32::from(g) << 8 | u32::from(r);
    let fade = a < 255;
    for vertex in vertices {
        vertex.color = horizon_client::hud_layout::multiply(vertex.color, tint_abgr);
        if fade {
            let overlay = vertex.layer & 0xFFFF;
            let moved = match overlay {
                0 => Some(horizon_client::gfx::TRANSLUCENT_ITEM_OVERLAY),
                7 | horizon_client::gfx::TRANSLUCENT_GLINT_ITEM_OVERLAY => {
                    Some(horizon_client::gfx::FADED_GLINT_ITEM_OVERLAY)
                }
                _ => None,
            };
            if let Some(translucent) = moved {
                vertex.layer =
                    (vertex.layer & !(0xFFFF | horizon_client::gfx::OIT_ENTITY)) | translucent;
            }
        }
    }
}

/// `ModelPart.render`: `part`'s faces under its own pose
/// (`translateAndRotate`), then its children under theirs.
pub(super) fn draw_model_part(
    draw: &mut BlockEntityDraw,
    part: &ModelPart,
    sprite: Rect,
    tint: u32,
) {
    if !part.visible || (part.is_empty() && part.children().next().is_none()) {
        return;
    }
    draw.push();
    draw.apply(part_transform(part));
    if !part.skip_draw {
        for polygon in &part.polygons {
            let corners = polygon.vertices.map(|v| v.pos.map(|c| c / 16.0));
            let uv = polygon.vertices.map(|v| [v.u, v.v]);
            draw.quad(corners, uv, sprite, tint);
        }
    }
    for (_, child) in part.children() {
        draw_model_part(draw, child, sprite, tint);
    }
    draw.pop();
}

/// `ModelPart.translateAndRotate`: to the part's place in blocks, turned
/// about z, then y, then x (`rotationZYX`), then scaled.
fn part_transform(part: &ModelPart) -> Mat4 {
    let mut m = Mat4::from_translation(Vec3::new(part.x, part.y, part.z) / 16.0);
    if part.x_rot != 0.0 || part.y_rot != 0.0 || part.z_rot != 0.0 {
        m *= Mat4::from_quat(Quat::from_euler(
            glam::EulerRot::ZYX,
            part.z_rot,
            part.y_rot,
            part.x_rot,
        ));
    }
    if part.x_scale != 1.0 || part.y_scale != 1.0 || part.z_scale != 1.0 {
        m *= Mat4::from_scale(Vec3::new(part.x_scale, part.y_scale, part.z_scale));
    }
    m
}
