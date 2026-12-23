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
        let whole = path.with_extension(format!("{}.tmp", std::process::id()));
        let written = fs::write(&whole, json).and_then(|()| fs::rename(&whole, path));
        if written.is_err() {
            let _ = fs::remove_file(&whole);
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
        Choices::default().write(&path).unwrap();
        let files = || fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(files(), 1);
        let taken = dir.path().join("taken.json");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("inside"), "").unwrap();
        assert!(Choices::default().write(&taken).is_err());
        assert_eq!(files(), 2);
        assert_eq!(Choices::read(&path).unwrap(), Choices::default());
    }
}
