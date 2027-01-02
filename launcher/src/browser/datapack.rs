//! How much of a source's data pack Horizon runs (docs/mod-browser.md), for the browser's list:
//! the pack is downloaded once (checked as every download is) and the names of its files are
//! kept by its checksum, to be judged by what this Horizon reads.
use super::{pick, FileRef, Kind, Project, Source, Support, Version, GAME};
use crate::datapacks::Listing;
use crate::i18n::{tr, trf};
use std::cmp::Ordering;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Where the listings are kept, under the game folder. Its name changes when a listing holds more.
const LISTINGS: &str = "mod-browser/datapacks-1";

/// The version of `project` to install and its data pack zip.
pub fn file<'a>(
    project: &Project,
    versions: &'a [Version],
    everything: bool,
) -> Result<(&'a Version, &'a FileRef), String> {
    let version = pick(Kind::DataPack, versions, everything).ok_or_else(|| {
        format!(
            "{} has no data pack for {GAME}{}.",
            project.title,
            if everything {
                " or any other version"
            } else {
                ""
            }
        )
    })?;
    // A combined version may list the mod jar first (primary) with the data-pack zip beside it:
    // only the zip installs as a data pack. A version with no zip keeps the old pick (and its
    // error).
    let file = version
        .files
        .iter()
        .find(|f| f.primary && f.name.ends_with(".zip"))
        .or_else(|| version.files.iter().find(|f| f.name.ends_with(".zip")))
        .or_else(|| version.file())
        .expect("pick keeps versions with a file");
    Ok((version, file))
}

/// How well a listed pack runs: Loads when the game reads every file of it and it is made for
/// this data pack format. Never Works: what its files do in play isn't checked.
pub fn support_of(listing: &Listing) -> Support {
    let compatibility = match listing.compatibility() {
        Ok(compatibility) => compatibility,
        Err(error) => {
            return Support::No(trf(
                "The game can't load this pack: {error}.",
                &[("error", &error)],
            ))
        }
    };
    let coverage = listing.coverage();
    if coverage.read.is_empty() {
        return Support::No(tr("Nothing in it runs in Horizon yet.").into());
    }
    let mut limits = Vec::new();
    match compatibility {
        Some(Ordering::Equal) => {}
        Some(Ordering::Less) => limits
            .push(tr("Made for an older data pack format. Some of it may not load.").to_string()),
        Some(Ordering::Greater) => limits
            .push(tr("Made for a newer data pack format. Some of it may not load.").to_string()),
        None => limits.push(tr("Names no valid data pack format.").to_string()),
    }
    if !coverage.unread.is_empty() {
        limits.push(trf(
            "Not read yet: {files}.",
            &[("files", &coverage.not_read())],
        ));
    }
    if limits.is_empty() {
        Support::Loads
    } else {
        Support::Partial(limits.join(" "))
    }
}

/// How well the version of `project` that would be installed runs.
pub fn check_project(
    home: &Path,
    source: &dyn Source,
    project: &Project,
    everything: bool,
) -> Result<Support, String> {
    let versions = source.versions(project)?;
    let (_, file) = file(project, &versions, everything)?;
    listing(home, source, file).map(|listing| support_of(&listing))
}

/// The kept listing of `file`, else its zip downloaded and read. The zip isn't kept.
fn listing(home: &Path, source: &dyn Source, file: &FileRef) -> Result<Listing, String> {
    let dir = home.join(LISTINGS);
    let kept = kept(&dir, file).ok_or("Its source gives no checksum.")?;
    if let Some(listing) = fs::read(&kept)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    {
        return Ok(listing);
    }
    let at = |e: std::io::Error| format!("{}: {e}", dir.display());
    fs::create_dir_all(&dir).map_err(at)?;
    let staged = tempfile::tempdir_in(&dir).map_err(at)?;
    let zip = source.fetch(file, staged.path(), &|_| {})?;
    let listing = Listing::read(&zip)?;
    // Moved into place whole: two checks of one pack, or two launchers, can end together.
    let mut part = tempfile::NamedTempFile::new_in(&dir).map_err(at)?;
    part.write_all(&serde_json::to_vec(&listing).map_err(|e| e.to_string())?)
        .map_err(at)?;
    part.persist(&kept).map_err(|e| at(e.error))?;
    Ok(listing)
}

fn kept(dir: &Path, file: &FileRef) -> Option<PathBuf> {
    let (_, hash) = file.checksum()?;
    (hash.len() >= 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| dir.join(format!("{}.json", hash.to_ascii_lowercase())))
}

#[cfg(test)]
#[path = "datapack/tests.rs"]
mod tests;
