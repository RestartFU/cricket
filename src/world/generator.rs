use super::{BlockPos, Chunk, ChunkPos, Dimension};
use serde::{Deserialize, Serialize};

pub trait Generator: Send + Sync {
    fn generate_chunk(&self, pos: ChunkPos, chunk: &mut Chunk);
    fn default_spawn(&self, dim: Dimension) -> BlockPos;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flat {
    pub biome: u32,
    pub layers: Vec<u32>,
}

impl Flat {
    pub fn new(biome: u32, layers: Vec<u32>) -> Self {
        Self { biome, layers }
    }
    pub fn generate(&self, dim: Dimension, air: u32) -> Chunk {
        let mut chunk = Chunk::new(dim, air);
        self.generate_chunk([0, 0], &mut chunk);
        chunk
    }
    pub fn default_spawn(&self, dim: Dimension) -> BlockPos {
        [0, dim.min_y() + self.layers.len() as i32 + 1, 0]
    }
}
impl Generator for Flat {
    fn default_spawn(&self, dim: Dimension) -> BlockPos {
        self.default_spawn(dim)
    }
    fn generate_chunk(&self, _pos: ChunkPos, chunk: &mut Chunk) {
        let dim = chunk.dimension();
        let levels = (dim.max_y() + 1).clamp(0, dim.height() as i32) as usize;
        for storage in chunk.biomes.iter_mut().take(levels / 16) {
            storage.fill(self.biome);
        }
        for (dy, &id) in self.layers.iter().rev().take(levels).enumerate() {
            for x in 0..16 {
                for z in 0..16 {
                    chunk.set_block([x, dim.min_y() + dy as i32, z], 0, id);
                }
            }
        }
    }
}
