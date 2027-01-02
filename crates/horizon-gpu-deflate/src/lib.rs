//! Saved chunks' NBT into zlib streams on a GPU, many at a time. Any inflater reads them; they are a few
//! percent longer than zlib's own.
//!
//! The shaders find the matches and count the symbols, the CPU makes each stream's Huffman codes from the
//! counts, and the shaders write the bits.
mod huffman;

use flate2::{Decompress, FlushDecompress, Status};
use horizon_gpu_compute::{Frame, Gpu, Groups, Kit, Memory, Program, Step};
use huffman::{DISTANCES, END, LITERALS};
use std::{
    cell::RefCell,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Instant,
};

pub use horizon_gpu_compute::Error;

/// Bytes of a piece, which has a lane (`common.glsl`, as are the next two).
const PIECE: usize = 8192;
const SYMBOLS: usize = 320;
const HEADS: usize = 4096;
/// Input bytes of one run; more streams take more runs.
const DATA: usize = 16 << 20;
/// Output bytes of one run.
const OUT: usize = 8 << 20;
const PIECES: usize = DATA / PIECE + Deflater::BATCH;
/// Successful streams before the driver is marked proven. Save verification continues afterwards.
const PROOF: u64 = 512;

macro_rules! shader {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("../shaders/spv/", $name, ".spv")).as_slice(),
        )
    };
}

fn run(shader: &'static str, pieces: usize, groups: [u32; 3]) -> Step {
    Step::Run {
        shader,
        push: vec![pieces as u32],
        groups: Groups::Direct(groups),
    }
}
/// `unit` bytes of `from` for each that word `word` of `job` counts.
fn back(from: &'static str, to: &'static str, word: usize, unit: usize) -> Step {
    Step::CopyCounted {
        from,
        to,
        counts: "job",
        word,
        unit: unit as u64,
    }
}
/// Matching and counting.
fn find(pieces: usize) -> Vec<Step> {
    let lanes = [pieces.div_ceil(32) as u32, 1, 1];
    vec![
        Step::Fill("heads", u32::MAX),
        Step::Fill("hist", 0),
        Step::Time,
        run("index", pieces, lanes),
        Step::Time,
        run("match", pieces, [(PIECE / 256) as u32, pieces as u32, 1]),
        Step::Time,
        run("parse", pieces, lanes),
        Step::Time,
        back("hist", "counted", 0, SYMBOLS * 4),
        back("sums", "summed", 0, 8),
    ]
}
/// Writing the bits. As many clock steps as [`find`]: the kit waits for every one of them.
fn write(pieces: usize) -> Vec<Step> {
    vec![
        Step::Fill("bits", 0),
        Step::Time,
        run("emit", pieces, [pieces.div_ceil(32) as u32, 1, 1]),
        Step::Time,
        Step::Time,
        Step::Time,
        back("bits", "written", 1, 4),
    ]
}

fn program() -> Result<Program, Error> {
    let shaders = [
        shader!("index"),
        shader!("match"),
        shader!("parse"),
        shader!("emit"),
    ];
    let shaders = shaders
        .into_iter()
        .map(|(name, bytes)| {
            let words = bytes.as_chunks::<4>().0.iter();
            (name, words.map(|w| u32::from_le_bytes(*w)).collect())
        })
        .collect();
    let bytes = |n: usize| n as u64;
    Ok(Program {
        shaders,
        buffers: vec![
            // With room for a read of a word past the last byte.
            ("data", Memory::Input(bytes(DATA + 8))),
            ("pieces", Memory::Input(bytes(PIECES * 16))),
            ("heads", Memory::Gpu(bytes(PIECES * HEADS * 2))),
            ("prev", Memory::Gpu(bytes(DATA * 2))),
            ("best", Memory::Gpu(bytes(DATA * 4))),
            ("hist", Memory::Gpu(bytes(PIECES * SYMBOLS * 4))),
            ("sums", Memory::Gpu(bytes(PIECES * 8))),
            ("codes", Memory::Input(bytes(Deflater::BATCH * SYMBOLS * 4))),
            ("emits", Memory::Input(bytes(PIECES * 12))),
            ("bits", Memory::Gpu(bytes(OUT))),
            // How many pieces and output words to read back.
            ("job", Memory::Input(8)),
            ("counted", Memory::Output(bytes(PIECES * SYMBOLS * 4))),
            ("summed", Memory::Output(bytes(PIECES * 8))),
            ("written", Memory::Output(bytes(OUT))),
        ],
        bind: vec![
            "data", "pieces", "heads", "prev", "best", "hist", "sums", "codes", "emits", "bits",
        ],
        steps: find(1),
        seeded: Vec::new(),
        data: Vec::new(),
        frames: 1,
    })
}

/// What a run did, for the log.
#[derive(Default)]
struct Totals {
    runs: u64,
    streams: u64,
    read: u64,
    written: u64,
    tokens: u64,
    /// GPU milliseconds of index, match, parse and emit.
    gpu: [f64; 4],
    millis: f64,
}

/// Whether `stream` is exactly one complete zlib stream of `input`, with its checksum. `decoder` and
/// `read` are only scratch, for reuse: one spare byte of `read` lets the decoder reach the trailer and
/// bounds excess output.
fn matches_input(
    input: &[u8],
    stream: &[u8],
    decoder: &mut Decompress,
    read: &mut Vec<u8>,
) -> bool {
    decoder.reset(true);
    if read.len() <= input.len() {
        read.resize(input.len() + 1, 0);
    }
    let room = &mut read[..=input.len()];
    matches!(
        decoder.decompress(stream, room, FlushDecompress::Finish),
        Ok(Status::StreamEnd)
    ) && decoder.total_in() == stream.len() as u64
        && decoder.total_out() == input.len() as u64
        && &room[..input.len()] == input
}

/// Whether `stream`, from [`Deflater::deflate`], is one whole zlib stream of exactly `input`. Each
/// thread keeps a decoder.
pub fn inflates_to(input: &[u8], stream: &[u8]) -> bool {
    thread_local! {
        static SCRATCH: RefCell<(Decompress, Vec<u8>)> =
            RefCell::new((Decompress::new(true), Vec::new()));
    }
    SCRATCH.with_borrow_mut(|(decoder, read)| matches_input(input, stream, decoder, read))
}

/// Whether a [`Deflater`] has stopped, and why it matters to the driver's folder.
#[derive(Default)]
struct State {
    /// After a GPU error or a wrong result, the CPU does everything.
    closed: bool,
    /// A stream was not its input.
    wrong: bool,
}
impl State {
    /// What the checks so far say of the program, if anything: true that it is proven, false that it is
    /// refused. A wrong stream counts also after a GPU error has stopped the rest.
    fn checked(&mut self, proven: bool, right: u64, wrong: bool) -> Option<bool> {
        if wrong {
            let first = !self.wrong;
            (self.closed, self.wrong) = (true, true);
            first.then_some(false)
        } else {
            (!self.closed && !proven && right >= PROOF).then_some(true)
        }
    }
}

pub struct Deflater {
    kit: Kit,
    state: State,
    totals: Totals,
}

impl Deflater {
    /// Most streams a call takes.
    pub const BATCH: usize = 128;
    /// Longest stream it takes.
    pub const LARGEST: usize = 256 << 10;

    /// Compiles the shaders, which can take seconds the first time.
    pub fn open(gpu: &Arc<Gpu>) -> Result<Self, Error> {
        let program = program()?;
        let proof = gpu.proof(&program);
        Ok(Self {
            kit: Kit::open(gpu, program, proof)?,
            state: State::default(),
            totals: Totals::default(),
        })
    }

    /// Each input as a whole zlib stream (header, deflate blocks, adler32), or None for the caller to do on the CPU
    /// (too long, did not fit, GPU error). A save can replace the only copy of a chunk: the caller checks every
    /// stream with [`inflates_to`] before it uses it, even on proven devices, and reports with [`Self::checked`].
    pub fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>> {
        let mut out = vec![None; streams.len()];
        let fits = |s: &[u8]| !s.is_empty() && s.len() <= Self::LARGEST;
        let mut at = 0;
        while at < streams.len() && !self.state.closed {
            let (mut round, mut bytes) = (Vec::new(), 0);
            while at < streams.len() && round.len() < Self::BATCH {
                if fits(streams[at]) {
                    let next = bytes + streams[at].len().next_multiple_of(4);
                    if next > DATA {
                        break;
                    }
                    bytes = next;
                    round.push(at);
                }
                at += 1;
            }
            if round.is_empty() {
                continue;
            }
            let inputs: Vec<&[u8]> = round.iter().map(|&i| streams[i]).collect();
            match self.round(&inputs) {
                Ok(made) => {
                    for (&i, stream) in round.iter().zip(made) {
                        out[i] = stream;
                    }
                }
                Err(why) => {
                    log::warn!("Horizon: no more compression on the GPU: {why}");
                    self.state.closed = true;
                }
            }
        }
        out
    }

    /// Whether it makes no more streams, after a GPU error or a wrong result.
    pub fn closed(&self) -> bool {
        self.state.closed
    }

    /// How the checks of this deflater's streams went: `right` were their input, and `wrong` says that one
    /// was not, after which it makes no more.
    pub fn checked(&mut self, right: u64, wrong: bool) {
        match self.state.checked(self.kit.proven(), right, wrong) {
            Some(true) => self.kit.prove(),
            Some(false) => self.kit.refuse(),
            None => {}
        }
    }

    /// One run over streams that fit it.
    fn round(&mut self, streams: &[&[u8]]) -> Result<Vec<Option<Vec<u8>>>, Error> {
        let start = Instant::now();
        let frame = self.kit.wake()?.pop().ok_or("no frame")?;
        let (bytes, pieces, firsts) = place(&frame, streams);
        frame.words("job")[0].store(pieces as u32, Relaxed);
        let used = [("data", bytes as u64), ("pieces", pieces as u64 * 16)];
        self.kit.run_steps(&mut find(pieces), &frame, &used)?;
        let times = self.kit.times();
        for (total, ms) in self.totals.gpu.iter_mut().zip(&times) {
            *total += ms;
        }

        let counted = frame.words("counted");
        // Before the counts size anything: a wrong one could overflow, or send `emit.comp` past its piece.
        let sound = streams.iter().zip(&firsts).all(|(stream, &first)| {
            (stream.chunks(PIECE).enumerate()).all(|(k, piece)| {
                let row = &counted[(first + k) * SYMBOLS..][..SYMBOLS];
                let row = std::array::from_fn(|i| row[i].load(Relaxed));
                row_is_sound(&row, piece.len())
            })
        });
        if !sound {
            log::error!("Horizon: the GPU's symbol counts for a chunk contradict each other");
            self.checked(0, true);
            return Ok(vec![None; streams.len()]);
        }
        let summed = frame.words("summed");
        let (codes, emits) = (frame.words("codes"), frame.words("emits"));
        let mut plans = Vec::with_capacity(streams.len());
        let mut words = 0;
        for (i, stream) in streams.iter().enumerate() {
            let own = firsts[i]..firsts[i] + stream.len().div_ceil(PIECE);
            let mut counts = [0u32; SYMBOLS];
            for piece in own.clone() {
                let row = &counted[piece * SYMBOLS..][..SYMBOLS];
                for (sum, count) in counts.iter_mut().zip(row) {
                    *sum += count.load(Relaxed);
                }
            }
            self.totals.tokens += u64::from(counts[LITERALS + DISTANCES + 1]);
            counts[END] = 1;
            let literals = huffman::lengths(&counts[..LITERALS], 15);
            let distances = huffman::lengths(&counts[LITERALS..][..DISTANCES], 15);
            let header = huffman::header(&literals, &distances);
            let lengths: Vec<u8> = literals.iter().chain(&distances).copied().collect();
            let mut table = huffman::codes(&literals);
            table.extend(huffman::codes(&distances));
            for (to, &code) in codes[i * SYMBOLS..].iter().zip(&table) {
                to.store(code, Relaxed);
            }
            // Where each piece's bits start.
            let mut bit = header.len;
            let mut places = Vec::with_capacity(own.len());
            for piece in own.clone() {
                let row = &counted[piece * SYMBOLS..][..SYMBOLS];
                let symbols = row.iter().zip(&lengths);
                let symbols = symbols.map(|(c, &l)| c.load(Relaxed) * u32::from(l));
                let extra = row[LITERALS + DISTANCES].load(Relaxed);
                let tokens = row[LITERALS + DISTANCES + 1].load(Relaxed);
                places.push((bit, tokens));
                bit += (symbols.sum::<u32>() + extra) as usize;
            }
            let end = table[END];
            let len = bit + (end >> 16) as usize;
            let fits = words + len.div_ceil(32) <= OUT / 4;
            for (piece, (at, tokens)) in own.clone().zip(places) {
                let to = &emits[piece * 3..][..3];
                to[0].store((words * 32 + at) as u32, Relaxed);
                to[1].store(if fits { tokens } else { 0 }, Relaxed);
                to[2].store(i as u32, Relaxed);
            }
            let (mut a, mut b) = (1u64, 0u64);
            let mut left = stream.len();
            for piece in own {
                let n = left.min(PIECE);
                left -= n;
                let sum = |w: usize| u64::from(summed[piece * 2 + w].load(Relaxed));
                b = (b + a * n as u64 + sum(1)) % 65521;
                a = (a + sum(0)) % 65521;
            }
            plans.push(fits.then_some(Plan {
                word: words,
                header,
                end,
                end_at: bit,
                len,
                adler: (b << 16 | a) as u32,
            }));
            if fits {
                words += len.div_ceil(32);
            }
        }

        frame.words("job")[1].store(words as u32, Relaxed);
        let used = [
            ("codes", (streams.len() * SYMBOLS * 4) as u64),
            ("emits", pieces as u64 * 12),
        ];
        self.kit.run_steps(&mut write(pieces), &frame, &used)?;
        self.totals.gpu[3] += self.kit.times().first().copied().unwrap_or(0.0);

        let written = frame.words("written");
        let out: Vec<_> = plans
            .into_iter()
            .map(|plan| plan.map(|plan| plan.stream(&written[plan.word..])))
            .collect();
        self.log(streams, &out, start);
        Ok(out)
    }

    fn log(&mut self, streams: &[&[u8]], out: &[Option<Vec<u8>>], start: Instant) {
        let totals = &mut self.totals;
        totals.runs += 1;
        totals.streams += streams.len() as u64;
        totals.read += streams.iter().map(|s| s.len() as u64).sum::<u64>();
        totals.written += out.iter().flatten().map(|s| s.len() as u64).sum::<u64>();
        totals.millis += start.elapsed().as_secs_f64() * 1e3;
        if totals.runs.is_power_of_two() {
            let n = totals.streams as f64;
            let [index, matched, parse, emit] = totals.gpu.map(|ms| ms / n);
            log::info!(
                "Horizon: {} streams compressed on the GPU in {} runs, {:.0} to {:.0} bytes and {:.0} tokens each; \
                 GPU ms each: index {index:.4}, match {matched:.4}, parse {parse:.4}, emit {emit:.4}; {:.4} ms each in all",
                totals.streams,
                totals.runs,
                totals.read as f64 / n,
                totals.written as f64 / n,
                totals.tokens as f64 / n,
                totals.millis / n,
            );
        }
    }
}

/// Whether `parse.comp` can have made this row of counts of a piece of `len` bytes: a literal or a match a
/// token, a distance a match, at most 5 + 13 extra bits a match, and no end of block, which the CPU adds.
fn row_is_sound(row: &[u32; SYMBOLS], len: usize) -> bool {
    let sum = |counts: &[u32]| counts.iter().map(|&c| u64::from(c)).sum::<u64>();
    let tokens = u64::from(row[LITERALS + DISTANCES + 1]);
    let matches = sum(&row[END + 1..LITERALS]);
    row[END] == 0
        && tokens <= len as u64
        && tokens == sum(&row[..LITERALS])
        && matches == sum(&row[LITERALS..][..DISTANCES])
        && u64::from(row[LITERALS + DISTANCES]) <= matches * 18
}

/// Writes the streams and their pieces to the frame: the bytes used, the pieces, and each stream's first.
fn place(frame: &Frame, streams: &[&[u8]]) -> (usize, usize, Vec<usize>) {
    let (data, table) = (frame.words("data"), frame.words("pieces"));
    let (mut at, mut pieces) = (0, 0);
    let mut firsts = Vec::with_capacity(streams.len());
    for stream in streams {
        let (words, rest) = stream.as_chunks::<4>();
        for (to, from) in data[at / 4..].iter().zip(words) {
            to.store(u32::from_le_bytes(*from), Relaxed);
        }
        if !rest.is_empty() {
            let mut last = [0; 4];
            last[..rest.len()].copy_from_slice(rest);
            data[at / 4 + words.len()].store(u32::from_le_bytes(last), Relaxed);
        }
        firsts.push(pieces);
        for k in 0..stream.len().div_ceil(PIECE) {
            let piece = [
                at + k * PIECE,
                (stream.len() - k * PIECE).min(PIECE),
                at + stream.len(),
                k,
            ];
            for (to, word) in table[pieces * 4..].iter().zip(piece) {
                to.store(word as u32, Relaxed);
            }
            pieces += 1;
        }
        at += stream.len().next_multiple_of(4);
    }
    (at, pieces, firsts)
}

/// What the CPU adds to a stream's bits.
struct Plan {
    /// Where its words start in the output.
    word: usize,
    header: huffman::Bits,
    /// The end-of-block code and its place.
    end: u32,
    end_at: usize,
    /// Bits up to the checksum.
    len: usize,
    adler: u32,
}
impl Plan {
    fn stream(&self, written: &[std::sync::atomic::AtomicU32]) -> Vec<u8> {
        let count = self.len.div_ceil(32);
        let mut words: Vec<u32> = written[..count].iter().map(|w| w.load(Relaxed)).collect();
        for (to, word) in words.iter_mut().zip(&self.header.words) {
            *to |= word;
        }
        let mut end = huffman::Bits {
            len: self.end_at % 32,
            words: Vec::new(),
        };
        end.words.resize(usize::from(end.len > 0), 0);
        end.put(self.end & 0xffff, self.end >> 16);
        for (to, word) in words[self.end_at / 32..].iter_mut().zip(&end.words) {
            *to |= word;
        }
        let mut stream = Vec::with_capacity(count * 4 + 4);
        stream.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        stream.truncate(self.len.div_ceil(8));
        stream.extend(self.adler.to_be_bytes());
        stream
    }
}

#[cfg(test)]
mod tests {
    use super::{State, inflates_to, row_is_sound};

    #[test]
    fn counts_that_contradict_each_other_are_not_used() {
        // Two literals and a match with the most extra bits, of a piece of 261 bytes.
        let mut row = [0; 320];
        (row[97], row[98], row[284], row[286 + 29]) = (1, 1, 1, 1);
        (row[316], row[317]) = (18, 3);
        assert!(row_is_sound(&row, 261));
        assert!(row_is_sound(&[0; 320], 0));
        assert!(!row_is_sound(&row, 2));
        for (word, count) in [
            (256, 1),
            (97, u32::MAX),
            (284, 0),
            (286 + 29, 2),
            (316, 19),
            (317, 4),
            (317, u32::MAX),
        ] {
            let mut wrong = row;
            wrong[word] = count;
            assert!(!row_is_sound(&wrong, 261), "word {word} = {count}");
        }
    }

    #[test]
    fn a_wrong_stream_refuses_once_also_after_a_gpu_error() {
        // A later batch's GPU error stopped it before this batch's check came back.
        let mut state = State {
            closed: true,
            wrong: false,
        };
        assert_eq!(state.checked(false, 512, false), None);
        assert_eq!(state.checked(false, 512, true), Some(false));
        assert_eq!(state.checked(false, 512, true), None);
        let mut state = State::default();
        assert_eq!(state.checked(false, 511, false), None);
        assert_eq!(state.checked(false, 512, false), Some(true));
        assert_eq!(state.checked(true, 600, true), Some(false));
        assert!(state.closed);
        assert_eq!(state.checked(false, 600, false), None);
    }

    #[test]
    fn only_a_complete_zlib_stream_of_the_saved_bytes_is_accepted() {
        let stream = [
            0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 7, 0, 6, 0x2c, 2, 0x15,
        ];
        assert!(inflates_to(b"hello", &stream));
        assert!(!inflates_to(b"other", &stream));
        assert!(!inflates_to(b"hell", &stream));
        // The payload is complete, but the checksum is truncated.
        assert!(!inflates_to(b"hello", &stream[..12]));
        let mut trailing = stream.to_vec();
        trailing.push(0);
        assert!(!inflates_to(b"hello", &trailing));
    }
}
