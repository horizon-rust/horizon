//! The benchmark world: generated once and kept here. A run in the player's game moves it
//! into `saves/` and back; a run in a game of its own gets a copy.
use horizon_client::benchmark::{WORLD, check_world_owned};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{read_json, write_json};

const FORMAT: u32 = 2;

/// Where the benchmark looks, in blocks: the flight and fixtures sit inside this box. A trial's
/// view reaches its render distance beyond it.
const SPOTS_X: [i32; 2] = [-1112, -1086];
const SPOTS_Z: [i32; 2] = [-564, -356];

/// The world as taken out of the cache.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taken {
    /// The radius it already reaches, 0 for none.
    pub held: u32,
    /// The radius it has yet to be generated out to.
    pub generate: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Meta {
    format: u32,
    build: String,
    /// The render distance the world was generated out to.
    radius: u32,
}

pub struct Cache {
    dir: PathBuf,
    build: String,
}

impl Cache {
    pub fn new(state: &Path, build: &str) -> Self {
        Self {
            dir: state.join("world"),
            build: build.to_owned(),
        }
    }

    fn world(&self) -> PathBuf {
        self.dir.join(WORLD)
    }

    fn meta_path(&self) -> PathBuf {
        self.dir.join("meta.json")
    }

    /// Only a world made by this build counts: worldgen can change between builds.
    fn meta(&self) -> Option<Meta> {
        let meta: Meta = read_json(&self.meta_path()).ok().flatten()?;
        (meta.format == FORMAT && meta.build == self.build && self.world().is_dir()).then_some(meta)
    }

    /// Moves the world to `dest`, inside `game_dir`'s saves, to be opened there and reach
    /// `radius`. Without a usable world `dest` is left empty for the game to create.
    pub fn take(&self, game_dir: &Path, radius: u32) -> io::Result<Taken> {
        check_world_owned(game_dir).map_err(io::Error::other)?;
        let dest = game_dir.join("saves").join(WORLD);
        // A run that never finished left it there.
        remove_dir(&dest)?;
        let held = self.meta().map_or(0, |m| m.radius);
        if held > 0 {
            move_dir(&self.world(), &dest)?;
        }
        Ok(Taken {
            held,
            generate: (held < radius).then_some(radius),
        })
    }

    /// Takes back the world at `src`, which reaches `radius`; 0 throws it away.
    pub fn keep(&self, src: &Path, radius: u32) -> io::Result<()> {
        let _ = fs::remove_file(self.meta_path());
        remove_dir(&self.world())?;
        if radius == 0 {
            return remove_dir(src);
        }
        move_dir(src, &self.world())?;
        write_json(
            &self.meta_path(),
            &Meta {
                format: FORMAT,
                build: self.build.clone(),
                radius,
            },
        )
    }

    /// Copies the world to `dest` with the region files a trial at `render_distance` can reach.
    pub fn copy_to(&self, dest: &Path, render_distance: u32) -> io::Result<()> {
        copy_tree(&self.world(), dest, &|x, z| reaches(x, z, render_distance))
    }
}

fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Renames, or copies where `saves/` is on another disk.
fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_tree(from, to, &|_, _| true)?;
    fs::remove_dir_all(from)
}

/// Whether a region (32 by 32 chunks) holds chunks a trial loads: those within its render
/// distance (and a margin) of the places it flies, or of the world spawn.
fn reaches(region_x: i32, region_z: i32, render_distance: u32) -> bool {
    let margin = render_distance as i32 + 2;
    let spans = |lo: i32, hi: i32, region: i32| {
        (lo - margin) >> 5 <= region && region <= (hi + margin) >> 5
    };
    let chunk = |blocks: i32| blocks >> 4;
    let spots = spans(chunk(SPOTS_X[0]), chunk(SPOTS_X[1]), region_x)
        && spans(chunk(SPOTS_Z[0]), chunk(SPOTS_Z[1]), region_z);
    let spawn = spans(0, 0, region_x) && spans(0, 0, region_z);
    spots || spawn
}

/// `r.X.Z.mca`'s region, for the files the game keeps per region.
fn region_of(name: &str) -> Option<(i32, i32)> {
    let rest = name.strip_prefix("r.")?;
    let (coords, extension) = rest.rsplit_once('.')?;
    if !matches!(extension, "mca" | "mcr") {
        return None;
    }
    let (x, z) = coords.split_once('.')?;
    Some((x.parse().ok()?, z.parse().ok()?))
}

/// Copies a folder, leaving out the region files `keep` refuses.
pub(super) fn copy_tree(
    src: &Path,
    dest: &Path,
    keep: &dyn Fn(i32, i32) -> bool,
) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let to = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &to, keep)?;
        } else if entry
            .file_name()
            .to_str()
            .and_then(region_of)
            .is_none_or(|(x, z)| keep(x, z))
        {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_world_is_generated_again_only_to_reach_farther_or_for_another_build() {
        let root = dir();
        let game = root.path().join("game");
        let saved = game.join("saves").join(WORLD);
        let cache = Cache::new(&root.path().join("state"), "one");
        let run = |cache: &Cache, radius| {
            let taken = cache.take(&game, radius).unwrap();
            fs::create_dir_all(&saved).unwrap();
            cache
                .keep(&saved, taken.generate.unwrap_or(taken.held))
                .unwrap();
            assert!(!saved.exists());
            taken.generate
        };
        assert_eq!(run(&cache, 16), Some(16));
        assert_eq!(run(&cache, 12), None);
        assert_eq!(run(&cache, 32), Some(32));
        let other = Cache::new(&root.path().join("state"), "two");
        assert_eq!(run(&other, 16), Some(16));
    }

    #[test]
    fn a_trial_copy_leaves_out_regions_its_view_never_reaches() {
        let root = dir();
        let cache = Cache::new(root.path(), "build");
        let world = cache.world();
        fs::create_dir_all(world.join("region")).unwrap();
        fs::write(world.join("level.dat"), "level").unwrap();
        // The flights are around chunk (-70, -36..-22): regions x -3, z -2 and -1. Spawn is region
        // 0,0 and its neighbours below and left. Anything else is out of reach at render distance 2.
        for name in [
            "r.-3.-2.mca",
            "r.-3.-1.mca",
            "r.0.0.mca",
            "r.-3.0.mca",
            "r.5.5.mca",
        ] {
            fs::write(world.join("region").join(name), name).unwrap();
        }
        let dest = root.path().join("copy");
        cache.copy_to(&dest, 2).unwrap();
        let mut names: Vec<_> = fs::read_dir(dest.join("region"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["r.-3.-1.mca", "r.-3.-2.mca", "r.0.0.mca"]);
        assert!(dest.join("level.dat").exists());
    }
}
