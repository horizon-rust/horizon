// Kept mod block-entity geometry cache and per-frame block-entity collection.

/// Game ticks kept geometry stays after it was last drawn, as signs' text.
const KEPT_FOR: i64 = 100;

/// What kept geometry was drawn with besides its block entity: drawn again
/// when any of it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeptKey {
    dim: Dim,
    state: u32,
    light: u32,
    /// `Font::epoch` when it was drawn: a cache reset moves glyphs in the
    /// atlas, so text a mod kept (`native_draw_text`) is drawn again, as a
    /// sign's kept text is.
    glyphs: u64,
}

struct KeptEntry {
    key: KeptKey,
    /// Of the block entity it was drawn from: equal, nothing changed it.
    revision: ModRevision,
    bounds: [f32; 6],
    /// Game time it was last drawn.
    used: i64,
    /// Relative to the block's corner.
    vertices: Vec<Vertex>,
    /// Its turning parts (`BlockEntityDraw::spin`), from the start of `vertices`.
    spins: Vec<(usize, Option<Spin>)>,
}

/// Geometry mods kept (`BlockEntityDraw::keep`), by position. As
/// `SignTexts` keeps a sign's text, it is kept relative to the block and
/// moved to the camera each frame.
#[derive(Default)]
pub(super) struct KeptGeometry {
    entries: FxHashMap<[i32; 3], KeptEntry>,
    /// Game time of the last sweep of what is out of view.
    swept: i64,
}

impl KeptGeometry {
    /// Drops what was not drawn for `KEPT_FOR` ticks, once every `KEPT_FOR`.
    fn sweep(&mut self, now: i64) {
        if (now - self.swept).abs() >= KEPT_FOR {
            self.swept = now;
            self.entries
                .retain(|_, e| (now - KEPT_FOR..=now).contains(&e.used));
        }
    }
    /// What is kept at `pos` when it was drawn with `key` and its block
    /// entity at `revision`, marked drawn at `now`.
    fn get(
        &mut self,
        pos: [i32; 3],
        key: KeptKey,
        revision: ModRevision,
        now: i64,
    ) -> Option<&KeptEntry> {
        let entry = self
            .entries
            .get_mut(&pos)
            .filter(|e| e.key == key && e.revision == revision)?;
        entry.used = now;
        Some(entry)
    }
    fn keep(
        &mut self,
        pos: [i32; 3],
        key: KeptKey,
        revision: ModRevision,
        bounds: [f32; 6],
        vertices: &[Vertex],
        spins: Vec<(usize, Option<Spin>)>,
        now: i64,
    ) {
        let mut kept = self
            .entries
            .remove(&pos)
            .map_or_else(Vec::new, |e| e.vertices);
        kept.clear();
        kept.extend_from_slice(vertices);
        self.entries.insert(
            pos,
            KeptEntry {
                key,
                revision,
                bounds,
                used: now,
                vertices: kept,
                spins,
            },
        );
    }
    fn forget(&mut self, pos: [i32; 3]) {
        self.entries.remove(&pos);
    }
    /// Whether anything is kept at `pos`, whatever it was drawn with: enough to say the block
    /// still draws (its kept entry is then matched on its key, as before).
    fn contains(&self, pos: [i32; 3]) -> bool {
        self.entries.contains_key(&pos)
    }
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// Forgets everything: the atlas's sprites moved.
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}

impl Game<'_> {
    /// The mod block entities within view distance of `camera` whose block's
    /// template has none, which the mesher's block entity lists (made from
    /// the template) leave out: where they are and their block's state, for
    /// `mod_block_entity_geometry`. From the per-chunk list of
    /// `BlockEntities::mods_near`, not a scan of every block entity.
    /// The client's animation clock, in ticks: the ticks its level has run
    /// (`texture_ticks`, `TextureManager.tick`'s count) and the level's partial
    /// tick (`Clock::fraction`, held while frozen), never the camera's, which
    /// runs on in a frozen level and would turn parts back as it wraps.
    /// Pausing and `/tick freeze` hold it and `SetTime` never sets it back, so a
    /// `spin` part turns smoothly whatever the server's clock does; each client
    /// counts from its own start.
    pub(super) fn animation_time(&self) -> f64 {
        self.texture_ticks as f64 + self.clock.fraction()
    }
    pub(super) fn untemplated_mod_block_entities(&self, camera: DVec3) -> Vec<([i32; 3], u32)> {
        // No part draws any mod block entity and nothing is kept: nothing to collect, and
        // the view distances need not be asked for.
        if !mod_api::__private::has_part_hook(mod_api::HookId::BlockEntitySubmit)
            && self.kept_block_entities.borrow().is_empty()
        {
            return Vec::new();
        }
        let kept = self.kept_block_entities.borrow();
        self.world
            .block_entities
            .mods_near(camera.x, camera.z, self.view_distances().furthest)
            .map(|p| ([p.0, p.1, p.2], self.world.block(p.0, p.1, p.2).0))
            .filter(|&(pos, state)| {
                let facts = self.res.facts().get(BlockStateId(state));
                // A block no part draws for is not collected; kept geometry still is.
                !facts.block_entity
                    && (kept.contains(pos)
                        || mod_api::__private::block_entity_listens(
                            mod_api::HookId::BlockEntitySubmit,
                            &facts.name,
                        ))
            })
            .collect()
    }
    /// The mod block entities' view distances: the parts are asked once for each mod block
    /// (`native_block_entity_view_distance`) the first time they're needed, and kept.
    fn view_distances(&self) -> &ViewDistances {
        self.mod_view_distances.get_or_init(|| {
            let registry = &self.pack.assets.registry;
            let states = (0..registry.len() as u32).filter_map(|i| {
                registry
                    .state(BlockStateId(i))
                    .map(|state| (i, state.name.as_str()))
            });
            ViewDistances::of_states(states, |block| {
                let mut distance = VIEW_DISTANCE;
                self.native_block_entity_view_distance(block, &mut distance);
                distance
            })
        })
    }
    /// `native_block_entity_submit` for each of `blocks` (in drawn sections,
    /// drawn by no vanilla renderer) whose block entity is a mod's, closer than
    /// `BlockEntityRenderer.getViewDistance` to the camera (`shouldRender`)
    /// and with its bounds (`native_block_entity_render_bounding_box`) in the
    /// frustum. Entity occlusion culling is for ordinary entities; block
    /// entities use these renderer-provided bounds instead. A block no part draws for
    /// (and with nothing kept) is skipped before any of that work.
    pub(super) fn mod_block_entity_geometry<'a>(
        &self,
        blocks: impl Iterator<Item = &'a ([i32; 3], u32)>,
        camera: DVec3,
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        // No part draws any mod block entity and nothing is kept: the whole pass (its
        // distance, cache, bounds and frustum work) has nothing to draw.
        if !mod_api::__private::has_part_hook(mod_api::HookId::BlockEntitySubmit)
            && self.kept_block_entities.borrow().is_empty()
        {
            return;
        }
        let mut draw = BlockEntityDraw {
            partial,
            entity_transform: None,
            game_time: self.world.game_time,
            animation: self.animation_time(),
            light: 0,
            block: [0; 3],
            poses: Vec::new(),
            lights: diffuse_lights(self.nether_lighting()),
            vertices: std::mem::take(out),
            kept: false,
            spins: Vec::new(),
            prepared: prepared_route(
                self.pack_ids.is_some(),
                !self.native_shaders.picked.is_empty(),
                self.renderer
                    .as_ref()
                    .and_then(|renderer| renderer.prepared_generation()),
                self.standalone_geometry.generation(),
            ),
            records: Vec::new(),
            glint: false,
            shade: true,
            shader_lit: false,
            unlit: false,
            model_frame: None,
            hand: false,
            hand_shade: None,
        };
        let now = self.world.game_time;
        let mut kept = self.kept_block_entities.borrow_mut();
        kept.sweep(now);
        let distances = self.view_distances();
        for &(pos, state) in blocks {
            // `block_entity_submit` is scoped by block: parts attached by type are expanded
            // to the type's blocks and there is no wildcard listener, so a block no part
            // draws for skips the distance, kept-cache, bounds and frustum work below.
            // Kept geometry still draws, matched on its key below as before.
            let id = BlockStateId(state);
            let block = &*self.res.facts().get(id).name;
            if !mod_api::__private::block_entity_listens(mod_api::HookId::BlockEntitySubmit, block)
                && !kept.contains(pos)
            {
                continue;
            }
            let corner = DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
            // Vec3.closerThan: strictly closer.
            let distance = distances.of(state);
            if (corner + 0.5).distance_squared(camera) >= distance * distance {
                continue;
            }
            let Some(BlockEntity::Mod(entity)) =
                self.world.block_entities.get(&(pos[0], pos[1], pos[2]))
            else {
                continue;
            };
            let origin = (corner - camera).as_vec3();
            let light = vertex_light(self.world.light(pos[0], pos[1], pos[2]));
            let key = KeptKey {
                dim: self.dim,
                state,
                light,
                glyphs: self.gui.atlas.font.epoch(),
            };
            if let Some(entry) = kept.get(pos, key, entity.revision(), now) {
                if in_frustum(self.view_frustum.as_ref(), origin, entry.bounds) {
                    let start = draw.vertices.len();
                    self.mark_block_entity(start, state);
                    if entry.spins.is_empty() {
                        draw.vertices.extend(entry.vertices.iter().map(|v| Vertex {
                            pos: (Vec3::from_array(v.pos) + origin).to_array(),
                            ..*v
                        }));
                    } else {
                        place_turning(
                            &entry.vertices,
                            &entry.spins,
                            draw.animation,
                            origin,
                            &mut draw.vertices,
                        );
                    }
                }
                continue;
            }
            let mut bounds = DEFAULT_BOUNDS;
            self.api_block_entity_render_bounding_box(pos, block, id, entity, &mut bounds);
            if !in_frustum(self.view_frustum.as_ref(), origin, bounds) {
                continue;
            }
            let start = draw.vertices.len();
            self.mark_block_entity(start, state);
            // Drawn relative to the block, then moved to the camera, so what
            // is kept can be moved again.
            draw.block = pos;
            draw.poses.clear();
            draw.poses.push(Mat4::IDENTITY);
            draw.light = light;
            draw.kept = false;
            draw.spins.clear();
            draw.records.clear();
            draw.glint = false;
            draw.shade = true;
            draw.unlit = false;
            self.api_block_entity_submit(pos, block, id, entity, &mut draw);
            self.finish_prepared_draw(&mut draw, corner, camera);
            // The turning parts, from the start of this block's vertices.
            let spins: Vec<(usize, Option<Spin>)> = draw
                .spins
                .drain(..)
                .map(|(at, spin)| (at.saturating_sub(start), spin))
                .collect();
            if draw.kept {
                kept.keep(
                    pos,
                    key,
                    entity.revision(),
                    bounds,
                    &draw.vertices[start..],
                    spins.clone(),
                    now,
                );
            } else {
                kept.forget(pos);
            }
            if spins.is_empty() {
                for v in &mut draw.vertices[start..] {
                    v.pos = (Vec3::from_array(v.pos) + origin).to_array();
                }
            } else {
                let drawn = draw.vertices.split_off(start);
                place_turning(&drawn, &spins, draw.animation, origin, &mut draw.vertices);
            }
        }
        *out = draw.vertices;
    }

    pub(super) fn prepared_copy_room(&self, already: u64, incoming: usize) -> Option<usize> {
        let room = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.prepared_instance_room(already, incoming));
        #[cfg(test)]
        let room = room.or_else(|| horizon_client::gfx::capped_prepared_room(already, incoming));
        room
    }

    /// Keep, spin, or no renderer bakes every copy into the vertex span.
    /// Otherwise copies that fit the instance buffer are staged, and the rest are
    /// baked at their own cut so they stay after the instanced prefix.
    fn finish_prepared_draw(&self, draw: &mut BlockEntityDraw, origin: DVec3, camera: DVec3) {
        if draw.records.is_empty() {
            return;
        }
        if draw.kept || !draw.spins.is_empty() {
            draw.bake_recorded(&self.standalone_geometry.slots);
            return;
        }
        let already = self.prepared_model_draws.borrow().len() as u64;
        let incoming = draw.records.len();
        let Some(room) = self.prepared_copy_room(already, incoming) else {
            draw.bake_recorded(&self.standalone_geometry.slots);
            return;
        };
        if room == 0 {
            draw.bake_recorded(&self.standalone_geometry.slots);
            return;
        }
        let overflow = (room < draw.records.len()).then(|| draw.records.split_off(room));
        draw.push_instances(origin, camera, &mut self.prepared_model_draws.borrow_mut());
        if let Some(overflow) = overflow {
            draw.records = overflow;
            draw.bake_recorded(&self.standalone_geometry.slots);
        }
    }
}
