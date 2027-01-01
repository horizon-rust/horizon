//! A stream's Huffman codes and the header that carries them (RFC 1951, 3.2.7), made on the CPU: a few
//! hundred numbers a stream.

/// Literals and lengths, and distances.
pub const LITERALS: usize = 286;
pub const DISTANCES: usize = 30;
pub const END: usize = 256;

/// Bits from the lowest of each word on.
#[derive(Default)]
pub struct Bits {
    pub words: Vec<u32>,
    pub len: usize,
}
impl Bits {
    pub fn put(&mut self, value: u32, n: u32) {
        let (word, shift) = (self.len / 32, self.len % 32);
        self.words.resize((self.len + n as usize).div_ceil(32), 0);
        let wide = u64::from(value) << shift;
        if n > 0 {
            self.words[word] |= wide as u32;
            if shift + n as usize > 32 {
                self.words[word + 1] |= (wide >> 32) as u32;
            }
        }
        self.len += n as usize;
    }
}

/// The code length of each symbol, none over `limit`, for a complete code: two symbols at least get one.
pub fn lengths(counts: &[u32], limit: u8) -> Vec<u8> {
    let mut counts = counts.to_vec();
    let mut used = counts.iter().filter(|&&c| c > 0).count();
    for count in &mut counts {
        if used < 2 && *count == 0 {
            (*count, used) = (1, used + 1);
        }
    }
    loop {
        let mut leaves: Vec<(u64, usize)> = (counts.iter().enumerate())
            .filter(|(_, c)| **c > 0)
            .map(|(symbol, &c)| (u64::from(c), symbol))
            .collect();
        leaves.sort_unstable();
        let n = leaves.len();
        // Two queues: the sorted leaves, and the joined nodes, which come out sorted.
        let mut weight: Vec<u64> = leaves.iter().map(|l| l.0).collect();
        let mut parent = vec![0; 2 * n - 1];
        let (mut leaf, mut node) = (0, n);
        for new in n..2 * n - 1 {
            let mut sum = 0;
            for _ in 0..2 {
                let take = if leaf < n && (node >= new || weight[leaf] <= weight[node]) {
                    leaf += 1;
                    leaf - 1
                } else {
                    node += 1;
                    node - 1
                };
                parent[take] = new;
                sum += weight[take];
            }
            weight.push(sum);
        }
        let mut depth = vec![0u8; 2 * n - 1];
        for i in (0..2 * n - 2).rev() {
            depth[i] = depth[parent[i]].saturating_add(1);
        }
        if depth[..n].iter().all(|&d| d <= limit) {
            let mut lengths = vec![0; counts.len()];
            for (&(_, symbol), &d) in leaves.iter().zip(&depth) {
                lengths[symbol] = d;
            }
            return lengths;
        }
        // Rare: flatter counts make a flatter tree.
        for count in counts.iter_mut().filter(|c| **c > 0) {
            *count = (*count >> 1) | 1;
        }
    }
}

/// The canonical code of each symbol as it is written, `length << 16 | reversed code`.
pub fn codes(lengths: &[u8]) -> Vec<u32> {
    let mut next = [0u32; 17];
    for &len in lengths.iter().filter(|&&l| l > 0) {
        next[usize::from(len) + 1] += 1;
    }
    for len in 1..17 {
        next[len] = (next[len] + next[len - 1]) << 1;
    }
    // `next[len + 1]` counted the codes of length `len`, so `next[len]` is now the first one of its length.
    (lengths.iter())
        .map(|&len| {
            if len == 0 {
                return 0;
            }
            let code = next[usize::from(len)];
            next[usize::from(len)] += 1;
            u32::from(len) << 16 | code.reverse_bits() >> (32 - u32::from(len))
        })
        .collect()
}

/// The zlib header and the start of one last block with these codes.
pub fn header(literals: &[u8], distances: &[u8]) -> Bits {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let count = |l: &[u8], least: usize| {
        (l.iter().rposition(|&l| l > 0))
            .map_or(0, |i| i + 1)
            .max(least)
    };
    let (literal_count, distance_count) = (count(literals, 257), count(distances, 1));
    let all: Vec<u8> = (literals[..literal_count].iter())
        .chain(&distances[..distance_count])
        .copied()
        .collect();
    // (symbol of the code lengths' code, its extra bits and how many)
    let mut runs: Vec<(u8, u32, u32)> = Vec::new();
    let mut at = 0;
    while at < all.len() {
        let len = all[at];
        let mut run = all[at..].iter().take_while(|&&l| l == len).count();
        at += run;
        if len > 0 {
            runs.push((len, 0, 0));
            run -= 1;
        }
        while run >= 3 {
            let (symbol, least, most, bits) = match len {
                0 if run >= 11 => (18, 11, 138, 7),
                0 => (17, 3, 10, 3),
                _ => (16, 3, 6, 2),
            };
            let n = run.min(most);
            runs.push((symbol, (n - least) as u32, bits));
            run -= n;
        }
        runs.extend(std::iter::repeat_n((len, 0, 0), run));
    }
    let mut counts = [0; 19];
    for run in &runs {
        counts[usize::from(run.0)] += 1;
    }
    let small = lengths(&counts, 7);
    let small_codes = codes(&small);
    let small_count = (ORDER.iter().rposition(|&s| small[s] > 0))
        .map_or(0, |i| i + 1)
        .max(4);
    let mut bits = Bits::default();
    bits.put(0x9c78, 16);
    bits.put(1, 1); // the last block
    bits.put(2, 2); // its own codes
    bits.put(literal_count as u32 - 257, 5);
    bits.put(distance_count as u32 - 1, 5);
    bits.put(small_count as u32 - 4, 4);
    for &symbol in &ORDER[..small_count] {
        bits.put(u32::from(small[symbol]), 3);
    }
    for (symbol, extra, extra_bits) in runs {
        let code = small_codes[usize::from(symbol)];
        bits.put(code & 0xffff, code >> 16);
        bits.put(extra, extra_bits);
    }
    bits
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// zlib reads a stream of literals made with these codes, also when the counts ask for codes over the limit.
    #[test]
    fn the_codes_and_header_inflate() {
        // Fibonacci counts: the deepest tree there is.
        let mut counts = [0u32; LITERALS];
        let (mut a, mut b) = (1, 1);
        for count in &mut counts[..30] {
            *count = a;
            (a, b) = (b, a + b);
        }
        counts[END] = 1;
        let literals = lengths(&counts, 15);
        assert!(literals.iter().all(|&l| l <= 15));
        let distances = lengths(&[0; DISTANCES], 15);
        let codes = codes(&literals);
        let mut bits = header(&literals, &distances);
        let text: Vec<u8> = (0..30).chain([29; 100]).collect();
        for symbol in text.iter().map(|&b| usize::from(b)).chain([END]) {
            bits.put(codes[symbol] & 0xffff, codes[symbol] >> 16);
        }
        let mut stream: Vec<u8> = bits.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        stream.truncate(bits.len.div_ceil(8));
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in &text {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        stream.extend((b << 16 | a).to_be_bytes());
        let mut read = Vec::new();
        flate2::read::ZlibDecoder::new(&stream[..])
            .read_to_end(&mut read)
            .unwrap();
        assert_eq!(read, text);
    }
}
