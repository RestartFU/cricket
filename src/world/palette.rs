use super::{BlockPos, cell_index};
use anyhow::{Result, ensure};

pub(super) const WIDTHS: [u8; 9] = [0, 1, 2, 3, 4, 5, 6, 8, 16];
const CELLS: usize = 4096;

pub(super) fn word_count(bits: u8) -> usize {
    if bits == 0 {
        0
    } else {
        CELLS.div_ceil(32 / usize::from(bits))
    }
}
fn necessary_bits(len: usize) -> u8 {
    match len {
        0 | 1 => 0,
        2 => 1,
        3..=4 => 2,
        5..=8 => 3,
        9..=16 => 4,
        17..=32 => 5,
        33..=64 => 6,
        65..=256 => 8,
        _ => 16,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PalettedStorage {
    bits: u8,
    words: Vec<u32>,
    palette: Vec<u32>,
}

impl PalettedStorage {
    pub fn uniform(id: u32) -> Self {
        Self {
            bits: 0,
            words: Vec::new(),
            palette: vec![id],
        }
    }
    pub(super) fn from_parts(bits: u8, words: Vec<u32>, palette: Vec<u32>) -> Result<Self> {
        ensure!(
            WIDTHS.contains(&bits) && word_count(bits) == words.len(),
            "invalid storage width"
        );
        ensure!(
            !palette.is_empty() && palette.len() <= 1usize << bits,
            "invalid palette length"
        );
        let storage = Self {
            bits,
            words,
            palette,
        };
        if storage.palette.len() < 1usize << bits {
            ensure!(
                (0..CELLS).all(|i| storage.index(i) < storage.palette.len()),
                "invalid palette index"
            );
        }
        Ok(storage)
    }
    pub fn bits(&self) -> u8 {
        self.bits
    }
    pub fn words(&self) -> &[u32] {
        &self.words
    }
    pub fn palette(&self) -> &[u32] {
        &self.palette
    }
    pub fn at(&self, pos: BlockPos) -> u32 {
        self.palette[self.index(cell_index(pos))]
    }
    pub fn palette_index(&self, pos: BlockPos) -> usize {
        self.index(cell_index(pos))
    }
    pub fn set(&mut self, pos: BlockPos, value: u32) -> bool {
        let i = cell_index(pos);
        if self.palette[self.index(i)] == value {
            return false;
        }
        let p = if let Some(p) = self.palette.iter().position(|v| *v == value) {
            p
        } else {
            if self.palette.len() >= 1 << 16 {
                self.compact();
            }
            let p = self.palette.len();
            self.palette.push(value);
            if p >= 1usize << self.bits {
                self.resize(necessary_bits(self.palette.len()));
            }
            p
        };
        self.set_index(i, p);
        true
    }
    pub(super) fn fill(&mut self, value: u32) {
        if self.bits == 0 && self.palette[0] != value {
            self.palette.push(value);
            self.bits = 1;
            self.words = vec![u32::MAX; 128];
        } else if self.bits != 0 {
            *self = Self::uniform(value);
        }
    }
    fn offset(&self, i: usize) -> (usize, usize) {
        let width = usize::from(self.bits);
        let per_word = 32 / width;
        (i / per_word, (i % per_word) * width)
    }
    fn index(&self, i: usize) -> usize {
        if self.bits == 0 {
            return 0;
        }
        let (word, shift) = self.offset(i);
        ((self.words[word] >> shift) & ((1 << self.bits) - 1)) as usize
    }
    fn set_index(&mut self, i: usize, value: usize) {
        if self.bits == 0 {
            return;
        }
        let (word, shift) = self.offset(i);
        let mask = ((1 << self.bits) - 1) << shift;
        self.words[word] = (self.words[word] & !mask) | ((value as u32) << shift);
    }
    fn resize(&mut self, bits: u8) {
        let mut updated = Self {
            bits,
            words: vec![0; word_count(bits)],
            palette: std::mem::take(&mut self.palette),
        };
        if self.bits != 0 && bits != 0 {
            for i in 0..CELLS {
                updated.set_index(i, self.index(i));
            }
        }
        *self = updated;
    }
    pub fn compact(&mut self) {
        if self.bits == 0 {
            return;
        }
        let mut used = vec![false; self.palette.len()];
        for i in 0..CELLS {
            used[self.index(i)] = true;
        }
        let len = used.iter().filter(|&&x| x).count();
        let bits = necessary_bits(len);
        if len == self.palette.len() && bits == self.bits {
            return;
        }
        let mut conversion = vec![0; self.palette.len()];
        let mut next = Self {
            bits,
            words: vec![0; word_count(bits)],
            palette: Vec::with_capacity(len),
        };
        for (old, &value) in self.palette.iter().enumerate() {
            if used[old] {
                conversion[old] = next.palette.len();
                next.palette.push(value);
            }
        }
        if bits > 0 {
            for i in 0..CELLS {
                next.set_index(i, conversion[self.index(i)]);
            }
        }
        *self = next;
    }
    pub fn compact_for_runtime_cache(&mut self) {
        if self.bits == 0 {
            return;
        }
        let first = self.index(0);
        if (1..CELLS).all(|i| self.index(i) == first) {
            *self = Self::uniform(self.palette[first]);
        } else if necessary_bits(self.palette.len()) < self.bits {
            self.resize(necessary_bits(self.palette.len()));
        }
    }
    pub(super) fn can_reuse(&self, previous: &Self) -> bool {
        self.bits != 0 && self.palette[0] != 0 && self == previous
    }
}
