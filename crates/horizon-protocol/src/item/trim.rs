//! Direct ArmorTrim holders, using the existing stream holder convention.
use crate::{
    Result,
    adapter::ids,
    buf::{Reader, Writer},
};
use horizon_core::nbt::Tag;

#[derive(Clone, Debug, PartialEq)]
pub enum TrimHolder<T> {
    Id(i32),
    Direct(T),
}
#[derive(Clone, Debug, PartialEq)]
pub struct TrimMaterial {
    pub palette_id: String,
    pub description: Tag,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TrimPattern {
    pub asset_id: String,
    pub description: Tag,
    pub decal: bool,
}
impl<T: crate::retained::OwnedHeap> crate::retained::OwnedHeap for TrimHolder<T> {
    fn owned_heap_bytes(&self) -> usize {
        match self {
            Self::Id(_) => 0,
            Self::Direct(v) => v.owned_heap_bytes(),
        }
    }
}
impl<T> TrimHolder<T> {
    pub(super) fn read(
        r: &mut Reader,
        direct: impl FnOnce(&mut Reader) -> Result<T>,
    ) -> Result<Self> {
        match r.varint()? {
            0 => Ok(Self::Direct(direct(r)?)),
            ..0 => Err(crate::Error::new("negative holder id")),
            id => Ok(Self::Id(id - 1)),
        }
    }
    pub(super) fn write(&self, w: &mut Writer, direct: impl FnOnce(&T, &mut Writer)) {
        match self {
            Self::Id(id) => w.varint(id + 1),
            Self::Direct(value) => {
                w.varint(0);
                direct(value, w);
            }
        }
    }
}
impl TrimMaterial {
    pub(super) fn read(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            palette_id: r.string(32767)?,
            description: r.nbt()?,
        })
    }
    pub(super) fn write(&self, w: &mut Writer) {
        w.string(&self.palette_id);
        w.nbt(&self.description);
    }
    /// The 1.21.5 to 26.2 layout: a `MaterialAssetGroup`, its base asset suffix (the palette's path) and the
    /// darker override, a map keyed by equipment asset, then the description.
    pub(super) fn write_asset_group(&self, w: &mut Writer) {
        let base = self
            .palette_id
            .split_once(':')
            .map_or(self.palette_id.as_str(), |(_, path)| path);
        w.string(base);
        // The vanilla iron, gold, diamond and netherite palettes have a darker variant, keyed by the
        // equipment asset of the same name. Copper has one from 1.21.10 on (`trim_copper_darker`).
        let darker = matches!(
            self.palette_id.as_str(),
            "minecraft:iron" | "minecraft:gold" | "minecraft:diamond" | "minecraft:netherite"
        ) || (self.palette_id == "minecraft:copper"
            && ids::quirks_written().trim_copper_darker);
        w.varint(i32::from(darker));
        if darker {
            w.string(&self.palette_id);
            w.string(&format!("{base}_darker"));
        }
        w.nbt(&self.description);
    }
}
impl TrimPattern {
    pub(super) fn read(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            asset_id: r.string(32767)?,
            description: r.nbt()?,
            decal: r.bool()?,
        })
    }
    pub(super) fn write(&self, w: &mut Writer) {
        w.string(&self.asset_id);
        w.nbt(&self.description);
        w.bool(self.decal);
    }
}

// Generated retained-allocation traversals; regenerate with protocol-retained-gen.
impl crate::retained::OwnedHeap for TrimMaterial {
    fn owned_heap_bytes(&self) -> usize {
        let Self {
            palette_id,
            description,
        } = self;
        0usize
            .saturating_add(crate::retained::OwnedHeap::owned_heap_bytes(palette_id))
            .saturating_add(crate::retained::OwnedHeap::owned_heap_bytes(description))
    }
}
impl crate::retained::OwnedHeap for TrimPattern {
    fn owned_heap_bytes(&self) -> usize {
        let Self {
            asset_id,
            description,
            decal,
        } = self;
        0usize
            .saturating_add(crate::retained::OwnedHeap::owned_heap_bytes(asset_id))
            .saturating_add(crate::retained::OwnedHeap::owned_heap_bytes(description))
            .saturating_add(crate::retained::OwnedHeap::owned_heap_bytes(decal))
    }
}
// End generated retained traversals.
