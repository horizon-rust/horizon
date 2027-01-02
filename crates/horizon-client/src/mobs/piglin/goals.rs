use super::*;

pub fn register_piglin(m: &mut Mob) {
    // `AbstractPiglin.<init>`: a piglin's navigation opens doors.
    m.ai.nav.can_open_doors = true;
    let g = &mut m.ai.goals;
    // `PiglinAi` has no `FloatGoal`: a piglin sinks in water.
    // `PiglinAi.initCoreActivity`: `InteractWithDoor.create()`.
    g.add(0, crate::mobs::doors::InteractWithDoor::default());
    g.add(1, Admire);
    g.add(1, AdmireSeen);
    // `PiglinAi.initRetreatActivity`: `SetWalkTargetAwayFrom.entity(AVOID_TARGET, 1.0, 12, true)`.
    g.add(2, WalkAway::retreat(1.0, 12.0, true));
    // Registered before the spawn weapon is equipped, so the goal checks the
    // held item itself (it only starts while a crossbow is in the main hand).
    g.add(3, crate::mobs::illager::crossbow_goal(1.0, 8.0));
    g.add(3, BackUpIfTooClose);
    // `PiglinAi.initFightActivity`: the spear behaviours come before the melee
    // one, which is `create(20)`.
    g.add(3, crate::mobs::spear_use::PiglinSpear::new());
    g.add(
        3,
        crate::mobs::spear_use::NoMeleeWithSpear(FightMelee::default()),
    );
    g.add(4, NotRiding(PiglinAvoidRepellent));
    g.add(4, GoToWantedItem);
    g.add(4, Celebrate);
    // `PiglinAi.createIdleMovementBehaviors`.
    g.add(
        5,
        IdleMovement::new(
            m.id,
            [
                (IdleBehaviour::stroll(0.6), 2),
                (visit(Species::Piglin), 2),
                (walk_to_look_target(0.6, true), 2),
                (IdleBehaviour::DoNothing, 1),
            ],
        )
        .named("IdleMovement")
        .while_in(idle_or_avoid),
    );
    g.add(5, LookAtLoved);
    g.add(6, LookAtPlayer::new(8.0));
    g.add(7, RandomLookAround::default());
    // No `alert()`: `piglin_hurt` calls the others (`PiglinAi.broadcastAngerTarget`),
    // and only the adults. A baby never fights a player.
    let mut hurt = HurtByTarget::new();
    hurt.ignore = vec![Species::Piglin, Species::PiglinBrute];
    m.ai.targets.add(1, hurt);
    // `PiglinAi.findNearestValidAttackTarget`, in its order: the `ANGRY_AT`
    // mob or player and the universal-anger player, then a nemesis, then a
    // player not wearing gold.
    m.ai.targets.add(2, AngryTarget::new(piglin_angry_branch));
    m.ai.targets.add(3, NemesisTarget::new());
    m.ai.targets
        .add(4, NearestTarget::player(true).when(piglin_gold_less_player));
    m.ai.targets.add(5, HuntHoglin::default());
    delay_sensors(m);
}
/// `StartHuntingHoglin`: an adult piglin that is not angry, has not hunted
/// recently and sees no adult piglin that has, goes for the nearest adult
/// hoglin it sees; then it and the adult piglins near it wait before the next
/// hunt, and the others join in (`broadcastAngerTarget`).
#[derive(Clone, Debug)]
pub(super) struct HuntHoglin {
    pub(super) found: Option<u32>,
    pub(super) st: TargetState,
}
impl Default for HuntHoglin {
    fn default() -> Self {
        let mut st = TargetState::default();
        st.unseen_memory = 60;
        Self { found: None, st }
    }
}
impl Goal for HuntHoglin {
    goal_clone!();
    fn flags(&self) -> u8 {
        TARGET
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        if m.is_baby()
            || m.extra.piglin.hunted_recently()
            || m.extra.anger > 0
            || m.ai.target.is_some()
            || m.extra.piglin.activity == Activity::Avoid
            || m.extra.piglin.cannot_hunt
        {
            return false;
        }
        let range = m.attrs.follow_range;
        let pos = Vec3::new(m.position.x, m.eye_y(), m.position.z);
        let id = m.id;
        // A gold farm holds no hoglin at all: the crowd of piglins is asked only when there is
        // one to hunt, and only hoglins are `huntable`.
        let hoglin = &[Species::Hoglin];
        if cx
            .w
            .nearest_species(pos, range, hoglin, |s| s.huntable)
            .is_none()
        {
            return false;
        }
        if cx.w.any_nearby(pos, range, |s| {
            s.id != id && s.species == Species::Piglin && !s.baby && s.hunted_recently
        }) {
            return false;
        }
        // PiglinSpecificSensor: only a hoglin that `canBeHunted`.
        self.found =
            cx.w.nearest_species(pos, range, hoglin, |s| {
                s.huntable
                    && m.distance_sqr(s.position) <= range * range
                    && m.sees(cx.w, Who::Mob(s.id))
            })
            .map(|s| s.id);
        self.found.is_some()
    }
    fn can_continue(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        target_continue(&mut self.st, true, m, cx)
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        let Some(hoglin) = self.found else { return };
        let crate::mobs::TargetChange::Set(Some(target)) =
            cx.w.change_target(m, true, Some(Who::Mob(hoglin)))
        else {
            return;
        };
        m.ai.target = Some(target);
        // `StartHuntingHoglin`: `setAngerTarget` on the hoglin (which also
        // bars the next hunt while the anger stands, like `ANGRY_AT`).
        let target_species = match target {
            Who::Mob(id) => cx.w.seen(id).map(|s| s.species),
            Who::Player => None,
        };
        set_anger_target(
            m,
            target,
            (target_species == Some(Species::Hoglin)).then(|| cx.level.random()),
        );
        // StartHuntingHoglin explicitly renews the hunter's wait after
        // setAngerTarget, then broadcasts anger before renewing visible adults.
        dont_hunt_for_a_while(m, cx.level.random());
        let Who::Mob(hoglin) = target else { return };
        for &mob in &m.extra.piglin.nearby_adults {
            if cx.w.seen(mob).is_some_and(|s| {
                s.alive
                    && s.species == Species::Piglin
                    && !s.cannot_hunt
                    && recipient_attackable(s, cx.w, target)
            }) {
                cx.events.push(MobEvent::HuntHoglin {
                    mob,
                    target: hoglin,
                });
            }
        }
        for &mob in &m.extra.piglin.adults {
            cx.events.push(MobEvent::PiglinHuntWait { mob });
        }
    }
    fn stop(&mut self, m: &mut Mob, cx: &mut Cx) {
        if let crate::mobs::TargetChange::Set(target) = cx.w.change_target(m, true, None) {
            m.ai.target = target;
        }
    }
}
pub fn register_brute(m: &mut Mob) {
    delay_sensors(m);
    let g = &mut m.ai.goals;
    // `PiglinBruteAi` has no `FloatGoal`: a brute sinks in water.
    // `PiglinBruteAi.initFightActivity`: `MeleeAttack.create(20)` plain.
    // Its holding-a-usable-non-melee-weapon test asks
    // `Mob.canUseNonMeleeWeapon`, false on `Mob` and never overridden by
    // `PiglinBrute` (only `Piglin` overrides it), so no weapon test applies
    // to a brute, crossbow in hand or not.
    g.add(2, FightMelee::default());
    // `PiglinBruteAi.createIdleMovementBehaviors`: the strolls about `HOME`
    // keep a brute near the spot `initMemories` remembered for it.
    g.add(
        5,
        IdleMovement::new(
            m.id,
            [
                (IdleBehaviour::stroll(0.6), 2),
                (visit(Species::Piglin), 2),
                (visit(Species::PiglinBrute), 2),
                (IdleBehaviour::StrollToHome(0.6), 2),
                (IdleBehaviour::StrollAroundHome(0.6), 2),
                (IdleBehaviour::DoNothing, 1),
            ],
        )
        .while_in(idle_or_avoid),
    );
    g.add(6, LookAtPlayer::new(8.0));
    // No `alert()`: `PiglinBruteAi.wasHurtBy` (`maybeRetaliate`, in
    // `before_goals`) calls the piglins and brutes of `NEARBY_ADULT_PIGLINS`
    // itself; a species-only alert here would duplicate that for brutes
    // and miss the piglins. The goal still takes the attacker as target.
    let mut hurt = HurtByTarget::new();
    hurt.ignore = vec![Species::Piglin, Species::PiglinBrute];
    m.ai.targets.add(1, hurt);
    // `PiglinBruteAi.findNearestValidAttackTarget`, in its order: the
    // `ANGRY_AT` mob or player, then the nearest visible attackable player,
    // then a nemesis (a wither skeleton or the wither).
    m.ai.targets.add(2, AngryTarget::new(brute_angry_branch));
    m.ai.targets
        .add(3, NearestTarget::player(true).when(brute_player_gate));
    m.ai.targets.add(
        4,
        NearestTarget::species(&[Species::WitherSkeleton, Species::Wither], true)
            .when(brute_nemesis_gate),
    );
}
/// `PiglinBruteAi.HOME_CLOSE_ENOUGH_DISTANCE`: how near home the walk target
/// counts as arrived.
pub(super) const HOME_CLOSE_ENOUGH: i32 = 2;
/// Whether the activity is one that holds `createIdleMovementBehaviors`.
fn idle_or_avoid(m: &Mob) -> bool {
    matches!(m.extra.piglin.activity, Activity::Idle | Activity::Avoid)
}
fn visit(species: Species) -> IdleBehaviour {
    IdleBehaviour::Walk(Box::new(BruteVisit::new(species)))
}
fn walk_to_look_target(speed: f64, loved_gate: bool) -> IdleBehaviour {
    IdleBehaviour::Walk(Box::new(WalkToLookTarget::new(speed, loved_gate)))
}

/// `SetWalkTargetFromLookTarget.create(speed, 3)` of the piglin, hoglin, zoglin
/// and allay idle movement behaviours: walk toward the nearest visible entity
/// within 8 blocks, 6 for an allay (the look target `SetEntityLookTarget` / `...Sometimes` picks),
/// unless already within 3 of it. The piglin form is gated on not seeing a
/// player holding a loved item; the hoglin form is not.
#[derive(Clone, Debug)]
pub(in crate::mobs) struct WalkToLookTarget {
    pub(super) speed: f64,
    /// How far the look behaviour sees.
    pub(super) range: f64,
    pub(super) loved_gate: bool,
    pub(super) target: Option<Who>,
    /// The block the current walk targets (the look target's, refreshed in
    /// `tick` when it moves more than 2 blocks, as `MoveToTargetSink` does).
    pub(super) target_block: Option<[i32; 3]>,
    /// `CANT_REACH_WALK_TARGET_SINCE` back-off: the game time before which a
    /// failed path search is not retried (by a random 0..39 ticks).
    pub(super) next_ok: i64,
}
impl WalkToLookTarget {
    pub(in crate::mobs) fn new(speed: f64, loved_gate: bool) -> Self {
        Self {
            speed,
            range: 8.0,
            loved_gate,
            target: None,
            target_block: None,
            next_ok: 0,
        }
    }
    pub(in crate::mobs) fn within(mut self, range: f64) -> Self {
        self.range = range;
        self
    }
    pub(super) fn block_of(at: Vec3) -> [i32; 3] {
        [
            at.x.floor() as i32,
            at.y.floor() as i32,
            at.z.floor() as i32,
        ]
    }
    pub(super) fn manhattan(a: [i32; 3], b: [i32; 3]) -> i32 {
        (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs()
    }
    pub(super) fn at(who: Who, cx: &Cx) -> Option<Vec3> {
        match who {
            Who::Player => cx.w.selected_player().map(|p| p.position),
            Who::Mob(id) => cx.w.seen(id).map(|s| s.position),
        }
    }
}
impl Goal for WalkToLookTarget {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        let (idle, sees_loved) = {
            let b = &m.extra.piglin;
            (b.activity == Activity::Idle, b.sees_loved)
        };
        if !idle || (self.loved_gate && sees_loved) {
            self.target = None;
            return false;
        }
        if cx.w.game_time < self.next_ok {
            return false;
        }
        // `living_near` is nearest-first, as the look behaviour's search is:
        // the nearest visible entity within 8 blocks is the look target, and
        // the close-enough gate below applies to it alone.
        let mut nearest = None;
        for who in living_near(m, cx.w) {
            let at = match who {
                Who::Player => cx.w.selected_player().map(|p| p.position),
                Who::Mob(id) => cx.w.seen(id).map(|s| s.position),
            };
            let Some(at) = at else { continue };
            if m.distance_sqr(at) > self.range * self.range {
                continue;
            }
            if visible(m, cx.w, who) {
                nearest = Some((who, at));
                break;
            }
        }
        let Some((who, at)) = nearest else {
            self.target = None;
            return false;
        };
        if m.distance_sqr(at) <= 3.0 * 3.0 {
            self.target = None;
            return false;
        }
        let block = Self::block_of(at);
        // Within the path's arrival tolerance (block-Manhattan) the path
        // would be just the current node: refuse it up front.
        if Self::manhattan(Self::block_of(m.position), block) <= 3 {
            self.target = None;
            return false;
        }
        m.ai.pending_path = m.create_path_to(cx.w, block, 3);
        match &m.ai.pending_path {
            Some(path) if path.nodes.len() > 1 => {
                self.target = Some(who);
                self.target_block = Some(block);
                true
            }
            // No path, or only the starting node: back off a random 0..39
            // ticks instead of re-searching every selector tick.
            _ => {
                self.next_ok =
                    cx.w.game_time + i64::from(cx.level.random().next_int_bound(40).unwrap_or(0));
                m.ai.pending_path = None;
                false
            }
        }
    }
    fn can_continue(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        // `MoveToTargetSink.reachedTarget`: Manhattan blocks to the walk
        // target, with no cap on how far the target may meanwhile be.
        !m.ai.nav.is_done()
            && self.target_block.is_some_and(|pos| {
                !crate::mobs::brain::WalkTarget::new(pos, self.speed, 3).reached(m)
            })
            && self.target.is_some_and(|who| Self::at(who, cx).is_some())
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        let path = m.ai.pending_path.take();
        m.nav_move_to_path(cx.w, path, self.speed);
    }
    fn tick(&mut self, m: &mut Mob, cx: &mut Cx) {
        // `MoveToTargetSink` re-paths when the target moved more than 2
        // blocks from the walk target it is following.
        let Some(who) = self.target else { return };
        let Some(at) = Self::at(who, cx) else {
            return;
        };
        let block = Self::block_of(at);
        if self
            .target_block
            .is_some_and(|from| Self::manhattan(from, block) > 2)
            && let Some(path) = m.create_path_to(cx.w, block, 3)
        {
            m.nav_move_to_path(cx.w, Some(path), self.speed);
            self.target_block = Some(block);
        }
    }
    fn stop(&mut self, m: &mut Mob, _: &mut Cx) {
        self.target = None;
        self.target_block = None;
        m.nav_stop();
    }
}

/// `InteractWith.of(type, 8, INTERACTION_TARGET, 0.6, 2)` of
/// `PiglinBruteAi.createIdleMovementBehaviors`: the brute walks over to the
/// nearest visible mob of the given kind within 8 blocks, at speed 0.6, and
/// counts itself arrived within 2 blocks of it. (Vanilla also remembers the
/// target in `INTERACTION_TARGET` for the look behaviour; stopping at
/// arrival is the movement this goal drives.)
#[derive(Clone, Debug)]
pub(super) struct BruteVisit {
    pub(super) species: Species,
    pub(super) target: Option<u32>,
}
impl BruteVisit {
    pub(super) fn new(species: Species) -> Self {
        Self {
            species,
            target: None,
        }
    }
}
impl Goal for BruteVisit {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        // `living_near` is nearest-first, as the behaviour's search is: the
        // nearest visible mob of the kind within 8 blocks is the target, and
        // the arrival gates below apply to it alone.
        let mut nearest = None;
        for who in living_near(m, cx.w) {
            let Who::Mob(id) = who else { continue };
            let Some(seen) = cx.w.seen(id) else { continue };
            if seen.species != self.species || m.distance_sqr(seen.position) > 8.0 * 8.0 {
                continue;
            }
            if visible(m, cx.w, who) {
                nearest = Some((id, seen.position));
                break;
            }
        }
        let Some((id, at)) = nearest else {
            self.target = None;
            return false;
        };
        let block = [
            at.x.floor() as i32,
            at.y.floor() as i32,
            at.z.floor() as i32,
        ];
        // Already within 2 blocks, or within the path's arrival tolerance
        // (block-Manhattan, as the pathfinder measures it): starting would
        // accept a one-node path that goes nowhere and restart every tick.
        let from = [
            m.position.x.floor() as i32,
            m.position.y.floor() as i32,
            m.position.z.floor() as i32,
        ];
        let manhattan =
            (block[0] - from[0]).abs() + (block[1] - from[1]).abs() + (block[2] - from[2]).abs();
        if m.distance_sqr(at) <= 2.0 * 2.0 || manhattan <= HOME_CLOSE_ENOUGH {
            self.target = None;
            return false;
        }
        m.ai.pending_path = m.create_path_to(cx.w, block, HOME_CLOSE_ENOUGH);
        if m.ai.pending_path.is_none() {
            return false;
        }
        self.target = Some(id);
        true
    }
    fn can_continue(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        !m.ai.nav.is_done()
            && self.target.is_some_and(|id| {
                cx.w.seen(id)
                    .is_some_and(|s| m.distance_sqr(s.position) > 2.0 * 2.0)
            })
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        let path = m.ai.pending_path.take();
        m.nav_move_to_path(cx.w, path, 0.6);
    }
    fn stop(&mut self, m: &mut Mob, _: &mut Cx) {
        m.nav_stop();
    }
}

/// `AdultSensor` and `HoglinAi.initIdleActivity`'s
/// `BabyFollowAdult.create(ADULT_FOLLOW_RANGE, 0.6F)`: a baby with no walk
/// target follows the nearest adult hoglin in sight that is 5 to 17 blocks
/// away, at 0.6, until it is within 4.
#[derive(Clone, Debug, Default)]
pub(super) struct BabyFollowAdult {
    pub(super) adult: Option<u32>,
    /// The block the current walk targets (the adult's, refreshed in `tick`
    /// when it moves more than 2 blocks, as `MoveToTargetSink` does).
    pub(super) target_block: Option<[i32; 3]>,
}
/// `HoglinAi.ADULT_FOLLOW_RANGE = UniformInt.of(5, 16)` and
/// `SPEED_MULTIPLIER_WHEN_FOLLOWING_ADULT`.
pub(super) const ADULT_FOLLOW_MIN: f64 = 5.0;
pub(super) const ADULT_FOLLOW_MAX: f64 = 16.0;
pub(super) const ADULT_FOLLOW_SPEED: f64 = 0.6;
/// `closerThan(adult, maxInclusive + 1) && !closerThan(adult, minInclusive)`.
pub(super) fn in_adult_follow_range(d_sqr: f64) -> bool {
    (ADULT_FOLLOW_MIN * ADULT_FOLLOW_MIN..(ADULT_FOLLOW_MAX + 1.0) * (ADULT_FOLLOW_MAX + 1.0))
        .contains(&d_sqr)
}
impl BabyFollowAdult {
    /// `NEAREST_VISIBLE_ADULT` (`AdultSensor`): the first of the visible adult
    /// hoglins `hoglin_sense` stored (`NEAREST_VISIBLE_ADULT_HOGLINS`), which
    /// are nearest first.
    pub(super) fn nearest_adult(m: &Mob) -> Option<u32> {
        m.extra.piglin.adults.first().copied()
    }
    pub(super) fn target(&self, m: &Mob, cx: &Cx) -> Option<([f64; 3], f64)> {
        let s = cx.w.seen(self.adult?)?;
        Some((
            [s.position.x, s.position.y, s.position.z],
            m.distance_sqr(s.position),
        ))
    }
}
impl Goal for BabyFollowAdult {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE | LOOK
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        if !m.is_baby() || m.extra.piglin.activity != Activity::Idle || !m.ai.nav.is_done() {
            return false;
        }
        self.adult = Self::nearest_adult(m);
        self.target(m, cx)
            .is_some_and(|(_, d)| in_adult_follow_range(d))
    }
    fn can_continue(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        m.is_baby()
            && m.extra.piglin.activity == Activity::Idle
            && !m.ai.nav.is_done()
            && self
                .target(m, cx)
                .is_some_and(|(_, d)| d > (ADULT_FOLLOW_MIN - 1.0) * (ADULT_FOLLOW_MIN - 1.0))
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        if let Some((at, _)) = self.target(m, cx) {
            m.nav_move_to_entity(cx.w, at, ADULT_FOLLOW_MIN as i32 - 1, ADULT_FOLLOW_SPEED);
            self.target_block = Some(WalkToLookTarget::block_of(Vec3::new(at[0], at[1], at[2])));
        }
    }
    fn stop(&mut self, m: &mut Mob, _cx: &mut Cx) {
        m.nav_stop();
        self.adult = None;
        self.target_block = None;
    }
    fn every_tick(&self) -> bool {
        true
    }
    fn tick(&mut self, m: &mut Mob, cx: &mut Cx) {
        let Some(s) = self.adult.and_then(|a| cx.w.seen(a)) else {
            return;
        };
        let at = [s.position.x, s.position.y, s.position.z];
        m.look_at([at[0], s.eye_y, at[2]]);
        let block = WalkToLookTarget::block_of(s.position);
        // `MoveToTargetSink` re-paths when the walk target moved more than
        // 2 blocks (squared block distance > 4) from the one last followed.
        if self.target_block.is_some_and(|from| {
            from.into_iter()
                .zip(block)
                .map(|(a, b)| (f64::from(a) - f64::from(b)).powi(2))
                .sum::<f64>()
                > 4.0
        }) && m.nav_move_to_entity(cx.w, at, ADULT_FOLLOW_MIN as i32 - 1, ADULT_FOLLOW_SPEED)
        {
            self.target_block = Some(block);
        }
    }
}

/// The idle movement `RunOne` that `HoglinAi` and `Zoglin` share.
fn hoglin_idle_movement() -> [(IdleBehaviour, i32); 3] {
    [
        (IdleBehaviour::stroll(0.4), 2),
        (walk_to_look_target(0.4, false), 2),
        (IdleBehaviour::DoNothing, 1),
    ]
}
pub fn register_hoglin(m: &mut Mob) {
    delay_sensors(m);
    let g = &mut m.ai.goals;
    // `HoglinAi.initCoreActivity` has only the look and move sinks: no `FloatGoal`.
    // `HoglinAi.initRetreatActivity`: `SetWalkTargetAwayFrom.entity(AVOID_TARGET, 1.3, 15, false)`.
    g.add(1, WalkAway::retreat(1.3, 15.0, false));
    // HoglinAi: MeleeAttack.create(40) for adults, 15 for babies, in the
    // fight activity. Its `ATTACK_COOLING_DOWN` lives 40 brain ticks and
    // `MemorySlot.tick` erases it on the 41st, so hits come 41 (16) apart.
    g.add(2, InFight(melee_attack_by_age(40, 15)));
    g.add(3, NotRetreating(crate::mobs::goals::Breed::new(1.0)));
    g.add(3, HoglinAvoidRepellent);
    // `HoglinAi.initIdleActivity`: an adult keeps away from the nearest adult
    // piglin it sees, `SetWalkTargetAwayFrom.entity(NEAREST_VISIBLE_ADULT_PIGLIN, 0.4, 8, false)`.
    g.add(3, WalkAway::adult_piglin(0.4, 8.0, false));
    // `HoglinAi.initIdleActivity`: `BabyFollowAdult.create(ADULT_FOLLOW_RANGE, 0.6F)`.
    g.add(4, BabyFollowAdult::default());
    // `HoglinAi.createIdleMovementBehaviors`.
    g.add(
        5,
        IdleMovement::new(m.id, hoglin_idle_movement())
            .named("IdleMovement")
            .while_in(idle_or_avoid),
    );
    g.add(6, LookAtPlayer::new(8.0));
    // The retaliation's broadcast is `hoglin_hurt`'s (`HoglinAi.broadcastAttackTarget`), not an alert.
    m.ai.targets.add(1, HurtByTarget::new());
    // `HoglinAi.findNearestValidAttackTarget`: nothing while pacified or
    // breeding, and `StartAttacking` is not in the retreat activity.
    m.ai.targets.add(
        2,
        NearestTarget::player(true).when(|m, _| hoglin_seeks_player(m)),
    );
}
pub fn register_zoglin(m: &mut Mob) {
    let g = &mut m.ai.goals;
    // `Zoglin` registers no `FloatGoal` either: it sinks in water.
    // `Zoglin.initFightActivity`: `create(40)` for adults, 15 for babies.
    g.add(2, melee_attack_by_age(40, 15));
    // `Zoglin.initIdleActivity`.
    g.add(
        5,
        IdleMovement::new(m.id, hoglin_idle_movement()).while_in(idle_or_avoid),
    );
    g.add(6, LookAtPlayer::new(8.0));
    m.ai.targets.add(1, HurtByTarget::new());
    m.ai.targets.add(2, NearestTarget::player(true));
    // Zoglin.isTargetable: anything but creepers and other zoglins.
    m.ai.targets.add(
        3,
        NearestTarget::new(
            Prey::Filter(|s| !matches!(s.species, Species::Creeper | Species::Zoglin)),
            true,
        )
        .interval(10),
    );
}
/// `SetWalkTargetAwayFrom.pos(NEAREST_REPELLENT, 1.0, 8, true)` of the hoglin's
/// idle activity: closer than 8 blocks to a repellent, walk away from it.
#[derive(Clone, Debug)]
pub(super) struct HoglinAvoidRepellent;
impl Goal for HoglinAvoidRepellent {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        let Some(r) = m.extra.repellent else {
            return false;
        };
        // The idle activity's behaviour: not in the retreat.
        if m.extra.piglin.activity == Activity::Avoid {
            return false;
        }
        // Vec3.atBottomCenterOf.
        let avoid = [
            f64::from(r[0]) + 0.5,
            f64::from(r[1]),
            f64::from(r[2]) + 0.5,
        ];
        if m.distance_sqr(Vec3::new(avoid[0], avoid[1], avoid[2])) >= 64.0 {
            return false;
        }
        for _ in 0..10 {
            if let Some(p) = m.land_random_pos_away(cx.w, 16, 7, avoid) {
                let at = [
                    p[0].floor() as i32,
                    p[1].floor() as i32,
                    p[2].floor() as i32,
                ];
                m.ai.pending_path = m.create_path_to(cx.w, at, 0);
                return m.ai.pending_path.is_some();
            }
        }
        false
    }
    fn can_continue(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
        !m.ai.nav.is_done()
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        let path = m.ai.pending_path.take();
        m.nav_move_to_path(cx.w, path, 1.0);
    }
}
/// `PiglinAi.avoidRepellent`: `SetWalkTargetAwayFrom.pos(NEAREST_REPELLENT, 1.0, 8, false)`
/// of the idle activity. Closer than 8 blocks to a repellent and not walking
/// anywhere, walk away from it.
#[derive(Clone, Debug)]
pub(super) struct PiglinAvoidRepellent;
impl Goal for PiglinAvoidRepellent {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        let Some(r) = m.extra.repellent else {
            return false;
        };
        // The idle and celebrate activities: not fighting, admiring or
        // retreating, and no walk target yet.
        if m.ai.target.is_some()
            || m.extra.using_item > 0
            || m.extra.piglin.activity == Activity::Avoid
            || !m.ai.nav.is_done()
        {
            return false;
        }
        // Vec3.atBottomCenterOf.
        let avoid = [
            f64::from(r[0]) + 0.5,
            f64::from(r[1]),
            f64::from(r[2]) + 0.5,
        ];
        if m.distance_sqr(Vec3::new(avoid[0], avoid[1], avoid[2])) >= 64.0 {
            return false;
        }
        for _ in 0..10 {
            if let Some(p) = m.land_random_pos_away(cx.w, 16, 7, avoid) {
                let at = [
                    p[0].floor() as i32,
                    p[1].floor() as i32,
                    p[2].floor() as i32,
                ];
                m.ai.pending_path = m.create_path_to(cx.w, at, 0);
                return m.ai.pending_path.is_some();
            }
        }
        false
    }
    fn can_continue(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
        !m.ai.nav.is_done()
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        let path = m.ai.pending_path.take();
        m.nav_move_to_path(cx.w, path, 1.0);
    }
}
/// `PiglinAi.isPlayerHoldingLovedItem`: the idle and celebrate activities'
/// `SetEntityLookTarget.create(.., 14.0)` and the ride activity's, with 8.0,
/// turn to look at the player in sight within that many blocks who holds gold.
#[derive(Clone, Debug)]
pub(super) struct LookAtLoved;
impl LookAtLoved {
    /// The eye of the player to watch, if there is one.
    pub(super) fn watched(m: &mut Mob, cx: &mut Cx) -> Option<[f64; 3]> {
        let range_sqr = match m.extra.piglin.activity {
            Activity::Idle | Activity::Celebrate => 196.0,
            Activity::Ride => 64.0,
            _ => return None,
        };
        let p = cx.w.selected_player()?;
        if !holds_loved(cx.w, p) || m.distance_sqr(p.position) > range_sqr {
            return None;
        }
        let eye = p.eye;
        let range = m.attrs.follow_range;
        m.can_see_player(cx.w, range).then_some(eye)
    }
}
impl Goal for LookAtLoved {
    goal_clone!();
    fn flags(&self) -> u8 {
        LOOK
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        Self::watched(m, cx).is_some()
    }
    fn every_tick(&self) -> bool {
        true
    }
    fn tick(&mut self, m: &mut Mob, cx: &mut Cx) {
        if let Some(eye) = Self::watched(m, cx) {
            m.look_at(eye);
        }
    }
}
/// Admiring a gold item held in the off hand: stand and look at it.
#[derive(Clone, Debug)]
pub(super) struct Admire;
/// `initAdmireItemActivity` for an item only seen: the idle and fight behaviours
/// stand by while `GoToWantedItem` (the game sets the point) walks to it.
#[derive(Clone, Debug)]
pub(super) struct AdmireSeen;
impl Goal for AdmireSeen {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE | LOOK
    }
    fn can_use(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
        m.extra.piglin.seen_admire > 0 && m.extra.off_hand_id().is_none()
    }
    fn every_tick(&self) -> bool {
        true
    }
    fn tick(&mut self, m: &mut Mob, cx: &mut Cx) {
        if let Some(p) = m.extra.point
            && m.ai.nav.is_done()
        {
            m.nav_move_to(cx.w, p, 1.0);
        }
    }
}
impl Goal for Admire {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE | LOOK
    }
    fn can_use(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
        m.extra.using_item > 0 && m.extra.off_hand_id().is_some()
    }
    fn start(&mut self, m: &mut Mob, _: &mut Cx) {
        m.nav_stop();
    }
}
/// The celebrate activity: `GoToTargetLocation` on the spot a killed target
/// fell (within 2 blocks, or 4 and slower while dancing).
#[derive(Clone, Debug)]
pub(super) struct Celebrate;
impl Celebrate {
    pub(super) fn walk(m: &mut Mob, cx: &mut Cx) {
        let Some(at) = m.extra.home else { return };
        let (close, speed) = if m.extra.scratch[0] > 0 {
            (4.0, 0.6)
        } else {
            (2.0, 1.0)
        };
        let center = Vec3::new(
            f64::from(at[0]) + 0.5,
            f64::from(at[1]),
            f64::from(at[2]) + 0.5,
        );
        if m.distance_sqr(center) >= close * close {
            m.nav_move_to(cx.w, [center.x, center.y, center.z], speed);
        }
    }
}
impl Goal for Celebrate {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE
    }
    fn can_use(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
        m.extra.scratch[1] > 0 && m.extra.home.is_some() && m.extra.using_item == 0
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        Self::walk(m, cx);
    }
    fn tick(&mut self, m: &mut Mob, cx: &mut Cx) {
        if m.ai.nav.is_done() {
            Self::walk(m, cx);
        }
    }
}
/// `GoToWantedItem`: walk to the gold the game spotted.
#[derive(Clone, Debug)]
pub(super) struct GoToWantedItem;
impl Goal for GoToWantedItem {
    goal_clone!();
    fn flags(&self) -> u8 {
        MOVE
    }
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        let Some(p) = m.extra.point else {
            return false;
        };
        m.extra.using_item == 0 && m.nav_move_to(cx.w, p, 1.0)
    }
    fn can_continue(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
        m.extra.point.is_some() && !m.ai.nav.is_done()
    }
    fn stop(&mut self, m: &mut Mob, _: &mut Cx) {
        m.extra.point = None;
    }
}
