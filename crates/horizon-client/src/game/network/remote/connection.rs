//! Sounds by wire id, connecting to a server, a replay's session and leaving.

use super::*;
// The point generator reads a signature's types through named imports only, not the glob.
use horizon_client::text::Text;

enum SessionSource<'a> {
    Live {
        address: &'a str,
        local: Option<horizon_protocol::connection::Pipe>,
        cookies: Option<horizon_client::net::Cookies>,
        lan: bool,
        realm: bool,
        server_name: Option<&'a str>,
    },
    Replay,
}

fn live_services_keys() -> Arc<std::sync::Mutex<ServicesKeys>> {
    // Minecraft.services() has the keys wherever the game is played, single player's own
    // server included: its guests' chat keys are checked against the
    // player-certificate keys, and remote profiles' `textures`
    // properties against the profile-property keys.
    let services_keys = Arc::new(std::sync::Mutex::new(ServicesKeys::Pending));
    let slot = services_keys.clone();
    let _ = std::thread::Builder::new()
        .name("Services keys".into())
        .spawn(move || {
            use horizon_server_files::profiles;
            let keys = profiles::fetch_services_key_sets(&profiles::discovery_url());
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = match keys {
                // Settled when either set landed, so profile-property
                // keys can settle skins even with no certificate keys;
                // `canValidateProfileKeys()` still checks the
                // player-certificate set alone downstream.
                Ok(sets)
                    if !sets.player_certificate.is_empty() || !sets.profile_property.is_empty() =>
                {
                    ServicesKeys::Ready(sets)
                }
                Ok(_) => ServicesKeys::Missing,
                Err(why) => {
                    log::error!("Horizon: {why}");
                    ServicesKeys::Missing
                }
            };
        });
    services_keys
}

impl Game<'_> {
    /// A `Holder<SoundEvent>` off the wire: an inline event's location, or
    /// the name of a registered one.
    pub(super) fn remote_sound_name_body(
        &self,
        sound: &(i32, Option<(String, Option<f32>)>),
    ) -> Option<String> {
        match &sound.1 {
            Some((location, _)) => Some(location.clone()),
            None => self.remote.as_ref().and_then(|r| {
                r.builtin
                    .get("minecraft:sound_event")?
                    .name(sound.0)
                    .map(str::to_owned)
            }),
        }
    }
    pub(super) fn remote_sound_entity_state_body(
        &mut self,
        id: i32,
    ) -> Option<horizon_client::sound_engine::SoundEntityState> {
        let r = self.remote.as_ref()?;
        let player = self.player.as_ref().map(|p| {
            (
                r.entity_id,
                [p.position.x, p.position.y, p.position.z],
                r.own_state.silent,
            )
        });
        // The local player is not in mobs, so avoid a guaranteed index miss.
        if player.is_some_and(|p| p.0 == id) {
            return entity_sound_state(id, player, None, &r.entities, None);
        }
        let mob = self.mob_index.get(&self.mobs, id as u32).map(|m| {
            horizon_client::sound_engine::SoundEntityState {
                position: [m.position.x, m.position.y, m.position.z],
                silent: m.silent,
                removed: m.removed,
            }
        });
        let dragon = self
            .dragon
            .get(id as u32)
            .map(|d| (d.id as i32, [d.position.x, d.position.y, d.position.z]));
        let mut state = entity_sound_state(id, player, mob, &r.entities, dragon)?;
        // Mob states already use the live position. In particular,
        // level_entity would find the dragon's stale Mob before its Dragon.
        if mob.is_some() || dragon.is_some_and(|d| d.0 == id) {
            return Some(state);
        }
        // Vehicles, projectiles and other simulated objects may have moved
        // since the last tracking packet.
        if let Some(position) = self
            .level_entity(id)
            .and_then(|target| self.target_position(target))
        {
            state.position = position;
        }
        Some(state)
    }
    /// The hurt sound the hurt player's own client plays from
    /// `ClientboundDamageEventPacket` (`LivingEntity.handleDamageEvent`):
    /// `Player.getHurtSound` is the damage type's effects, with the codec's
    /// `hurt` default when the type is unknown.
    pub(super) fn remote_hurt_sound_body(&self, source_type: i32) -> &'static str {
        match self.remote.as_ref() {
            Some(r) => hurt_sound_for(&r.registries, &self.health_resources.damage, source_type),
            None => horizon_client::health::hurt_sound("hurt"),
        }
    }
    /// Leave the title for a server (ConnectScreen): an empty world fed by the connection.
    pub(super) fn connect_server_body(&mut self, address: &str, name: &str) -> Result<()> {
        self.connect_server_with_cookies(address, name, None)
    }
    /// `QuickPlay.joinMultiplayerWorld`: `connect_server`, the connection marked as quick play's
    /// for its disconnect screen's title (`ConnectScreen.startConnecting`'s `isQuickPlay`).
    pub(super) fn connect_quick_play_body(&mut self, address: &str, name: &str) -> Result<()> {
        if self.defer_world_entry(super::super::PendingWorldEntry::Server {
            address: address.to_owned(),
            server_name: None,
            name: name.to_owned(),
            cookies: None,
            lan: false,
            realm: false,
            quick_play: true,
        })? {
            return Ok(());
        }
        self.connect_server(address, name)?;
        if let Some(remote) = self.remote.as_mut() {
            remote.quick_play = true;
        }
        Ok(())
    }
    /// `connect_server` carrying a transfer's stored server cookies
    /// (`TransferState`); None on an ordinary join.
    pub(super) fn connect_server_with_cookies_body(
        &mut self,
        address: &str,
        name: &str,
        cookies: Option<horizon_client::net::Cookies>,
    ) -> Result<()> {
        self.connect_server_with_options(address, name, cookies, false, false, None)
    }
    /// `ConnectScreen.startConnecting`: keep LAN discovery's server kind through loading.
    pub(super) fn connect_server_with_options_body(
        &mut self,
        address: &str,
        name: &str,
        cookies: Option<horizon_client::net::Cookies>,
        lan: bool,
        realm: bool,
        server_name: Option<&str>,
    ) -> Result<()> {
        super::super::world_loading::preload_server_loot(
            &self.options.resources,
            &self.res.core.item_data,
        );
        if self.defer_world_entry(super::super::PendingWorldEntry::Server {
            address: address.to_owned(),
            server_name: server_name.map(str::to_owned),
            name: name.to_owned(),
            cookies: cookies.clone(),
            lan,
            realm,
            quick_play: false,
        })? {
            return Ok(());
        }
        self.join_world_rest()?;
        self.client_logging_out();
        if let Err(error) = self.join_server(address, name, None, cookies, lan, realm, server_name)
        {
            log::warn!("Horizon: could not join server: {error}");
            // A failed transfer leaves no packs of the connection it replaced behind.
            self.server_packs_disconnect();
            let skip = self.settings.file.bool("skipMultiplayerWarning");
            match &mut self.title {
                Some(title) => {
                    title.skip_multiplayer_warning = skip;
                    title.failed(error);
                }
                None => {
                    let mut title = self
                        .new_title(std::env::current_dir()?.join("saves"))
                        .with_user(|| self.options.player_name());
                    title.skip_multiplayer_warning = skip;
                    title.failed(error);
                    self.show_title(title);
                }
            }
            self.capture(false);
        }
        Ok(())
    }
    pub(super) fn connect_remote_session_body(
        &mut self,
        address: &str,
        name: &str,
        local: Option<horizon_protocol::connection::Pipe>,
        cookies: Option<horizon_client::net::Cookies>,
        lan: bool,
        realm: bool,
        server_name: Option<&str>,
    ) -> Result<()> {
        self.open_remote(
            name,
            SessionSource::Live {
                address,
                local,
                cookies,
                lan,
                realm,
                server_name,
            },
        )
    }

    /// Prepare a client session and remote state to receive packets from a studio replay.
    pub(super) fn init_remote_for_replay_body(&mut self) -> Result<()> {
        self.open_remote("ReplayPlayer", SessionSource::Replay)
    }

    fn open_remote(&mut self, name: &str, source: SessionSource<'_>) -> Result<()> {
        let replay = matches!(source, SessionSource::Replay);
        let external_server = matches!(source, SessionSource::Live { local: None, .. });
        self.last_server.realm = matches!(source, SessionSource::Live { realm: true, .. });
        // A new connection starts with no menu: a snapshot detached on a
        // previous one has nothing to serve here.
        self.native_screen.detached_menu = None;
        self.reset_tutorial();
        self.performance.perf.world_opening();
        // A server's own biomes come over the connection; the last local
        // world's packed table must not name its ids. The window's own
        // server thread keeps the one it just set.
        if external_server || replay {
            self.world_biomes = None;
            self.world_biomes_base = None;
        }
        if replay {
            // A recording without registries must not inherit its predecessor's tables.
            self.set_server_items(None);
        }
        let root = &self.options.resources;
        let builtin = builtin_registries(root).ok_or("Resources are incomplete: registries.json is missing or invalid. Click \"Prepare again\" in the launcher (or run horizon-prepare), then try again.")?;
        let lang = Arc::new(horizon_client::net::load_language(root));
        // Options.createInformation: what the server learns about this player,
        // sent again when one of those options changes.
        let info = self
            .settings
            .client_information(client_view_distance(self.settings.render_distance));
        let player_type = super::super::perspective::player_type(root);
        // A signed-in account always plays under its own name; a splitscreen player signs in
        // with its own account when it picked one.
        let auth = self.auth();
        let name = auth.as_ref().map_or(name, |a| a.name.as_str());
        let uuid = auth
            .as_ref()
            .map_or_else(|| horizon_protocol::crypto::offline_uuid(name), |a| a.uuid);
        let user = (name.to_owned(), uuid);
        let (session, transferred) = match source {
            SessionSource::Replay => {
                self.server_packs_connect(None, None, user);
                (Session::replay(name), false)
            }
            SessionSource::Live {
                address,
                local,
                cookies,
                lan,
                server_name,
                ..
            } => {
                if external_server && !self.options.split_guest {
                    mod_api::content::crash::set_detail(
                        "Server",
                        horizon_client::net::shown_address(address),
                    );
                }
                let transferred = external_server && cookies.is_some();
                self.server_packs_connect_for(
                    external_server.then_some(address),
                    server_name,
                    user,
                    cookies.is_some(),
                );
                self.insecure_chat.connect(cookies.is_some());
                let item_data = Arc::clone(&self.res.core.item_data);
                let auth = auth.clone();
                let info = info.clone();
                let lang = lang.clone();
                let session = if let Some(pipe) = local {
                    Session::connect_local(pipe, name, auth, info, lang, item_data)
                } else {
                    self.last_server.connecting(address, name, lan);
                    if let Some(cookies) = cookies {
                        Session::connect_transferred(
                            address, name, auth, info, lang, cookies, item_data,
                        )
                    } else {
                        let connect = if lan {
                            Session::connect_lan
                        } else {
                            Session::connect
                        };
                        connect(address, name, auth, info, lang, item_data)
                    }
                };
                (session, transferred)
            }
        };
        self.reset_remote_world(replay);
        // The chat's tree until the server sends its own, or forever when it
        // sends none: the game's own, plus the commands native mods own.
        let chat_tree = self.chat_tree_for(None);
        self.ui.registries.selector_tokens.clear();
        self.replay.connections += 1;
        let dimension = DimensionType::vanilla("minecraft:overworld");
        let (registries, chunk_format, services_keys, status) = if replay {
            // A recording without registries still uses network biome ids and clock ids.
            // Kept configuration replaces these defaults in `apply_replay_registries`.
            self.replay.connection = self.replay.connections;
            let biomes = super::super::remote_chunks::default_biome_map(self.res.biomes());
            (
                super::super::replay::replay_dynamic_registries(
                    &self.ui.registries.clocks,
                    &builtin,
                ),
                ChunkFormat::for_replay(biomes),
                Arc::new(std::sync::Mutex::new(ServicesKeys::Ready(
                    ServicesKeySets::default(),
                ))),
                "Playing Studio Replay".into(),
            )
        } else {
            let (key, fallback) = if transferred {
                ("connect.transferring", "Transferring to new server...")
            } else {
                ("connect.connecting", "Connecting to the server...")
            };
            (
                Dynamic::default(),
                ChunkFormat::new(&dimension, Vec::new(), 7),
                live_services_keys(),
                lang.get(key).cloned().unwrap_or_else(|| fallback.into()),
            )
        };
        self.remote = Some(Remote {
            selector_metadata_supported: true,
            professions: self.client_professions()?,
            session,
            external_server,
            brand: replay.then(|| "horizon-studio".into()),
            recipe_viewer: Default::default(),
            features: ["minecraft:vanilla".to_string()].into(),
            quiet_commands: false,
            custom_books: false,
            logged_out: false,
            attachments: HashMap::new(),
            general_entities: Default::default(),
            far_terrain: None,
            splash_sound: Default::default(),
            builtin,
            status,
            lang,
            registries: Arc::new(registries),
            pack_data: Default::default(),
            joined: false,
            transferred,
            quick_play: false,
            reconfiguring: None,
            logged_in: replay,
            entity_id: 0,
            own_tick_count: 0,
            own_state: Default::default(),
            camera: None,
            use_item: None,
            dimension,
            level: "minecraft:overworld".into(),
            level_key: mod_api::DimensionKey::OVERWORLD,
            level_data: Default::default(),
            viewed: Default::default(),
            hashed_seed: 0,
            chunk_format: Arc::new(chunk_format),
            decoder: ChunkDecoder::new(),
            chunk_batch: Default::default(),
            view_distance: self.settings.render_distance,
            simulation_distance: self.settings.simulation_distance,
            prediction: BlockPrediction::default(),
            sent: Default::default(),
            abilities: None,
            loaded_sent: false,
            heard_level: None,
            level_load: horizon_client::level_loading::LevelLoadTracker::new(0),
            sent_info: info,
            menu: ClientMenu::default(),
            tick_scratch: Default::default(),
            craft_result: None,
            menu_state: MenuState::default(),
            use_target: None,
            menu_extra: None,
            extra_inventory: Default::default(),
            entities: HashMap::new(),
            discarded: Default::default(),
            passenger_vehicles: HashMap::new(),
            interpolation: Default::default(),
            mount_view: Default::default(),
            pending_items: HashMap::new(),
            entity_mirror: Default::default(),
            health: (20.0, 20, 5.0),
            exhaustion: None,
            own_synced: Default::default(),
            flash_on_set_health: false,
            hurt_feedback_tick: None,
            game_mode: 0,
            chat: Vec::new(),
            chat_received: 0,
            chat_stream: Default::default(),
            services_keys,
            joining_narrated: None,
            chat_tree,
            chat_tree_received: false,
            secure_chat: Default::default(),
            custom_completions: Default::default(),
            players: HashMap::new(),
            tab_players: HashMap::new(),
            appearance: PlayerAppearance::default(),
            listed: Default::default(),
            online_mode: false,
            levels: Vec::new(),
            roster: Default::default(),
            glowing: Default::default(),
            profile: if replay {
                horizon_client::studio::recorder::RECORDER_UUID
            } else {
                0
            },
            profile_name: String::new(),
            mining: Default::default(),
            interaction_swing: [true; 2],
            input: Default::default(),
            pending_keys: InputQueue::new(queued_keys::PENDING_KEYS),
            swap_answer: [false; 2],
            unpredicted_use: [false; 2],
            placing: None,
            flat: false,
            death_message: None,
            show_death_screen: true,
            reduced_debug_info: false,
            do_limited_crafting: false,
            player_type,
            synced: vec![None; CREATIVE_SYNCED],
            creative_drops: 0,
            decode_errors: 0,
            time: Default::default(),
            spawn_dimension: None,
            chunk_center: (0, 0),
            chunk_slots: Default::default(),
            backlog: VecDeque::new(),
            backlog_since: None,
            server_links: Vec::new(),
            debug_query: Default::default(),
            transfer: None,
        });
        // The level's TickRateManager follows the server's ticking packets.
        self.clock = horizon_client::clock::FixedStep::client();
        // The player's advancements and statistics are the server's.
        self.adv = Default::default();
        self.stats = Default::default();
        Ok(())
    }

    fn reset_remote_world(&mut self, replay: bool) {
        let mut streaming = Streaming::new(
            Arc::new(NoTerrain),
            self.worker_context(),
            self.res.threads(),
        );
        streaming.remote = true;
        streaming.radius = self.settings.render_distance;
        self.streaming = streaming;
        self.world = Game::world_for_mods(self.res.facts().air, 0);
        self.save = Arc::new(SaveDir::new(
            std::env::temp_dir().join("horizon-remote-unused"),
            horizon_client::save::LevelShape::OVERWORLD,
        ));
        self.inventory = vec![None; 36];
        self.offhand = None;
        self.armor = [None, None, None, None];
        self.craft_grid = vec![None; 9];
        self.craft_size = 2;
        self.remove_local_player_body();
        self.spawn = None;
        self.mobs.clear();
        self.clear_remote_objects();
        self.clear_remote_projectiles();
        self.creatures.projectiles.clear();
        self.dropped.clear();
        self.clear_client_particles();
        self.orbs.clear();
        self.falling.clear();
        self.actions.mining = None;
        self.container = None;
        self.carried = None;
        self.actions.item_use.active = None;
        self.end_mod_use();
        self.hand_input.clicks.miss_time = 0;
        // A new LocalPlayer has no effects: the server sends what it has
        // (ClientboundUpdateMobEffectPacket on placement).
        self.potions = Default::default();
        self.set_mode_id(0);
        self.experience = Experience {
            level: 0,
            progress: 0.0,
            total: 0,
            score: 0,
        };
        // The connected client never opens a server world (single player also
        // joins here), so load the registries its argument parsers and local
        // suggestions need before receiving the server's command tree.
        self.ui.registries = Default::default();
        self.build_registries();
        self.ui.registries.permission = 0;
        self.clear_chat_for_new_session(false);
        self.set_screen(Screen::Playing);
        if replay {
            self.title = None;
        } else {
            self.hide_title();
        }
        self.dim = Dim::Overworld;
        self.clear_lod_for_world_entry();
        self.pending_uploads.clear();
        if let Some(r) = self.renderer.as_mut() {
            r.clear_sections(self.world.layout());
        }
        self.apply_settings();
        self.clear_waypoints();
        self.boss_overlay.reset();
    }

    /// The window's streaming keeps the world's generator alive (and through
    /// it the shared worldgen bundle) after a close. Replace it with the empty
    /// generator a disconnected client keeps, so the bundle's last reference
    /// goes and the streaming source leaves the worker pool (#19332).
    pub(in crate::game) fn forget_streaming_terrain(&mut self) {
        self.streaming = Streaming::new(Arc::new(NoTerrain), self.worker_context(), 1);
        self.streaming.paused = true;
    }

    /// Disconnect: with a reason to DisconnectedScreen, whose Back leads to the server list,
    /// the Realms screen or the title; without one to the server list, or Realms after a Realm
    /// (`Minecraft.disconnectFromWorld`).
    pub(super) fn leave_server_body(&mut self, reason: Option<Text>) -> Result<()> {
        self.leave_server_with(reason, false)
    }

    /// `Minecraft.disconnect` for a protocol transfer: the world and the connection go, the
    /// server packs stay, and no screen opens because the next connection follows at once.
    pub(super) fn leave_server_for_transfer_body(&mut self) -> Result<()> {
        self.leave_server_with(None, true)
    }

    fn leave_server_with(&mut self, reason: Option<Text>, transferring: bool) -> Result<()> {
        // The connection this detached menu belonged to is ending: it
        // must not be served again on a later connection, even if a
        // vetoed screen change below keeps a mod screen up meanwhile.
        self.native_screen.detached_menu = None;
        // DisconnectedScreen's title: where the connection was when it ended.
        let ended = self.remote.as_ref().map_or_else(Default::default, |r| {
            horizon_client::multiplayer::DisconnectTitle::after(
                r.session.reached(),
                r.transferred,
                r.quick_play,
            )
        });
        self.interrupt_export_for_world_exit("export interrupted because the client disconnected");
        // A replay ends with the session it plays on: one that owns its session, left without
        // a reason, closes as Escape closes it, which leaves that session; otherwise the replay
        // ends alone and the leave goes on (a reason to the disconnect screen).
        self.drop_stale_replay();
        if self.replay.playing() {
            let owns = self.replay.standalone
                || self
                    .remote
                    .as_ref()
                    .is_some_and(|remote| remote.brand.as_deref() == Some("horizon-studio"));
            if owns && reason.is_none() {
                self.close_studio_replay();
                return Ok(());
            }
            self.end_studio_replay();
            if owns {
                // Left with a reason: the disconnect screen below says it, as without a
                // replay; the hands and the view the replay set go first.
                self.reset_studio_hand_state();
                self.camera_type = horizon_client::camera::CameraType::FirstPerson;
            }
        }
        if self.integrated.as_ref().is_some_and(|s| !s.stopped()) {
            return match reason {
                Some(reason) => self.begin_integrated_disconnect(reason),
                None => self.begin_closing_save(false),
            };
        }
        self.client_logging_out();
        self.finish_perf();
        if reason.is_none() {
            // Leaving on purpose: nothing for auto-reconnect to retry.
            self.last_server.left();
        }
        self.clear_waypoints();
        self.hud_disconnected();
        // Vanilla's Hud also ticks on the title and connect screens, so the
        // action bar has run out by the next world; Horizon's ticks in one.
        self.titles.overlay_time = 0;
        // GameRenderer.resetData and narrator.clear (Minecraft.disconnect).
        self.item_activation.reset();
        // Kept mod block entity geometry belongs to the world leaving.
        self.render_cache.kept_block_entities.get_mut().clear();
        self.mod_view_distances.take();
        self.clear_narrator();
        // updateLevelInEngines(null): every sound stops and the music manager
        // lets go of its track. Leaving a server comes straight here, not
        // through finish_close_world, so the biome's ambient loop would
        // otherwise play on over the title screen until the next world.
        self.ambience.clear(&mut self.audio);
        self.music.stop_playing(None, &mut self.audio);
        self.audio.stop_all();
        self.audio.unplace_mod_audio_streams();
        self.mod_sounds.clear();
        // A world is leaving either way: its icon attempt goes with it.
        self.world_icon = None;
        // A server transfer can bypass the title screen.
        self.slowdown.leave_world();
        // Minecraft.disconnect: the client level goes.
        if self.remote.is_some() {
            self.forget_all_remote_columns();
        }
        if let Some(old) = self.remote.as_mut().and_then(|r| r.heard_level.take()) {
            self.native_client_level_unload(&old);
        }
        if self.remote.is_some() {
            self.native_client_disconnecting();
        }
        self.close_udp_sockets();
        if let Some(mut r) = self.remote.take() {
            self.visibility.sky_darken_memo.set(None);
            r.session.disconnect();
        }
        self.set_server_items(None);
        super::super::lan::sync::forget_sync_data();
        self.gui.atlas.clear_object_skins();
        if transferring {
            self.server_packs_disconnect_for(true);
        } else {
            self.server_packs_disconnect();
        }
        self.links.code_of_conduct = None;
        self.reset_tutorial();
        self.close_dialogs();
        // Gui.setScreen -> KeyMapping.releaseAll: the title or disconnect
        // screen releases every held key. Its release goes to that screen,
        // so a key kept here would still be down in the next world (arismoko/horizon#3246).
        self.keys.clear();
        self.left = false;
        self.right = false;
        // The shared world is closing: its invite code ends with it.
        self.friends_lan_closed();
        // Single player's server thread saves the world before the title shows.
        let single_player = match self.integrated.take() {
            Some(server) => {
                server.stop()?;
                true
            }
            None => false,
        };
        // A splitscreen player leaving says nothing of where P1 plays.
        if !self.options.split_guest {
            mod_api::content::crash::clear_detail("Server");
        }
        self.clock = Default::default();
        self.adv = Default::default();
        self.stats = Default::default();
        self.score.board = Default::default();
        self.streaming = Streaming::new(Arc::new(NoTerrain), self.worker_context(), 1);
        self.streaming.paused = true;
        self.reset_client_world(0);
        self.remove_local_player_body();
        // The vehicle went with the level: an id kept here would seat the
        // next login on an entity that is not there.
        self.riding = None;
        // Out of the server's bed: InBedChatScreen goes with the level.
        self.sleeping = None;
        self.sleep_timer = 0;
        self.clear_entities();
        self.score.board = Default::default();
        self.tab_list = Default::default();
        self.border = Default::default();
        self.native_screen.replaced = None;
        self.set_screen(Screen::Playing);
        self.container = None;
        self.clear_lod();
        self.far.first_load = false;
        self.pending_uploads.clear();
        if !transferring {
            self.pending_uploads.shrink_to_fit();
            self.clear_synced_recipes();
            self.ui.registries = Default::default();
            self.creative_screen.invalidate_catalog();
            if !self.options.split_guest {
                horizon_client::lan::conn::forget_shared_frames();
                super::super::lan::sync::forget_server_sources();
                self.server_loot.set(None);
                self.clear_world_parts();
            }
        }
        if let Some(r) = self.renderer.as_mut() {
            // Another server draws with this renderer in a moment: its sections go, the
            // room a world grew stays. Back at the menu the world's memory goes too.
            if transferring {
                r.clear_sections(self.world.layout());
            } else {
                r.release_world_memory(self.world.layout());
            }
        }
        // DisconnectionDetails: what an exception left goes to this screen, or with the world.
        let details = self.disconnect_details.take().unwrap_or_default();
        if transferring {
            return Ok(());
        }
        // The world is gone; a screen is next, not another world. (A transfer keeps its pages:
        // the next connection follows at once and would only commit them again.)
        // The peak's pages, the worldgen bundle and the loot tables go here (#19332).
        self.give_back_memory_after_world_close();
        let saves = std::env::current_dir()?.join("saves");
        let mut title = self
            .new_title(saves.clone())
            .with_user(|| self.options.player_name());
        title.last_server = self.settings.file.string("lastServer");
        title.skip_multiplayer_warning = self.settings.file.bool("skipMultiplayerWarning");
        if single_player && reason.is_none() {
            self.show_title(title);
            self.capture(false);
            return Ok(());
        }
        // `getCurrentServer().isRealm()`: the connection came from Realms.
        let realm = !single_player && self.last_server.realm;
        title.apply_mode(match reason {
            // `ClientCommonPacketListenerImpl.createDisconnectScreen`.
            Some(reason) => horizon_client::title::Mode::Multiplayer(
                horizon_client::multiplayer::Screen::Disconnected {
                    title: ended,
                    reason,
                    retry: None,
                    lines: std::cell::Cell::new(1),
                    back: horizon_client::multiplayer::DisconnectBack::after(single_player, realm),
                    report: details.report,
                    bug_report: details.bug_report,
                },
            ),
            // `Minecraft.disconnectFromWorld`: a Realm's player goes back to
            // `new RealmsMainScreen(new TitleScreen())`, a server's to its list.
            None if realm => horizon_client::title::Mode::Realms(
                horizon_client::realms::Screen::with_saves(Some(saves)),
            ),
            None => horizon_client::title::Mode::Multiplayer(
                horizon_client::multiplayer::Screen::list(&saves),
            ),
        });
        title.disconnected_without_multiplayer();
        self.show_title(title);
        self.capture(false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::native_entity_refs::tests::with_client_game;
    use horizon_client::chunk::{BIOME_STRATEGY, Light, Section, block_strategy, share_uniform};
    use horizon_core::paletted::PalettedContainer;
    use std::sync::Arc;

    #[test]
    #[ignore = "daily"]
    fn leaving_server_clears_changed_pending_and_respects_split_guest_guard() {
        with_client_game(|game| {
            let conditions = horizon_world::conditions::LoadConditions::new(Vec::new());
            let overlay = horizon_world::loot::PackOverlay {
                conditions: &conditions,
                files: &[],
                hidden: &[],
            };
            let install_shared = |game: &mut super::Game<'_>| {
                game.install_live_features();
                let sources = Arc::new(horizon_client::crafting::ResolvedSources::default());
                let sources_weak = Arc::downgrade(&sources);
                super::super::super::lan::sync::install_server_sources(
                    &game.options.resources,
                    &game.res.core.item_data,
                    &overlay,
                    sources,
                );
                horizon_client::chunk::clear_shared_uniform();
                let section = Arc::new(Section {
                    blocks: PalettedContainer::new(block_strategy(), 0x7FFF_5001),
                    biomes: PalettedContainer::new(BIOME_STRATEGY, 1),
                    light: Light::Uniform(0xF0),
                });
                let section_weak = Arc::downgrade(&section);
                share_uniform(&mut [section]);
                (sources_weak, section_weak)
            };

            // Splitscreen guest leaving must run per-client cleanup (changed_pending = false,
            // ui.registries reset) while preserving process-wide/shared caches for P1.
            let (client, _server) = horizon_protocol::connection::Pipe::pair();
            game.connect_local(client, "SplitGuestLeave").unwrap();
            let (sources_weak, section_weak) = install_shared(game);
            game.recipe_tables.changed_pending = true;
            game.ui.registries.permission = 4;
            game.options.split_guest = true;
            game.leave_server(None).unwrap();
            game.options.split_guest = false;

            assert!(
                !game.recipe_tables.changed_pending,
                "changed_pending must be cleared on leave"
            );
            assert_eq!(game.ui.registries.permission, 0);
            assert!(
                game.res.behaviours().live_features().is_some(),
                "split_guest leave must preserve res.behaviours() live features"
            );
            assert!(
                sources_weak.upgrade().is_some(),
                "split_guest leave must preserve SOURCES"
            );
            assert!(
                section_weak.upgrade().is_some(),
                "split_guest leave must preserve chunk::SHARED"
            );

            // Non-guest leaving clears both per-client state and shared caches.
            let (client, _server) = horizon_protocol::connection::Pipe::pair();
            game.connect_local(client, "HostLeave").unwrap();
            let (sources_weak, section_weak) = install_shared(game);
            game.recipe_tables.changed_pending = true;
            game.ui.registries.permission = 4;
            game.leave_server(None).unwrap();

            assert!(
                !game.recipe_tables.changed_pending,
                "changed_pending must stay false after leave_server"
            );
            assert_eq!(game.ui.registries.permission, 0);
            assert!(game.res.behaviours().live_features().is_none());
            assert!(sources_weak.upgrade().is_none());
            assert!(section_weak.upgrade().is_none());
        });
    }
}
