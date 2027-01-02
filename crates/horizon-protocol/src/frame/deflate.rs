//! A zlib compressor for one large packet that is whole in memory, such as a chunk.
//!
//! zlib's own works on a stream: it copies the input through a sliding window, and a body's 32 KiB
//! history with it. Here the body is its own window. On chunk packets it takes about 30 % less
//! time than zlib-rs at level 2, for about 2 % more bytes.
use std::ops::Range;

/// log2 of the places [`Deflater::seen`] holds.
const HASH_BITS: u32 = 13;
/// How far back deflate can copy from.
const WINDOW: usize = 32 << 10;
/// The longest copy one deflate symbol makes.
const MAX_COPY: usize = 258;
/// Copies per block: past this its codes are written, and new ones made for what follows.
const BLOCK_COPIES: usize = 16 << 10;
/// The symbol after a block's last one.
const END: usize = 256;
/// The order a block's header lists the code lengths' own code lengths in (RFC 1951, 3.2.7).
const HEADER_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// `literals` bytes as they are, then `length` bytes again from `distance` back.
#[derive(Clone, Copy)]
struct Copy {
    literals: u32,
    length: u16,
    /// One less than the distance.
    back: u16,
}

pub(super) struct Deflater {
    /// Where four bytes with each hash were last seen.
    seen: Box<[u32]>,
    copies: Vec<Copy>,
    /// How often the block uses each literal or length symbol, and each distance symbol.
    symbols: [u32; 286],
    distances: [u32; 30],
}

impl Deflater {
    pub(super) fn new() -> Self {
        Self {
            seen: vec![0; 1 << HASH_BITS].into(),
            copies: Vec::new(),
            symbols: [0; 286],
            distances: [0; 30],
        }
    }

    /// Append `body` to `out` as one zlib stream.
    pub(super) fn zlib(&mut self, body: &[u8], out: &mut Vec<u8>) {
        // Deflate with a 32 KiB window, by a fast compressor.
        out.extend_from_slice(&[0x78, 0x01]);
        self.seen.fill(0);
        let mut bits = Bits {
            at: out.len(),
            out,
            held: 0,
            count: 0,
        };
        // Every read below is of up to eight bytes.
        let end = body.len().saturating_sub(8);
        let (mut at, mut literals, mut block) = (0, 0, 0);
        while at < end {
            let next = four(body, at);
            let seen = std::mem::replace(&mut self.seen[hash(next)], at as u32) as usize;
            if seen >= at || at - seen > WINDOW || four(body, seen) != next {
                at += 1;
                continue;
            }
            let length = 4 + common(body, seen + 4, at + 4);
            self.copy(&body[literals..at], length, at - seen);
            let after = at + length;
            if after < end {
                // Of the bytes copied, remember only the edges.
                for place in [at + 1, after - 2, after - 1] {
                    self.seen[hash(four(body, place))] = place as u32;
                }
            }
            (at, literals) = (after, after);
            if self.copies.len() >= BLOCK_COPIES {
                self.block(&mut bits, body, block..after, false);
                block = after;
            }
        }
        count(&mut self.symbols, &body[literals..]);
        self.block(&mut bits, body, block..body.len(), true);
        bits.align();
        let end = bits.at;
        out.truncate(end);
        out.extend_from_slice(&zlib_rs::adler32::adler32(1, body).to_be_bytes());
    }

    fn copy(&mut self, literals: &[u8], mut length: usize, distance: usize) {
        count(&mut self.symbols, literals);
        let back = (distance - 1) as u16;
        let symbol = distance_symbol(back).0;
        let mut literals = literals.len() as u32;
        while length > 0 {
            // No copy is shorter than three bytes, so leave at least that many.
            let part = match length {
                259 | 260 => length - 3,
                _ => length.min(MAX_COPY),
            };
            self.symbols[length_symbol(part).0] += 1;
            self.distances[symbol] += 1;
            self.copies.push(Copy {
                literals,
                length: part as u16,
                back,
            });
            literals = 0;
            length -= part;
        }
    }

    /// Write `body[range]`, which the copies so far and the literals after them make up.
    fn block(&mut self, bits: &mut Bits, body: &[u8], range: Range<usize>, last: bool) {
        self.symbols[END] = 1;
        let symbols = Codes::new(&self.symbols, 15);
        let distances = Codes::new(&self.distances, 15);
        let extra: u32 = (self.copies.iter())
            .map(|c| length_symbol(c.length.into()).2 + distance_symbol(c.back).2)
            .sum();
        let coded = symbols.cost(&self.symbols) + distances.cost(&self.distances) + extra as usize;
        // An empty last block still has to end the stream, which its codes do.
        if !range.is_empty() && coded / 8 >= range.len() {
            bits.stored(&body[range], last);
        } else {
            // A header takes at most 320 lengths of 14 bits and 74 bits before them.
            bits.room(coded / 8 + 600);
            header(bits, &symbols, &distances, last);
            let lengths: [(u64, u32); MAX_COPY + 1] = std::array::from_fn(|length| {
                if length < 3 {
                    return (0, 0);
                }
                let (symbol, rest, extra) = length_symbol(length);
                let (code, size) = symbols.get(symbol);
                (code | u64::from(rest) << size, size + extra)
            });
            let mut at = range.start;
            for copy in &self.copies {
                let from = at + copy.literals as usize;
                bits.literals(&symbols, &body[at..from]);
                at = from + usize::from(copy.length);
                let (code, size) = lengths[usize::from(copy.length)];
                bits.add(code, size);
                let (symbol, rest, extra) = distance_symbol(copy.back);
                let (code, size) = distances.get(symbol);
                bits.add(code | u64::from(rest) << size, size + extra);
                bits.flush();
            }
            bits.literals(&symbols, &body[at..range.end]);
            bits.code(symbols.get(END));
        }
        self.copies.clear();
        self.symbols.fill(0);
        self.distances.fill(0);
    }
}

fn four(body: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(body[at..at + 4].try_into().unwrap())
}

fn hash(four: u32) -> usize {
    (four.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
}

/// How many bytes from `a` on equal those from `b` on.
fn common(body: &[u8], mut a: usize, mut b: usize) -> usize {
    let start = b;
    while b + 8 <= body.len() {
        let eight = |at: usize| u64::from_le_bytes(body[at..at + 8].try_into().unwrap());
        let differ = eight(a) ^ eight(b);
        if differ != 0 {
            return b - start + (differ.trailing_zeros() / 8) as usize;
        }
        (a, b) = (a + 8, b + 8);
        // A long run, such as a section's light: go on in bigger steps.
        while b - start >= 32 && b + 32 <= body.len() && body[a..a + 32] == body[b..b + 32] {
            (a, b) = (a + 32, b + 32);
        }
    }
    while b < body.len() && body[a] == body[b] {
        (a, b) = (a + 1, b + 1);
    }
    b - start
}

fn count(symbols: &mut [u32; 286], literals: &[u8]) {
    for &byte in literals {
        symbols[usize::from(byte)] += 1;
    }
}

/// The symbol of a copy's length, and the value and number of the bits after it.
fn length_symbol(length: usize) -> (usize, u32, u32) {
    let from_three = length as u32 - 3;
    match from_three {
        255 => (285, 0, 0),
        0..8 => (257 + from_three as usize, 0, 0),
        _ => {
            let extra = from_three.ilog2() - 2;
            let symbol = 257 + 4 * extra + (from_three >> extra);
            (symbol as usize, from_three & ((1 << extra) - 1), extra)
        }
    }
}

/// [`length_symbol`] of a distance, given one less than it.
fn distance_symbol(back: u16) -> (usize, u32, u32) {
    let back = u32::from(back);
    if back < 4 {
        return (back as usize, 0, 0);
    }
    let extra = back.ilog2() - 1;
    let symbol = 2 * extra + (back >> extra);
    (symbol as usize, back & ((1 << extra) - 1), extra)
}

/// A Huffman code for symbols 0 to `N`.
struct Codes<const N: usize> {
    /// Bits of each symbol's code: 0 for one not used.
    sizes: [u8; N],
    /// Each code, its first bit lowest.
    codes: [u16; N],
}

impl<const N: usize> Codes<N> {
    /// The code for symbols used as often as `uses` says, none longer than `max` bits.
    fn new(uses: &[u32; N], max: usize) -> Self {
        let mut used: Vec<(u32, usize)> = (uses.iter().enumerate())
            .filter(|(_, uses)| **uses > 0)
            .map(|(symbol, uses)| (*uses, symbol))
            .collect();
        // zlib's inflate refuses an incomplete code, and one symbol alone doesn't make a whole one.
        for symbol in (0..N).filter(|s| uses[*s] == 0) {
            if used.len() >= 2 {
                break;
            }
            used.push((1, symbol));
        }
        used.sort_unstable();
        let n = used.len();
        // Join the two lightest nodes until one is left: the leaves are sorted, and the joined
        // nodes come out sorted.
        let mut weights: Vec<u32> = used.iter().map(|(uses, _)| *uses).collect();
        let mut parents = vec![0; 2 * n - 1];
        let (mut leaf, mut joined) = (0, n);
        for node in n..2 * n - 1 {
            let mut weight = 0;
            for _ in 0..2 {
                let lightest = if leaf < n && (joined == node || weights[leaf] <= weights[joined]) {
                    &mut leaf
                } else {
                    &mut joined
                };
                parents[*lightest] = node;
                weight += weights[*lightest];
                *lightest += 1;
            }
            weights.push(weight);
        }
        let mut depths = vec![0; 2 * n - 1];
        // How many codes have each size.
        let mut counts = [0u32; 16];
        for node in (0..2 * n - 2).rev() {
            depths[node] = depths[parents[node]] + 1;
            if node < n {
                counts[depths[node].min(max)] += 1;
            }
        }
        // Codes cut to `max` bits leave too many: make room by lengthening shorter ones.
        let mut taken: u32 = (1..=max).map(|size| counts[size] << (max - size)).sum();
        while taken > 1 << max {
            let shorter = (1..max).rev().find(|size| counts[*size] > 0).unwrap();
            counts[max] -= 1;
            counts[shorter] -= 1;
            counts[shorter + 1] += 2;
            taken -= 1;
        }
        let mut sizes = [0; N];
        let mut rarest = used.iter();
        for size in (1..=max).rev() {
            for (_, symbol) in rarest.by_ref().take(counts[size] as usize) {
                sizes[*symbol] = size as u8;
            }
        }
        // Each size's codes count up from where the shorter ones end, by symbol.
        let mut next = [0u32; 16];
        for size in 1..max {
            next[size + 1] = (next[size] + counts[size]) << 1;
        }
        let codes = std::array::from_fn(|symbol| match usize::from(sizes[symbol]) {
            0 => 0,
            size => {
                next[size] += 1;
                (next[size] as u16 - 1).reverse_bits() >> (16 - size)
            }
        });
        Self { sizes, codes }
    }

    fn get(&self, symbol: usize) -> (u64, u32) {
        (self.codes[symbol].into(), self.sizes[symbol].into())
    }

    /// The bits that symbols used as often as `uses` says take.
    fn cost(&self, uses: &[u32; N]) -> usize {
        let bits = |(uses, size): (&u32, &u8)| *uses as usize * usize::from(*size);
        uses.iter().zip(&self.sizes).map(bits).sum()
    }

    /// The sizes up to the last symbol used, `least` of them at least.
    fn listed(&self, least: usize) -> &[u8] {
        let used = self.sizes.iter().rposition(|size| *size > 0);
        &self.sizes[..used.map_or(0, |last| last + 1).max(least)]
    }
}

/// A block's header: its kind and its two codes, as run-length coded code sizes.
fn header(bits: &mut Bits, symbols: &Codes<286>, distances: &Codes<30>, last: bool) {
    let (symbols, distances) = (symbols.listed(257), distances.listed(1));
    let sizes = [symbols, distances].concat();
    // A symbol, then the value and number of the bits after it.
    let mut runs: Vec<(usize, u64, u32)> = Vec::new();
    let mut uses = [0; 19];
    for run in sizes.chunk_by(|a, b| a == b) {
        let (size, mut left) = (usize::from(run[0]), run.len());
        if size > 0 {
            runs.push((size, 0, 0));
            left -= 1;
        }
        while left >= 3 {
            let (symbol, least, most, extra) = match (size, left) {
                (1.., _) => (16, 3, 6, 2),
                (0, ..11) => (17, 3, 10, 3),
                (0, _) => (18, 11, 138, 7),
            };
            let part = left.min(most);
            runs.push((symbol, (part - least) as u64, extra));
            left -= part;
        }
        runs.extend(std::iter::repeat_n((size, 0, 0), left));
    }
    for (symbol, ..) in &runs {
        uses[*symbol] += 1;
    }
    let codes = Codes::new(&uses, 7);
    let used = (HEADER_ORDER.iter()).rposition(|symbol| codes.sizes[*symbol] > 0);
    let listed = used.map_or(0, |last| last + 1).max(4);
    bits.code((u64::from(last) | 2 << 1, 3));
    bits.code((symbols.len() as u64 - 257, 5));
    bits.code((distances.len() as u64 - 1, 5));
    bits.code((listed as u64 - 4, 4));
    for symbol in &HEADER_ORDER[..listed] {
        bits.code((codes.sizes[*symbol].into(), 3));
    }
    for (symbol, value, extra) in runs {
        bits.code(codes.get(symbol));
        bits.code((value, extra));
    }
}

/// Writes bits into `out`, which already has the [`Bits::room`] for them.
struct Bits<'a> {
    out: &'a mut Vec<u8>,
    at: usize,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    /// Room for `bytes` more, and for the eight that each flush writes.
    fn room(&mut self, bytes: usize) {
        self.out.resize(self.at + bytes + 8, 0);
    }

    /// Hold `size` more bits. After a flush there is room for 56.
    fn add(&mut self, code: u64, size: u32) {
        self.held |= code << self.count;
        self.count += size;
    }

    fn flush(&mut self) {
        self.out[self.at..self.at + 8].copy_from_slice(&self.held.to_le_bytes());
        self.at += (self.count / 8) as usize;
        self.held >>= self.count & !7;
        self.count &= 7;
    }

    fn code(&mut self, (code, size): (u64, u32)) {
        self.add(code, size);
        self.flush();
    }

    fn literals(&mut self, codes: &Codes<286>, literals: &[u8]) {
        // Three codes of up to 15 bits fit between two flushes.
        for three in literals.chunks(3) {
            for &byte in three {
                let (code, size) = codes.get(byte.into());
                self.add(code, size);
            }
            self.flush();
        }
    }

    /// Fill the byte begun with zeros.
    fn align(&mut self) {
        self.room(1);
        self.count = self.count.next_multiple_of(8);
        self.flush();
    }

    /// `bytes` as they are: for what the codes would make bigger.
    fn stored(&mut self, bytes: &[u8], last: bool) {
        let mut parts = bytes.chunks(usize::from(u16::MAX)).peekable();
        while let Some(part) = parts.next() {
            self.room(1);
            self.code((u64::from(last && parts.peek().is_none()), 3));
            self.align();
            self.out.truncate(self.at);
            let size = part.len() as u16;
            self.out.extend_from_slice(&size.to_le_bytes());
            self.out.extend_from_slice(&(!size).to_le_bytes());
            self.out.extend_from_slice(part);
            self.at = self.out.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// The stream `deflater` makes of `body`, once zlib has read it back whole.
    fn checked(deflater: &mut Deflater, body: &[u8]) -> Vec<u8> {
        // After bytes of the caller's, as in a frame.
        let mut out = vec![9; 3];
        deflater.zlib(body, &mut out);
        assert_eq!(out[..3], [9; 3]);
        let mut back = Vec::new();
        let mut zlib = flate2::read::ZlibDecoder::new(&out[3..]);
        zlib.read_to_end(&mut back).unwrap();
        assert!(back == body, "{} bytes", body.len());
        assert_eq!(zlib.total_in() as usize, out.len() - 3);
        out.split_off(3)
    }

    fn random() -> impl FnMut() -> u64 {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        }
    }

    /// One compressor, for every size near an edge of the format and contents from constant to noise.
    #[test]
    fn zlib_reads_back_every_body() {
        let mut random = random();
        let mut deflater = Deflater::new();
        let edges = [
            32_767, 32_768, 32_769, 65_535, 65_536, 131_071, 300_000, 1_000_000,
        ];
        for size in (0..600).chain(edges) {
            let mut body = |byte: &mut dyn FnMut(usize, u64) -> u64| -> Vec<u8> {
                (0..size).map(|i| byte(i, random()) as u8).collect()
            };
            for body in [
                body(&mut |_, _| 0),
                body(&mut |_, r| r),
                body(&mut |_, r| r % 3),
                body(&mut |i, _| i as u64 / 7 % 5),
                body(&mut |_, r| if r % 50 == 0 { r >> 8 } else { 7 }),
                // Four bytes repeat often: more copies than a block holds.
                body(&mut |i, r| if i % 5 == 4 { r } else { 1 }),
            ] {
                checked(&mut deflater, &body);
            }
        }
    }

    /// Each byte twice as rare as the one before would need codes of 20 bits; deflate allows 15.
    #[test]
    fn codes_longer_than_deflate_allows_are_shortened() {
        let mut random = random();
        let body: Vec<u8> = (0..1 << 20)
            .map(|_| (random().trailing_zeros() as u8).wrapping_mul(37))
            .collect();
        checked(&mut Deflater::new(), &body);
        let uses: [u32; 30] = std::array::from_fn(|i| 1 << i);
        for max in [7, 15] {
            let codes = Codes::new(&uses, max);
            let taken: u32 = (codes.sizes.iter())
                .map(|size| 1 << (max - usize::from(*size)))
                .sum();
            assert_eq!(taken, 1 << max, "a complete code of at most {max} bits");
        }
    }

    /// Noise is stored, a few bytes longer than it was, so what fits a frame still does.
    #[test]
    fn noise_hardly_grows() {
        let mut random = random();
        let body: Vec<u8> = (0..1 << 20).map(|_| random() as u8).collect();
        let stream = checked(&mut Deflater::new(), &body);
        assert!(stream.len() < body.len() + 200, "{} bytes", stream.len());
    }
}
