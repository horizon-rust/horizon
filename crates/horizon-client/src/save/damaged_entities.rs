//! Entity records that are damaged in themselves. Vanilla reads a chunk whose record is cut off as one without entities,
//! and its next save writes over the record; one whose data does not unpack it never saves again. Here both are written
//! over, and what is left of the record is copied beside its region file first. A record that may be fine (the disk
//! failed, or another program wrote it) is never one of these: `failed_entity_reads` keeps it.

use super::*;

impl SaveDir {
    /// Whether the chunk's entity record is damaged; the writer then keeps a copy before it writes over it
    /// ([`keep_copy`]). `Err` when that can't be told, or the record may be fine.
    pub(super) fn entity_record_is_damaged(&self, x: i32, z: i32) -> Result<bool> {
        let damaged =
            self.backend.is_none() && damage(&self.root, &self.entity_regions, (x, z))?.is_some();
        if damaged {
            let mut marks = self.damaged_entities.lock().map_err(|_| "poisoned")?;
            marks.insert((x, z));
        }
        Ok(damaged)
    }
}

/// What is wrong with the chunk's entity record and what is left of it, `None` for one that reads and for a chunk
/// without one.
fn damage(
    root: &Path,
    cache: &RegionCache,
    (x, z): (i32, i32),
) -> Result<Option<(String, Vec<u8>)>> {
    let (key, chunk) = ((x >> 5, z >> 5), ChunkPos::new(x, z));
    let path = region_path(root, "entities", key.0, key.1);
    let Some(region) = cached_region(cache, key, &path, false)? else {
        return Ok(None);
    };
    let mut region = region.lock().map_err(|_| "region file poisoned")?;
    if region.timestamp(chunk).is_none() {
        return Ok(None);
    }
    let read = region.read(chunk)?.map(|r| r.nbt(Limits::saved()));
    let why = match read.transpose() {
        Ok(None) => "the record is cut off".into(),
        // Too large for this reader says nothing against the record.
        Err(e) if e.to_string().ends_with("limit exceeded") => return Err(e.into()),
        Err(e) => e.to_string(),
        Ok(Some(root)) => match root.tag.get("Entities") {
            Some(Tag::List(_)) => return Ok(None),
            _ if number(root.tag.get("DataVersion")) > Some(WORLD_DATA_VERSION.into()) => {
                return Err("no list of entities in a record of a newer version".into());
            }
            _ => "the record has no list of entities".into(),
        },
    };
    Ok(Some((why, region.stored_bytes(chunk)?)))
}

/// Before the writer writes over the chunk's record: one that is marked and still damaged is copied to
/// `c.<x>.<z>.corrupt` beside its region file, and the copy is on the disk when this returns.
pub(super) fn keep_copy(
    root: &Path,
    cache: &RegionCache,
    marks: &Mutex<HashSet<(i32, i32)>>,
    (x, z): (i32, i32),
) -> Result<()> {
    if !marks.lock().map_err(|_| "poisoned")?.contains(&(x, z)) {
        return Ok(());
    }
    if let Some((why, bytes)) = damage(root, cache, (x, z))? {
        let path = region_path(root, "entities", x >> 5, z >> 5);
        let at = format!("{}: the entities of chunk {x},{z}", path.display());
        if bytes.iter().all(|byte| *byte == 0) {
            log::warn!("{at}: {why}; nothing is left of it, and a new record replaces it");
        } else {
            let copy = write_copy(&path.with_file_name(format!("c.{x}.{z}.corrupt")), &bytes)
                .map_err(|e| format!("{why}, and it could not be copied: {e}"))?;
            log::warn!("{at}: {why}; the record is kept as {}", copy.display());
        }
    }
    marks.lock().map_err(|_| "poisoned")?.remove(&(x, z));
    Ok(())
}

/// `bytes` durably in `path`, or in `path.1` and so on when an earlier copy has that name; one with these bytes is
/// this record's own, from a save that did not get further.
fn write_copy(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let mut copy = path.to_owned();
    for n in 1u32.. {
        match fs::symlink_metadata(&copy) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
            Ok(meta) if meta.is_file() && fs::read(&copy)? == bytes => break,
            Ok(_) => copy = path.with_extension(format!("corrupt.{n}")),
        }
    }
    horizon_core::no_follow::write(&copy, bytes, true)?;
    sync_folder(&copy)?;
    Ok(copy)
}

#[cfg(test)]
#[path = "damaged_entities_tests.rs"]
mod tests;
