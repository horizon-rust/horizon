use super::*;

impl Game<'_> {
    /// The advancement tree is installed and readable (Fabric's
    /// `AdvancementEvents.ALL_LOADED`), after `tags_updated`'s server data
    /// load; `reload` distinguishes a world's first open from `/reload`.
    pub(in crate::game) fn native_advancements_all_loaded(
        &mut self,
        reload: bool,
        ids: Vec<Identifier>,
    ) {
        let phase = self.mod_phase.clone();
        let _reload = phase
            .reloading()
            .expect("advancements notice on its owning thread");
        self.fire_advancements_all_loaded(reload, ids);
    }

    /// Fire `advancements_all_loaded` for the tree in place. With no
    /// listener this does nothing, so an unlistened first open keeps its
    /// asynchronous prefetch untouched. A listened first open joins that
    /// prefetch here, so the tree is installed before mods read it; a
    /// reload's tree is already installed and is read as it stands.
    pub(in crate::game) fn announce_advancements_all_loaded(&mut self, reload: bool) {
        if !mod_api::__private::listened(mod_api::HookId::AdvancementsAllLoaded) {
            return;
        }
        if !reload {
            self.advancement_tree();
        }
        let ids = self
            .adv
            .tree
            .list
            .iter()
            .filter_map(|advancement| mod_api::Identifier::parse(&advancement.id).ok())
            .collect();
        self.native_advancements_all_loaded(reload, ids);
    }
}
