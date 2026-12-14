//! The writer thread: what a folder queues to be written, and waiting for it to be on disk.
use super::*;

mod saved_portals;

/// The background thread that encodes chunks and writes them into the region files, in
/// submission order.
pub(super) struct Writer {
    send: mpsc::Sender<WriteBatch>,
    thread: std::thread::JoinHandle<()>,
}

/// Writes still queued or running, with a condition to wait for none.
pub(super) struct Outstanding {
    count: Mutex<usize>,
    chunks: AtomicUsize,
    pub(super) error: Mutex<Option<String>>,
    /// Per-record errors belong to the snapshot still in `pending`, not
    /// to the writer. A successful replacement clears only its own error.
    pub(super) rejected: Mutex<HashMap<(Folder, i32, i32), String>>,
    done: Condvar,
    /// What the folder's writes make stale: the portal blocks a search read from saved chunks.
    portals: saved_portals::SavedPortals,
    /// And far terrain made from saved chunks (`far_lod`).
    pub(super) far: super::far_changes::FarChanges,
    /// Far summaries of the chunks far terrain read (`far_summaries`).
    pub(super) summaries: OnceLock<Arc<super::far_summaries::FarSummaries>>,
    /// Whether the drain of the writes queued so far already had its final
    /// save-palette-stats line, so polling [`SaveDir::writes_finished`] at no
    /// outstanding writes prints it once, not on every poll. Starts set:
    /// nothing is queued, so there is no save to report yet.
    final_reported: std::sync::atomic::AtomicBool,
}

impl Default for Outstanding {
    fn default() -> Self {
        Self {
            count: Mutex::new(0),
            chunks: AtomicUsize::new(0),
            error: Mutex::new(None),
            rejected: Mutex::default(),
            done: Condvar::new(),
            portals: saved_portals::SavedPortals::default(),
            far: Default::default(),
            summaries: OnceLock::new(),
            final_reported: std::sync::atomic::AtomicBool::new(true),
        }
    }
}

impl SaveDir {
    /// Queue `records` for the writer thread; with `wait`, return once
    /// they and every earlier write are on disk.
    pub(super) fn write_records(
        &self,
        folder: &str,
        records: Vec<((i32, i32), Option<NamedTag>)>,
        wait: bool,
    ) -> Result<()> {
        let records = records
            .into_iter()
            .map(|(k, t)| (k, t.map_or(Record::Delete, |t| Record::Tag(Arc::new(t)))))
            .collect();
        self.queue(Folder::of(folder), records, wait)
    }
    pub(super) fn queue(
        &self,
        folder: Folder,
        records: Vec<((i32, i32), Record)>,
        wait: bool,
    ) -> Result<()> {
        let requested = wait.then(|| records.iter().map(|(key, _)| *key).collect::<Vec<_>>());
        if !records.is_empty() {
            self.submit(self.register(folder, records)?)?;
        }
        if let Some(keys) = requested {
            self.flush()?;
            // Synchronous callers asked for these particular records on disk.
            // Report their failures without failing unrelated later saves.
            let rejected = self.outstanding.rejected.lock().unwrap();
            let errors: Vec<_> = keys
                .iter()
                .filter_map(|&(x, z)| rejected.get(&(folder, x, z)).map(String::as_str))
                .collect();
            if !errors.is_empty() {
                return Err(errors.join("; ").into());
            }
        }
        Ok(())
    }
    pub(super) fn register(
        &self,
        folder: Folder,
        records: Vec<((i32, i32), Record)>,
    ) -> Result<WriteBatch> {
        let mut batch = Vec::with_capacity(records.len());
        {
            let mut pending = self.pending.lock().map_err(|_| "pending writes poisoned")?;
            // Registering the snapshot and updating its status must be atomic.
            // A neighbouring streamer can still hold a proto from before this
            // column finished, even after the writer removed the pending entry.
            let mut finished = (folder == Folder::Region)
                .then(|| self.finished_columns.lock())
                .transpose()
                .map_err(|_| "finished columns poisoned")?;
            for (key, record) in records {
                if let Some(columns) = finished.as_mut() {
                    let (x, z) = key;
                    let region = (x >> 5, z >> 5);
                    let index = ((z & 31) * 32 + (x & 31)) as usize;
                    let mask = 1_u64 << (index % 64);
                    let word = index / 64;
                    match &record {
                        Record::Proto(..) => {
                            if columns
                                .get(&region)
                                .is_some_and(|bits| bits[word] & mask != 0)
                            {
                                continue;
                            }
                        }
                        Record::Delete => {
                            if let Some(bits) = columns.get_mut(&region) {
                                bits[word] &= !mask;
                            }
                        }
                        Record::Tag(root)
                            if text(root.tag.get("Status"))
                                .is_some_and(|s| s != "minecraft:full" && s != "full") => {}
                        Record::Chunk(..) | Record::Tag(_) => {
                            columns.entry(region).or_default()[word] |= mask;
                        }
                        Record::Poi(..) => unreachable!(),
                    }
                }
                let seq = self.sequence.fetch_add(1, Ordering::Relaxed);
                pending.insert((folder, key.0, key.1), (seq, record.clone()));
                batch.push((key, record, seq));
            }
        }
        // After the pending writes: a search reads the new chunks from here on.
        self.outstanding
            .portals
            .written(folder, batch.iter().map(|(key, _, _)| *key));
        if folder == Folder::Region {
            self.far_saved(batch.iter().map(|(key, _, _)| *key));
        }
        Ok((folder, batch))
    }
    pub(super) fn submit(&self, (folder, batch): WriteBatch) -> Result<()> {
        // The increment and clearing the reported mark under the one lock, before
        // the batch is sent (so the writer cannot drain it first): this drain
        // still owes its final stats line, and no poll can mistake the gap
        // between the two for an already-reported drain.
        let mut count = self
            .outstanding
            .count
            .lock()
            .map_err(|_| "writer poisoned")?;
        *count += 1;
        self.outstanding
            .final_reported
            .store(false, Ordering::Relaxed);
        drop(count);
        let mut writer = self.writer.lock().map_err(|_| "writer poisoned")?;
        let writer = writer.get_or_insert_with(|| self.start_writer());
        let chunks = if folder == Folder::Region {
            batch.len()
        } else {
            0
        };
        self.outstanding.chunks.fetch_add(chunks, Ordering::Release);
        if writer.send.send((folder, batch)).is_err() {
            self.outstanding.chunks.fetch_sub(chunks, Ordering::Release);
            *self
                .outstanding
                .error
                .lock()
                .map_err(|_| "writer poisoned")? = Some("the region writer stopped".into());
            *self
                .outstanding
                .count
                .lock()
                .map_err(|_| "writer poisoned")? -= 1;
            self.outstanding.done.notify_all();
            return Err("the region writer stopped".into());
        }
        Ok(())
    }
    fn start_writer(&self) -> Writer {
        let (send, receive) = mpsc::channel::<WriteBatch>();
        let root = self.root.clone();
        let (regions, entity_regions, poi_regions) = (
            self.regions.clone(),
            self.entity_regions.clone(),
            self.poi_regions.clone(),
        );
        let pending = self.pending.clone();
        let outstanding = self.outstanding.clone();
        let backend = self.backend.clone();
        // Encoding a record can enter a wasm mod, which needs the guest stack.
        let thread = horizon_guest_stack::spawn("horizon-region-writer".into(), move || {
            let mut buffer: std::collections::VecDeque<WriteBatch> =
                std::collections::VecDeque::new();
            const MAX_BATCH_CHUNKS: usize = 64;
            loop {
                // A writer can sleep for the rest of a server's empty spell. Collect
                // its heap when asked, after dropping the last batch and its locks.
                horizon_threads::release_if_asked();
                let (kind, mut batch) = if let Some(next) = buffer.pop_front() {
                    next
                } else {
                    match receive.recv_timeout(horizon_threads::RELEASE_POLL) {
                        Ok(next) => next,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                };
                let mut batch_count = 1;
                while batch.len() < MAX_BATCH_CHUNKS
                    && let Ok(next) = receive.try_recv()
                {
                    if next.0 == kind {
                        batch.extend(next.1);
                        batch_count += 1;
                    } else {
                        buffer.push_back(next);
                        break;
                    }
                }
                let cache = match kind {
                    Folder::Region => &regions,
                    Folder::Entities => &entity_regions,
                    Folder::Poi => &poi_regions,
                };
                let folder = kind.name();
                let mut failures = WriteFailures::default();
                // A store panic must neither end the writer nor acknowledge
                // records for which the backend gave us no durability result.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut resolved = Vec::with_capacity(batch.len());
                    for (key, record, seq) in &batch {
                        // Producers can submit out of registration order. A missing
                        // entry means a newer write already finished.
                        let current = pending
                            .lock()
                            .map_err(|_| "pending writes poisoned")?
                            .get(&(kind, key.0, key.1))
                            .is_some_and(|p| p.0 == *seq);
                        if !current {
                            continue;
                        }
                        // A queued POI snapshot describes its chunk's new blocks.
                        // Leave the previous claims with the previous terrain.
                        if matches!(record, Record::Poi(..))
                            && outstanding.rejected.lock().unwrap().contains_key(&(
                                Folder::Region,
                                key.0,
                                key.1,
                            ))
                        {
                            continue;
                        }
                        match resolve_poi(&root, cache, backend.as_deref(), *key, record) {
                            Ok(Some(record)) => resolved.push((*key, record)),
                            Ok(None) => {}
                            Err(error) => failures.reject(folder, *key, error),
                        }
                    }
                    let records: Vec<_> = resolved.iter().map(|(k, r)| (*k, r)).collect();
                    write_region_batch(
                        &root,
                        cache,
                        folder,
                        backend.as_deref(),
                        &records,
                        &mut failures,
                    );
                    Ok::<_, &str>(())
                }));
                let fatal = match result {
                    Ok(Ok(())) => None,
                    Ok(Err(message)) => Some(message.to_owned()),
                    Err(payload) => {
                        let message = payload
                            .downcast_ref::<&str>()
                            .copied()
                            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                            .unwrap_or_default();
                        Some(format!("the region writer panicked: {message}"))
                    }
                };
                if let Some(error) = fatal {
                    failures.fail(batch.iter().map(|(key, _, _)| *key), error);
                }
                if let Some(error) = failures.batch {
                    let message = format!("failed to write {folder} files: {error}");
                    log::warn!("Horizon: {message}");
                    *outstanding.error.lock().unwrap() = Some(message);
                }
                for (&(x, z), error) in &failures.records {
                    crate::chunk_io::report_save_failure(&root, x, z, error);
                }
                if let Ok(mut pending) = pending.lock() {
                    let mut rejected = outstanding.rejected.lock().unwrap();
                    for (k, _, seq) in &batch {
                        let key = (kind, k.0, k.1);
                        if pending.get(&key).is_some_and(|p| p.0 == *seq) {
                            if let Some(error) = failures.records.remove(k) {
                                rejected.insert(key, error);
                            } else {
                                pending.remove(&key);
                                rejected.remove(&key);
                            }
                        }
                    }
                }
                if kind == Folder::Region {
                    outstanding.chunks.fetch_sub(batch.len(), Ordering::Release);
                }
                if let Ok(mut count) = outstanding.count.lock() {
                    *count -= batch_count;
                    outstanding.done.notify_all();
                }
            }
        })
        .expect("spawn region writer");
        Writer { send, thread }
    }
    /// Terrain and POI snapshots still needing a save. Entity saves are
    /// selected independently of the level's dirty terrain.
    pub fn failed_chunk_writes(&self) -> HashSet<(i32, i32)> {
        self.outstanding
            .rejected
            .lock()
            .unwrap()
            .keys()
            .filter_map(|&(folder, x, z)| (folder != Folder::Entities).then_some((x, z)))
            .collect()
    }

    /// Wait for the writer to drain and sync. Record encoding failures are
    /// reported individually and stay pending; a store or sync error fails
    /// every barrier, including a later shutdown.
    pub fn flush(&self) -> Result<()> {
        let mut count = self
            .outstanding
            .count
            .lock()
            .map_err(|_| "writer poisoned")?;
        while *count > 0 {
            count = self
                .outstanding
                .done
                .wait(count)
                .map_err(|_| "writer poisoned")?;
        }
        drop(count);
        // The writes are on disk: their counters are final for this save.
        self.report_final_stats();
        self.write_result()
    }
    /// Print the save-palette counters for the writes now on disk, and mark
    /// the drain reported so a later [`Self::writes_finished`] poll at no
    /// outstanding writes does not print them again. The mark is taken under
    /// the count lock, as in [`Self::submit`], and only when no newer write
    /// has been queued since the drain this flush waited for: that drain
    /// still owes (and will get) its own final line.
    fn report_final_stats(&self) {
        if let Ok(count) = self.outstanding.count.lock()
            && *count == 0
        {
            self.outstanding
                .final_reported
                .store(true, Ordering::Relaxed);
        }
        section_nbt::report_final(&self.section_palettes);
    }
    /// Wait until queued chunk writes drop below `limit` (or all writes finish).
    pub(super) fn wait_for_chunk_writes_below(&self, limit: usize) -> Result<()> {
        let mut count = self
            .outstanding
            .count
            .lock()
            .map_err(|_| "writer poisoned")?;
        while *count > 0 && self.outstanding.chunks.load(Ordering::Acquire) >= limit {
            count = self
                .outstanding
                .done
                .wait(count)
                .map_err(|_| "writer poisoned")?;
        }
        self.write_result()
    }
    /// `ChunkMap.activeChunkWrites`: chunk records, excluding entity/POI IO.
    pub fn active_chunk_writes(&self) -> usize {
        self.outstanding.chunks.load(Ordering::Acquire)
    }
    /// Poll the same drain as `flush` without blocking. Store errors remain visible
    /// to every waiter, including a later synchronous shutdown. The first poll
    /// to find no writes outstanding prints the final save-palette counters
    /// (once per drain), as [`Self::flush`] does: a save awaited only by
    /// polling, such as a control save, still ends with its counters complete.
    pub fn writes_finished(&self) -> Result<bool> {
        let count = self
            .outstanding
            .count
            .lock()
            .map_err(|_| "writer poisoned")?;
        self.write_result()?;
        if *count == 0
            && !self
                .outstanding
                .final_reported
                .swap(true, Ordering::Relaxed)
        {
            section_nbt::report_final(&self.section_palettes);
        }
        Ok(*count == 0)
    }
    fn write_result(&self) -> Result<()> {
        match &*self
            .outstanding
            .error
            .lock()
            .map_err(|_| "writer poisoned")?
        {
            Some(error) => Err(error.clone().into()),
            None => Ok(()),
        }
    }
}

impl Drop for SaveDir {
    /// Finish queued writes before the world is let go.
    fn drop(&mut self) {
        if let Some(writer) = self.writer.get_mut().ok().and_then(Option::take) {
            drop(writer.send);
            let _ = writer.thread.join();
        }
    }
}
