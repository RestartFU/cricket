use super::{McStructure, end};
use crate::{
    level::Level,
    registry::{BlockState, Registry},
    world::{Biome, Biomes, BlockPos, Chunk, ChunkPos, Dimension, Flat, Generator},
};
use anyhow::{Context, Result};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Default)]
pub struct NopGenerator;
impl Generator for NopGenerator {
    fn generate_chunk(&self, _: ChunkPos, _: &mut Chunk) {}
    fn default_spawn(&self, _: Dimension) -> BlockPos {
        [0; 3]
    }
}

#[derive(Debug, Default)]
pub struct LockedGenerator<G>(Mutex<G>);
impl<G> LockedGenerator<G> {
    pub fn new(generator: G) -> Self {
        Self(Mutex::new(generator))
    }
}
impl<G: Generator> Generator for LockedGenerator<G> {
    fn generate_chunk(&self, pos: ChunkPos, chunk: &mut Chunk) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generate_chunk(pos, chunk);
    }
    fn default_spawn(&self, dim: Dimension) -> BlockPos {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .default_spawn(dim)
    }
}

impl Flat {
    pub fn from_registry(
        biome: &Biome,
        layers: &[BlockState],
        registry: &Registry,
    ) -> Result<Self> {
        let ids = layers
            .iter()
            .map(|s| {
                registry
                    .exact_state(&s.name, &s.properties)
                    .with_context(|| format!("unknown block in flat generator {}", s.name))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self::new(biome.id, ids))
    }
}

#[derive(Clone, Debug)]
struct Placement {
    origin: BlockPos,
    end: BlockPos,
    structure: Arc<McStructure>,
}

#[derive(Clone, Debug)]
pub struct StructureGenerator<G> {
    base: G,
    placements: Vec<Placement>,
}

impl<G> StructureGenerator<G> {
    pub fn new(base: G) -> Self {
        Self {
            base,
            placements: Vec::new(),
        }
    }
    pub fn add(&mut self, origin: BlockPos, structure: impl Into<Arc<McStructure>>) -> Result<()> {
        let structure = structure.into();
        let right = end(origin, structure.dimensions())?;
        self.placements.push(Placement {
            origin,
            end: right,
            structure,
        });
        Ok(())
    }
}

impl<G: Generator> Generator for StructureGenerator<G> {
    fn generate_chunk(&self, pos: ChunkPos, chunk: &mut Chunk) {
        self.base.generate_chunk(pos, chunk);
        let [cx, cz] = pos.map(|v| v << 4);
        let dim = chunk.dimension();
        for placement in &self.placements {
            let [x0, y0, z0] = placement.origin;
            let [x1, y1, z1] = placement.end;
            if x1 < cx || z1 < cz || x0 > cx + 15 || z0 > cz + 15 {
                continue;
            }
            let [_, height, length] = placement.structure.size;
            for x in x0.max(cx)..=x1.min(cx + 15) {
                for y in y0.max(dim.min_y())..=y1.min(dim.max_y()) {
                    for z in z0.max(cz)..=z1.min(cz + 15) {
                        let i = (((x - x0) * height + (y - y0)) * length + (z - z0)) as usize;
                        for (layer, block) in placement.structure.cells[i].into_iter().enumerate() {
                            if let Some(id) = block {
                                chunk.set_block([x, y, z], layer as u8, id);
                            }
                        }
                    }
                }
            }
        }
    }
    fn default_spawn(&self, dim: Dimension) -> BlockPos {
        self.base.default_spawn(dim)
    }
}

impl Level {
    pub fn biome_at(&mut self, pos: BlockPos, registry: &Biomes) -> Result<Biome> {
        let id = self.biome(pos)?;
        Ok(registry
            .get(id)
            .cloned()
            .unwrap_or_else(|| Biome::unknown(id)))
    }
    pub fn temperature(&mut self, pos: BlockPos, registry: &Biomes) -> Result<f64> {
        Ok(self.biome_at(pos, registry)?.temperature_at(pos[1]))
    }
}
