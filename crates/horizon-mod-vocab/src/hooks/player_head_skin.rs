//! The `player_head_skin` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The skin a player head of `profile` is drawn with, asked wherever one is drawn: as an item
    /// (slots, the hand, dropped, framed, worn) and as a placed head block. `profile` is what the
    /// head's `minecraft:profile` carries: its name (empty if none), its id (the offline one of the
    /// name when it has none) and its properties, such as `textures`. A head with no profile isn't
    /// asked about. Set `texture` to an existing 64x64 dynamic texture, as for
    /// `resolve_player_skin`; `None`, or a texture that is missing or of another size, keeps the
    /// head's own. Drawing only: the stack, the block and what the server sees are unchanged.
    /// Asked each time a head is drawn, which is at least once a frame for a head on screen, so
    /// cache the answer and keep the listener cheap. A head given a skin draws no resource-pack
    /// (CIT) enchantment glint wherever it is drawn. Client-side.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla PlayerSkinRenderCache)",
        cancellable = false
    )]
    fn player_head_skin();
}
