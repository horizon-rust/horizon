//! The `player_motion` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The player's movement tick is about to travel (`LivingEntity.tickEffects` and `LocalPlayer.aiStep`, before `LivingEntity.travel`): the point where Java mods set `Entity.setDeltaMovement`, `setOnGround`, reset `fallDistance` or call `jumpFromGround` for an active effect (Let's Do Vinery's climbing, water walker, lava walker and double jump effects; Brewery's drunk stagger). `effects` are the player's active effects as namespaced ids (`minecraft:speed`, `vinery:water_walker`), `amplifiers` and `durations` (remaining ticks, -1 for infinite) in the same order. The facts are the player's state before the move: `horizontal_collision`, `jumping` (the jump key is held), `jump_started` (it went down this tick), `sneaking`, `flying`, `on_climbable`, `in_water`, `in_lava`, `age` (ticks lived, an entropy source for a stagger), and the fluid at `Entity.getOnPos` (`fluid_below`) and at `new BlockPos((int) (x + vx), (int) (y + vy), (int) (z + vz))` (`fluid_ahead`, the truncating cast included): `minecraft:water`, `minecraft:lava` or empty. A mod may replace `velocity` (blocks a tick; a component that is not finite or lies outside +-64 refuses the whole replacement), set `on_ground` (starts as the player's), set `reset_fall_distance`, and set `jump` to run `Player.jumpFromGround` (jump power, sprint boost, statistics and exhaustion; not while flying). Fires on both sides, on the client's replayed ticks too, with the loop `context` of the side that ticks the player: register the mod on both and keep the listener's state per entity. Beyond NeoForge: Java mods set the delta movement in a tick event or mix into `LocalPlayer.aiStep`. Diverges from upstream: new hook.
    #[notes = r#"## Player motion

- **`player_motion(context, entity, effects, amplifiers, durations, horizontal_collision, jumping, jump_started, sneaking, flying, on_climbable, in_water, in_lava, age, fluid_below, fluid_ahead, velocity, on_ground, reset_fall_distance, jump)`**: once per player movement tick, before travel. Effect-driven movement is the use: `effects`, `amplifiers` and `durations` are the player's active effects. Edit `velocity` (climb a wall on `horizontal_collision`, float on `fluid_below`, a stagger from `age`), set `on_ground` or `reset_fall_distance`, or set `jump` for a second jump in the air. It fires on both sides and on the client's replayed ticks with the loop `context` (see [The loop context](#the-loop-context)), so a mod registers on both and keeps per-entity state (a jump counter) tolerant of a replayed tick. With no listener nothing is built and the cost is one `listened` branch a tick. Diverges from upstream: new hook."#]
    #[hook(
        side = "both",
        contract = "listen",
        context = "loop",
        cancellable = false,
        version = 2,
        target = "horizon_client_lib::motion::native_player_motion",
        neoforge = "none (Java mods set Entity.setDeltaMovement in a tick event or mix into LocalPlayer.aiStep)"
    )]
    fn player_motion(
        context: &LoopContext,
        entity: u32,
        effects: &[String],
        amplifiers: &[i32],
        durations: &[i32],
        horizontal_collision: bool,
        jumping: bool,
        jump_started: bool,
        sneaking: bool,
        flying: bool,
        on_climbable: bool,
        in_water: bool,
        in_lava: bool,
        age: u32,
        fluid_below: &str,
        fluid_ahead: &str,
        velocity: &mut [f64; 3],
        on_ground: &mut bool,
        reset_fall_distance: &mut bool,
        jump: &mut bool,
    );
}
