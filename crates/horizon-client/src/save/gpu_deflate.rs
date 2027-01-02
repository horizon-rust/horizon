//! The GPU's deflater for the saves of a world with GPU Chunk Loading ([`batched`](super::batched)).
use super::{BatchDeflater, SaveDir};
use horizon_gpu_compute::Gpu;
use horizon_gpu_deflate::Deflater;
use std::path::PathBuf;

impl BatchDeflater for Deflater {
    fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>> {
        Deflater::deflate(self, streams)
    }

    fn checked(&mut self, right: u64, wrong: bool) {
        Deflater::checked(self, right, wrong);
    }

    fn closed(&self) -> bool {
        Deflater::closed(self)
    }
}

impl SaveDir {
    /// Deflate this folder's chunk records on the GPU, with the compiled shaders kept in `folder`.
    /// Set before this folder saves.
    pub fn deflate_on_gpu(&mut self, folder: PathBuf) {
        if !horizon_gpu_compute::does("saves") {
            return;
        }
        self.deflate_in_batches(Deflater::BATCH, move || {
            let gpu = Gpu::get(&folder).map_err(|error| error.to_string())?;
            let deflater = Deflater::open(&gpu).map_err(|error| error.to_string())?;
            Ok(Box::new(deflater))
        });
    }
}
