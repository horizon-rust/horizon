//! The `client_block_event` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `Level.blockEvent` as the client receives it (the server's block event packet): block `id` and
    /// `param` happened at block `pos` (a chest or barrel lid's open count is id 1 with the number of
    /// viewers in `param`, a note block, a piston, a bell and a shulker box use it too). Heard before
    /// the client's own copy of the block handles it, which still happens: the hook is a listener, to
    /// add effects of a mod's own beside them (Subtle Effects' bubbles when a chest is opened under
    /// water). Fired for each block event packet, once, only while a mod listens. Client-side. Only
    /// block events that arrive from a server are heard: the integrated server's own lid and piston
    /// animation does not go through a packet. Diverges from upstream: new hook (NeoForge has no
    /// event for it; Java mods mix into `ClientPacketListener.handleBlockEvent`).
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla ClientPacketListener.handleBlockEvent; Java mods mix into it)"
    )]
    fn client_block_event();
}
