//! The `rider_position` hook: declarations the mod API generator reads (see `hooks/mod.rs`).
// catalog-order: append

pub trait Hooks {
    /// A rider of a mod's own entity is about to be placed (`Entity.positionRider`): `vehicle` is that entity's id, `kind` its type and `passenger` the rider's entity id. `position` is where the rider's feet go, and a mod may move it. Fires for players, mobs and other mod entities riding it, each tick and on both sides, with the loop `context` of the side that places the rider: register the mod on both, and keep the listener a pure function of its inputs so the sides agree. It is not asked about riders of vanilla vehicles, nor about armor stands, displays and interactions. Beyond NeoForge: there is no counterpart. API @API:rider_position@.
    #[notes = r#"## Rider position

- **`rider_position(context, vehicle, kind, passenger, position)`**: move where a rider sits on a mod's own entity, for several seats or a higher or lower one. Register on both sides and keep the listener a pure function of its inputs. Vanilla vehicles are not asked about. Beyond NeoForge (no counterpart)."#]
    #[hook(
        side = "both",
        contract = "listen",
        context = "loop",
        cancellable = false,
        target = "horizon_client_lib::motion::native_rider_position",
        neoforge = "none (vanilla Entity.positionRider; NeoForge adds no event for it)"
    )]
    fn rider_position();
}
