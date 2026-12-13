//! Read-only live borrows of living entity storage, shared by `LivingRef` reads and damage-hook
//! views (`HitHost::victim`, `HitHost::causing`).

/// Extra player fields that live on `Game` outside `PlayerMotion`, lent alongside `DamageLevel`
/// during a player hit.
#[derive(Clone, Copy)]
pub struct PlayerHitExtra<'a> {
    pub uuid: Option<u128>,
    pub effects: Option<&'a crate::effects::PlayerEffects>,
    pub main_hand: Option<&'a crate::items::ItemStack>,
    pub off_hand: Option<&'a crate::items::ItemStack>,
    pub attachments: Option<&'a horizon_mod_runtime::attachments::Attachments>,
}

/// Read-only live borrow of a player's storage (acting player or guest).
#[derive(Clone, Copy)]
pub struct PlayerBody<'a> {
    pub entity_id: i32,
    pub uuid: Option<u128>,
    pub health: f32,
    pub absorption: f32,
    pub attributes: Option<&'a crate::health::Attributes>,
    pub effects: Option<&'a crate::effects::PlayerEffects>,
    pub main_hand: Option<&'a crate::items::ItemStack>,
    pub off_hand: Option<&'a crate::items::ItemStack>,
    pub attachments: Option<&'a horizon_mod_runtime::attachments::Attachments>,
}

/// Read-only live borrow of an armor stand or the ender dragon.
#[derive(Clone, Copy)]
pub struct SimpleBody<'a> {
    pub entity_id: i32,
    pub health: f32,
    pub max_health: f32,
    pub live: &'a crate::living_attributes::LivingAttributes,
    pub equipment: &'a horizon_items::equipment::Equipment,
    pub attachments: Option<&'a horizon_mod_runtime::attachments::Attachments>,
}

/// Read-only live borrow of a living entity's storage.
#[derive(Clone, Copy)]
pub enum LivingBody<'a> {
    Mob(&'a crate::mobs::Mob),
    Player(PlayerBody<'a>),
    Stand(SimpleBody<'a>),
    Dragon(SimpleBody<'a>),
}

impl<'a> LivingBody<'a> {
    /// Network entity id of this living entity.
    pub fn entity_id(&self) -> i32 {
        match self {
            Self::Mob(mob) => mob.id as i32,
            Self::Player(player) => player.entity_id,
            Self::Stand(body) | Self::Dragon(body) => body.entity_id,
        }
    }

    /// Namespaced registry entity type id (`minecraft:zombie`, `minecraft:player`, ...).
    pub fn kind_name(&self) -> &str {
        match self {
            Self::Mob(mob) => &mob.kind.id,
            Self::Player(_) => "minecraft:player",
            Self::Stand(_) => "minecraft:armor_stand",
            Self::Dragon(_) => "minecraft:ender_dragon",
        }
    }

    /// Attachment holder (`Holder::Player(uuid)` for a player with a UUID, else `Holder::Entity`).
    pub fn holder(&self) -> horizon_mod_runtime::attachments::Holder {
        use horizon_mod_runtime::attachments::Holder;
        match self {
            Self::Mob(mob) => Holder::Entity(mob.id),
            Self::Player(player) => match player.uuid {
                Some(uuid) => Holder::Player(uuid),
                None => Holder::Entity(player.entity_id as u32),
            },
            Self::Stand(body) | Self::Dragon(body) => Holder::Entity(body.entity_id as u32),
        }
    }

    /// Read-only borrow of this entity's inline attachment map, if stored on the body (players).
    /// Non-player entities keep their attachments in `DamageLevel::entity_attachments`.
    pub fn attachments(&self) -> Option<&'a horizon_mod_runtime::attachments::Attachments> {
        match self {
            Self::Player(player) => player.attachments,
            Self::Mob(_) => None,
            Self::Stand(body) | Self::Dragon(body) => body.attachments,
        }
    }

    /// Whether this entity family supports entity attachments (`Mob`, `Player`, `Stand`; not `Dragon`).
    pub fn supports_attachments(&self) -> bool {
        !matches!(self, Self::Dragon(_))
    }
}
