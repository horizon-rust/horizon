use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Choices {
    pub holiday: bool,
    pub stories: bool,
    pub sounds: bool,
    pub effects: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            holiday: true,
            stories: true,
            sounds: true,
            effects: true,
        }
    }
}

fn unfinished(path: &Path) -> PathBuf {
    path.with_extension(format!("{}.tmp", std::process::id()))
}

fn file() -> PathBuf {
    horizon_launcher::backend::data_dir().join("clean.json")
}

impl Choices {
    pub(super) fn load() -> Self {
        Self::read(&file()).unwrap_or_else(|e| {
            eprintln!("{e}");
            Self::default()
        })
    }

    pub(super) fn save(self) -> Result<(), String> {
        self.write(&file())
    }

    fn read(path: &Path) -> Result<Self, String> {
        let bytes = match fs::read(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            read => read.map_err(|e| format!("{}: {e}", path.display()))?,
        };
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn write(self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(&self).map_err(|e| e.to_string())?;
        let new = unfinished(path);
        let written = fs::write(&new, json).and_then(|()| fs::rename(&new, path));
        if written.is_err() {
            let _ = fs::remove_file(&new);
        }
        written.map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_turned_off_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clean.json");
        assert!(Choices::read(&path).unwrap().holiday);
        let off = Choices {
            holiday: false,
            sounds: false,
            ..Choices::default()
        };
        off.write(&path).unwrap();
        assert_eq!(Choices::read(&path).unwrap(), off);
        fs::write(&path, r#"{"holiday": false}"#).unwrap();
        let older = Choices::read(&path).unwrap();
        assert!(!older.holiday && older.stories && older.sounds && older.effects);
        fs::write(&path, "{").unwrap();
        assert!(Choices::read(&path).is_err());
    }

    #[test]
    fn a_save_that_fails_leaves_the_old_file_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clean.json");
        let old = Choices {
            stories: false,
            ..Choices::default()
        };
        old.write(&path).unwrap();
        assert!(!unfinished(&path).exists());
        fs::create_dir(unfinished(&path)).unwrap();
        assert!(Choices::default().write(&path).is_err());
        assert_eq!(Choices::read(&path).unwrap(), old);

        let folder = dir.path().join("folder.json");
        fs::create_dir(&folder).unwrap();
        assert!(old.write(&folder).is_err());
        assert!(!unfinished(&folder).exists());
    }
}
