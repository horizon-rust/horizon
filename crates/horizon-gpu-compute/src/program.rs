//! What a [`Kit`](crate::Kit) runs.

/// A buffer's place and contents.
pub enum Memory {
    /// The GPU's own, of this many bytes.
    Gpu(u64),
    /// The GPU's, with these contents from the start on.
    Table(Vec<u8>),
    /// Given anew for each run: this many bytes at most.
    Input(u64),
    /// Read back after a run.
    Output(u64),
}
#[derive(Clone, Copy, Debug)]
pub enum Groups {
    Direct([u32; 3]),
    /// The three words from word `1` of this buffer.
    Indirect(&'static str, u32),
}
pub enum Step {
    Fill(&'static str, u32),
    Run {
        shader: &'static str,
        /// At most 32 words.
        push: Vec<u32>,
        groups: Groups,
    },
    Copy(&'static str, &'static str),
    /// After everything else, a copy of `unit` bytes for each that word `word` of the output `counts` counts.
    CopyCounted {
        from: &'static str,
        to: &'static str,
        counts: &'static str,
        word: usize,
        unit: u64,
    },
}
/// Shaders over buffers. Every shader sees the buffers of `bind`, in this order.
pub struct Program {
    pub shaders: Vec<(&'static str, Vec<u32>)>,
    pub buffers: Vec<(&'static str, Memory)>,
    pub bind: Vec<&'static str>,
    pub steps: Vec<Step>,
    /// How many sets of inputs and outputs there are: several let one be filled and another be read while
    /// the GPU works on a third.
    pub frames: usize,
}
impl Program {
    /// A number that changes with the shaders.
    pub fn fingerprint(&self) -> u64 {
        // FNV-1a.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut add = |byte: u8| {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        };
        for (name, words) in &self.shaders {
            name.bytes().for_each(&mut add);
            words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .for_each(&mut add);
        }
        hash
    }
}
