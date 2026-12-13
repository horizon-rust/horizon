//! A client mod's dynamic textures (`ClientRenderClientHost::create_dynamic_texture`,
//! `update_dynamic_texture`, `update_dynamic_texture_region`, `free_dynamic_texture` and
//! `dynamic_texture_budget`, vanilla's `DynamicTexture` registered in the `TextureManager`):
//! each dynamic texture owns a standalone GPU texture keyed by id, supports full and sub-region
//! updates with no atlas slot budget, and survives resource reloads until released.

/// The longest side of a dynamic texture: a longer one is [`DynamicTextureError::TooLarge`].
pub const DYNAMIC_TEXTURE_MAX_SIDE: u32 = 1024;
/// The most dynamic textures one mod holds at once ([`DynamicTextureError::OverBudget`]): an
/// emoji set of 32 x 32 images fills it with the byte budget below.
pub const DYNAMIC_TEXTURE_MOD_IMAGES: u32 = 1024;
/// The most bytes of pixels (`width * height * 4` an image) one mod's dynamic textures hold
/// together, 4 MiB ([`DynamicTextureError::OverBudget`]): one 1024 x 1024 image, or 1024 images
/// of 32 x 32. The game keeps each image's last pixels in memory to upload them again after a
/// resource reload, and this is what they may take.
pub const DYNAMIC_TEXTURE_MOD_BYTES: u64 = 4 << 20;

/// What the calling mod may still create: images and bytes of pixels left of its budget
/// ([`DYNAMIC_TEXTURE_MOD_IMAGES`], [`DYNAMIC_TEXTURE_MOD_BYTES`]). It does not say whether the
/// mod's half of the atlas page has room for an image: a half with no space for it is
/// [`DynamicTextureError::NoSlot`]. Only the game makes one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct DynamicTextureBudget {
    /// Images the mod may still create.
    pub images: u32,
    /// Bytes of pixels its images may still add, four a pixel.
    pub bytes: u64,
}

/// Why a dynamic texture call changed nothing. The mod's images, every other mod's and the
/// atlas are as they were before the call.
///
/// The cases are part of the calls' wire fingerprint and are fixed once published: adding,
/// renaming or reordering one refuses every wasm mod built before the change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum DynamicTextureError {
    /// The id is not in a namespace owned by the calling mod (`mymod:emoji/smile` for the mod
    /// `mymod`, or its manifest's other namespaces), the id is `minecraft:`, the image is another
    /// mod's, or no mod is calling: a mod creates, updates and frees only its own images.
    NotOwned,
    /// A side is 0, or the pixels are not `width * height * 4` bytes.
    BadSize,
    /// A side is longer than the device's maximum 2D texture dimension.
    TooLarge,
    /// Kept for wire compatibility; standalone GPU textures have no atlas slot budget.
    NoSlot,
    /// Kept for wire compatibility; standalone GPU textures have no per-mod byte/image budget.
    OverBudget,
    /// `create_dynamic_texture` of an id that already names a live dynamic texture or a sprite of
    /// the GUI atlas, in either of its forms (`mymod:emoji/smile` and
    /// `mymod:gui/sprites/emoji/smile`): update it, or choose another id.
    NameTaken,
    /// `update_dynamic_texture`, `update_dynamic_texture_region` or `free_dynamic_texture` of an
    /// id that names no live dynamic texture.
    Unknown,
    /// Dynamic textures are unavailable here (a server's thread, a dedicated server, or no client
    /// renderer).
    Unavailable,
    /// `update_dynamic_texture_region` whose `origin + size` extends past the texture's bounds.
    OutOfBounds,
}

impl std::fmt::Display for DynamicTextureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotOwned => "the id is not in the calling mod's namespace",
            Self::BadSize => "a side is 0 or the pixels are not width * height * 4 bytes",
            Self::TooLarge => "a side is longer than the device's maximum 2D texture dimension",
            Self::NoSlot => "no atlas slot available",
            Self::OverBudget => "the calling mod's dynamic textures would pass its budget",
            Self::NameTaken => "the id already names an image or a GUI sprite",
            Self::Unknown => "no dynamic texture has this id",
            Self::Unavailable => "dynamic textures are unavailable here",
            Self::OutOfBounds => "the update region extends outside the texture's bounds",
        })
    }
}

impl std::error::Error for DynamicTextureError {}

impl crate::NoBackend for DynamicTextureError {
    fn no_backend() -> Self {
        Self::Unavailable
    }
}
