//! No touchpad reader on iOS: it needs hidapi, which has no backend there (see Cargo.toml).
//! The reader never opens and always reports no finger.

/// Where the touchpad is, and whether it is clicked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub at: Option<[f32; 2]>,
    pub clicked: bool,
    pub motion: [f32; 3],
    pub landings: u64,
}

/// Which pad a reader follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub vendor: u16,
    pub product: u16,
    pub index: usize,
}

impl Target {
    /// The pad with these ids, the `index`-th of its model.
    pub fn new(vendor: u16, product: u16, index: usize) -> Target {
        Target {
            vendor,
            product,
            index,
        }
    }
}

/// A reader that never opens on iOS.
pub struct Reader {
    target: Target,
    sample: Sample,
}

impl Reader {
    /// Nothing to read: the pad's touchpad stays off.
    pub fn start(target: Target) -> Reader {
        Reader {
            target,
            sample: Sample::default(),
        }
    }

    pub fn target(&self) -> Target {
        self.target
    }

    pub fn sample(&self) -> Sample {
        self.sample
    }
}

/// A report is never a touchpad one on iOS.
pub fn parse(_vendor: u16, _product: u16, _report: &[u8]) -> Option<Sample> {
    None
}
