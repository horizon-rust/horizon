//! Far terrain on its way out, off the frame.
use std::thread::{Builder, JoinHandle};

/// Ends old far terrain on threads of its own. Its drop joins workers that may be in the middle
/// of generating a chunk, at idle priority: a frame can't wait for that. What needs them gone
/// (the save closing, its files being deleted) calls `Game::release_lod`; dropping this waits too.
#[derive(Default)]
pub(in crate::game) struct EndingLod(Vec<JoinHandle<()>>);

impl EndingLod {
    pub(super) fn end(&mut self, end: impl FnOnce() + Send + 'static) {
        self.0.retain(|thread| !thread.is_finished());
        // Without a thread, `end`'s captures have dropped here, on the caller's.
        if let Ok(thread) = Builder::new().name("Far terrain end".into()).spawn(end) {
            self.0.push(thread);
        }
    }
    pub(super) fn running(&self) -> bool {
        self.0.iter().any(|thread| !thread.is_finished())
    }
    pub(super) fn wait(&mut self) {
        for thread in self.0.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for EndingLod {
    fn drop(&mut self) {
        self.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::EndingLod;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    /// Far terrain whose workers end when told to.
    struct Slow(mpsc::Receiver<()>, Arc<AtomicBool>);
    impl Drop for Slow {
        fn drop(&mut self) {
            let _ = self.0.recv();
            self.1.store(true, Ordering::Release);
        }
    }

    #[test]
    fn only_what_needs_the_far_terrain_gone_waits_for_it() {
        for by_drop in [false, true] {
            let (finish, wait) = mpsc::channel();
            let ended = Arc::new(AtomicBool::new(false));
            let slow = Slow(wait, ended.clone());
            let mut ending = EndingLod::default();
            // Would never return if it waited: nothing has told `slow` to end yet.
            ending.end(move || drop(slow));
            assert!(ending.running());
            assert!(!ended.load(Ordering::Acquire));
            finish.send(()).unwrap();
            if by_drop {
                drop(ending);
            } else {
                ending.wait();
                assert!(!ending.running());
            }
            assert!(ended.load(Ordering::Acquire));
        }
    }
}
