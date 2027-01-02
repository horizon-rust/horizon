//! A comparison can finish after the batch worker has shut down.
use crate::{
    Error,
    sample::{is_sampled, is_sampled_square},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
};

const TRIES: u32 = 3;
/// Results in one go, none of them wrong, after which a proven program is checked less often.
const TRUSTED: u64 = 10_000;

/// The persisted verdict for one program, device and driver.
#[derive(Clone, Debug)]
pub struct ProgramProof {
    folder: PathBuf,
    mark: String,
    /// Shared by the program's clones: whether it has made [`TRUSTED`] results.
    trusted: Arc<AtomicBool>,
    tries: Arc<Mutex<Tries>>,
}
/// What the program's clones have the driver do now.
#[derive(Debug, Default)]
struct Tries {
    running: u32,
    /// Whether the file has a try that is to be taken back when they end well.
    counted: bool,
}

impl ProgramProof {
    pub fn new(folder: &Path, device: u64, program: u64) -> Self {
        Self {
            folder: folder.to_owned(),
            mark: format!("{device:016x}-{program:016x}"),
            trusted: Arc::default(),
            tries: Arc::default(),
        }
    }

    /// Whether the program has given the CPU's results on this device and driver. If not, it is an error
    /// once too many tries ([`Self::begin`]) ended badly.
    pub fn start(&self) -> Result<bool, Error> {
        let mark = &self.mark;
        if self.folder.join(format!("{mark}.refused")).exists() {
            return Err("it gave a wrong result on this driver before".into());
        }
        let said = fs::read_to_string(self.folder.join(mark)).unwrap_or_default();
        if is_verdict(&said) {
            self.trusted.store(said == "trusted", Relaxed);
            return Ok(true);
        }
        if said.parse::<u32>().unwrap_or(0) >= TRIES {
            return Err("it failed, crashed or was stopped at work on this driver before".into());
        }
        Ok(false)
    }
    /// The driver gets to work for a program that is not proven. Should the game end before
    /// [`Self::end`], that work was a try: nothing tells a driver's crash from a game that was killed, so
    /// only the time the driver works counts, and not the whole time it takes to prove the program.
    pub fn begin(&self) -> Result<(), Error> {
        let mut tries = self.tries.lock().unwrap_or_else(PoisonError::into_inner);
        if tries.running == 0 {
            if !self.count(1) {
                return Err("its tries can't be counted: the folder can't be written".into());
            }
            tries.counted = true;
        }
        tries.running += 1;
        Ok(())
    }
    /// The work is done. The try stays counted if any that ran at the same time went wrong.
    pub fn end(&self, well: bool) {
        let mut tries = self.tries.lock().unwrap_or_else(PoisonError::into_inner);
        tries.running -= 1;
        if !well {
            tries.counted = false;
        } else if tries.running == 0 {
            self.take_back(&mut tries);
        }
    }
    /// The game may end before the driver is done, as it should: that is no try.
    pub fn leave(&self) {
        self.take_back(&mut self.tries.lock().unwrap_or_else(PoisonError::into_inner));
    }
    fn take_back(&self, tries: &mut Tries) {
        if std::mem::take(&mut tries.counted) {
            self.count(-1);
        }
    }
    /// Adds to the tries in the file, unless it has a verdict; false if it can't be written. Two games may
    /// do so at once, and one of their tries be lost: the next ones count.
    fn count(&self, more: i32) -> bool {
        static FILES: Mutex<()> = Mutex::new(());
        let _one = FILES.lock().unwrap_or_else(PoisonError::into_inner);
        let said = fs::read_to_string(self.folder.join(&self.mark)).unwrap_or_default();
        let tries = said.parse::<u32>().unwrap_or(0).saturating_add_signed(more);
        is_verdict(&said) || write(&self.folder, &self.mark, tries.to_string().as_bytes())
    }
    pub fn prove(&self) {
        // The program's other kit may have come further.
        if !self.trusted.load(Relaxed) {
            write(&self.folder, &self.mark, b"proven");
        }
    }
    /// Says that the proven program has made `results` since it was opened, and none was wrong.
    pub fn made(&self, results: u64) {
        if results >= TRUSTED && !self.trusted.swap(true, Relaxed) {
            write(&self.folder, &self.mark, b"trusted");
        }
    }
    pub fn trusted(&self) -> bool {
        self.trusted.load(Relaxed)
    }
    /// Whether the proven program's chunk (`x`, `z`) is still checked.
    pub fn samples(&self, x: i32, z: i32) -> bool {
        is_sampled(x, z) && (!self.trusted() || is_sampled_square(x >> 4, z >> 4))
    }
    /// The program gave something else than the CPU: it is never used again with this driver.
    pub fn refuse(&self) {
        // A different kit can still finish a proof or drop its pending attempt.
        // Neither operation owns this marker, even across processes.
        let mark = &self.mark;
        let _ = fs::create_dir_all(&self.folder);
        if let Err(why) = fs::File::create(self.folder.join(format!("{mark}.refused"))) {
            log::warn!("Horizon: cannot remember GPU refusal: {why}");
        }
        write(&self.folder, mark, TRIES.to_string().as_bytes());
    }
}
fn is_verdict(said: &str) -> bool {
    said == "proven" || said == "trusted"
}

/// A whole file or none: two games, or two threads of one, may write at once.
pub(crate) fn write(folder: &Path, name: &str, data: &[u8]) -> bool {
    static WRITES: AtomicU32 = AtomicU32::new(0);
    let write = WRITES.fetch_add(1, Relaxed);
    let part = folder.join(format!("{name}.{}-{write}.part", std::process::id()));
    fs::create_dir_all(folder).is_ok()
        && fs::write(&part, data).is_ok()
        && fs::rename(&part, folder.join(name)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_work_the_driver_did_not_end_well_is_a_try() {
        let folder = std::env::temp_dir().join(format!("horizon-proof-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        // Each is another start of the game.
        let open = |program| ProgramProof::new(&folder, 1, program);
        for _ in 0..2 * TRIES {
            // Killed between two runs, left while it compiled.
            let killed = open(1);
            assert!(!killed.start().unwrap());
            killed.begin().unwrap();
            killed.end(true);
            let left = open(1);
            assert!(!left.start().unwrap());
            left.begin().unwrap();
            left.leave();
            left.end(true);
        }
        for crash in 0..TRIES {
            let crashed = open(1);
            assert!(!crashed.start().unwrap(), "{crash}");
            // A twin's work at the same time is the same try.
            crashed.begin().unwrap();
            crashed.clone().begin().unwrap();
            crashed.end(true);
        }
        assert!(open(1).start().is_err());

        for _ in 0..TRIES {
            let failed = open(2);
            assert!(!failed.start().unwrap());
            failed.begin().unwrap();
            failed.begin().unwrap();
            failed.end(false);
            failed.end(true);
        }
        assert!(open(2).start().is_err());

        // What one kit proves while its twin works stays.
        let proven = open(3);
        proven.begin().unwrap();
        proven.prove();
        proven.end(true);
        proven.begin().unwrap();
        proven.end(true);
        assert!(open(3).start().unwrap());

        // A file where the folder should be.
        let file = folder.join("file");
        fs::write(&file, b"").unwrap();
        assert!(ProgramProof::new(&file, 1, 1).begin().is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
