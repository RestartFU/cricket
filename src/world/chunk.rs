use super::{BlockPos, Dimension, PalettedStorage, cell_index};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubChunk {
    pub(super) layers: Vec<PalettedStorage>,
    ambient: u8,
    light: Option<Box<[u8; 4096]>>,
}
impl SubChunk {
    pub fn layers(&self) -> &[PalettedStorage] {
        &self.layers
    }
    pub fn empty(&self, air: u32) -> bool {
        self.layers.is_empty() || (self.layers.len() == 1 && self.layers[0].palette() == [air])
    }
    pub fn sky_light(&self, pos: BlockPos) -> u8 {
        self.light
            .as_ref()
            .map_or(self.ambient >> 4, |l| l[cell_index(pos)] >> 4)
    }
    pub fn block_light(&self, pos: BlockPos) -> u8 {
        self.light.as_ref().map_or(0, |l| l[cell_index(pos)] & 15)
    }
    pub fn set_light(&mut self, pos: BlockPos, sky: u8, block: u8) {
        let value = (sky.min(15) << 4) | block.min(15);
        if value != self.ambient || self.light.is_some() {
            self.light
                .get_or_insert_with(|| Box::new([self.ambient; 4096]))[cell_index(pos)] = value;
        }
    }
    pub(super) fn reset_light(&mut self, full_sky: bool) {
        self.ambient = if full_sky { 0xf0 } else { 0 };
        self.light = None;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub(super) dim: Dimension,
    pub(super) air: u32,
    pub(super) sub_chunks: Vec<SubChunk>,
    pub(super) biomes: Vec<PalettedStorage>,
    pub(super) legacy_states: bool,
}
impl Chunk {
    pub fn new(dim: Dimension, air: u32) -> Self {
        let count = dim.height() / 16;
        Self {
            dim,
            air,
            sub_chunks: vec![SubChunk::default(); count],
            biomes: vec![PalettedStorage::uniform(0); count],
            legacy_states: false,
        }
    }
    pub fn dimension(&self) -> Dimension {
        self.dim
    }
    pub fn air(&self) -> u32 {
        self.air
    }
    pub fn legacy_states(&self) -> bool {
        self.legacy_states
    }
    pub fn mark_states_upgraded(&mut self) {
        self.legacy_states = false;
    }
    pub fn sub_chunks(&self) -> &[SubChunk] {
        &self.sub_chunks
    }
    pub fn sub_chunk(&self, y: i32) -> Option<&SubChunk> {
        self.sub_chunks.get(self.sub_index(y)?)
    }
    pub fn sub_index(&self, y: i32) -> Option<usize> {
        self.dim
            .contains_y(y)
            .then(|| ((y - self.dim.min_y()) >> 4) as usize)
    }
    pub fn sub_y(&self, index: usize) -> Option<i32> {
        (index < self.sub_chunks.len()).then(|| self.dim.min_y() + 16 * index as i32)
    }
    pub(super) fn light_ceiling(&self) -> i32 {
        let sections = self
            .sub_chunks
            .iter()
            .rposition(|s| s.light.is_some() || s.ambient != 0xf0)
            .map_or(0, |i| i + 1);
        self.dim.min_y() + (sections as i32) * 16
    }
    pub fn highest_filled_sub_chunk(&self) -> usize {
        self.sub_chunks
            .iter()
            .rposition(|s| !s.empty(self.air))
            .map_or(0, |i| i + 1)
    }
    pub fn block(&self, pos: BlockPos, layer: u8) -> u32 {
        self.sub_chunk(pos[1])
            .and_then(|sub| sub.layers.get(layer as usize))
            .map_or(self.air, |l| l.at(pos))
    }
    pub fn set_block(&mut self, pos: BlockPos, layer: u8, id: u32) -> bool {
        let Some(i) = self.sub_index(pos[1]) else {
            return false;
        };
        if layer == u8::MAX {
            return false;
        }
        let layers = &mut self.sub_chunks[i].layers;
        let layer = usize::from(layer);
        if layer >= layers.len() {
            if id == self.air {
                return false;
            }
            layers.resize_with(layer + 1, || PalettedStorage::uniform(self.air));
        }
        layers[layer].set(pos, id)
    }
    pub fn biome(&self, pos: BlockPos) -> u32 {
        self.sub_index(pos[1]).map_or(0, |i| self.biomes[i].at(pos))
    }
    pub fn set_biome(&mut self, pos: BlockPos, id: u32) -> bool {
        let Some(i) = self.sub_index(pos[1]) else {
            return false;
        };
        self.biomes[i].set(pos, id)
    }
    pub fn set_biome_section(&mut self, y: i32, biomes: [[[u32; 4]; 4]; 4]) -> bool {
        let Some(i) = self.sub_index(y) else {
            return false;
        };
        let mut storage = PalettedStorage::uniform(biomes[0][0][0]);
        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    storage.set(
                        [x as i32, y as i32, z as i32],
                        biomes[x >> 2][y >> 2][z >> 2],
                    );
                }
            }
        }
        self.biomes[i] = storage;
        true
    }
    pub(super) fn highest_where(
        &self,
        x: i32,
        z: i32,
        filter: impl Fn(u32) -> bool,
    ) -> Option<i32> {
        for (i, sub) in self.sub_chunks.iter().enumerate().rev() {
            let Some(layer) = sub.layers.first() else {
                continue;
            };
            let top = self.dim.min_y() + 16 * i as i32 + 15;
            for y in (top - 15..=top).rev() {
                if filter(layer.at([x, y, z])) {
                    return Some(y);
                }
            }
        }
        None
    }
    pub fn highest_block(&self, x: i32, z: i32) -> i32 {
        self.highest_where(x, z, |id| id != self.air)
            .unwrap_or(self.dim.min_y())
    }
    pub fn highest_light_blocker(&self, x: i32, z: i32, filter: impl Fn(u32) -> u8) -> i32 {
        self.highest_where(x, z, |id| filter(id) == 15)
            .unwrap_or(self.dim.min_y())
    }
    pub fn height_map(&self, filter: impl Fn(u32) -> u8) -> [[i32; 16]; 16] {
        std::array::from_fn(|x| {
            std::array::from_fn(|z| {
                self.highest_where(x as i32, z as i32, |id| filter(id) == 15)
                    .map_or(self.dim.min_y(), |y| y + 1)
            })
        })
    }
    pub fn sky_light(&self, pos: BlockPos) -> u8 {
        self.sub_chunk(pos[1])
            .map_or(if pos[1] > self.dim.max_y() { 15 } else { 0 }, |s| {
                s.sky_light(pos)
            })
    }
    pub fn block_light(&self, pos: BlockPos) -> u8 {
        self.sub_chunk(pos[1]).map_or(0, |s| s.block_light(pos))
    }
    pub fn light(&self, pos: BlockPos) -> u8 {
        self.sky_light(pos).max(self.block_light(pos))
    }
    pub fn set_light(&mut self, pos: BlockPos, sky: u8, block: u8) {
        if let Some(i) = self.sub_index(pos[1]) {
            self.sub_chunks[i].set_light(pos, sky, block);
        }
    }
    fn compact_with(&mut self, mut compact: impl FnMut(&mut PalettedStorage)) {
        for sub in &mut self.sub_chunks {
            sub.layers.retain_mut(|l| {
                compact(l);
                l.palette() != [self.air]
            });
        }
    }
    pub fn compact(&mut self) {
        self.compact_with(PalettedStorage::compact);
    }
    pub fn compact_for_runtime_cache(&mut self) {
        self.compact_with(PalettedStorage::compact_for_runtime_cache);
    }
}
