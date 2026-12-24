// The names the launcher writes into mods made with an earlier SDK (`mod-renames.toml`). Aliases,
// not re-exports: each type keeps the one path every published SDK has for it.
// hidden: only source the launcher renamed names it
#[doc(hidden)]
pub type ModContainerWithFacing = published_forms::ModContainer;
// hidden: only source the launcher renamed names it
#[doc(hidden)]
pub type ModEnergyBufferWithFacing = published_forms::ModEnergyBuffer;
// hidden: only mods made with an earlier SDK name it
#[doc(hidden)]
pub type ScreenSlot = published_forms::ScreenSlot;
// hidden: only source the launcher renamed names it
#[doc(hidden)]
pub type ScreenWithSlots = published_forms::ScreenWithSlots;
