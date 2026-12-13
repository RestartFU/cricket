mod biome;
mod chunk;
mod codec;
mod dimension;
mod generator;
mod light;
mod owner;
mod palette;
pub mod portal;
mod position;
mod search;
mod simulation;
pub mod structure;
mod tick;
mod time;

pub use biome::{Biome, Biomes};
pub use chunk::{Chunk, SubChunk};
pub use codec::{CURRENT_BLOCK_VERSION, SUB_CHUNK_VERSION, SerializedChunk};
pub use dimension::{CustomDimension, Dimension, Dimensions};
pub use generator::{Flat, Generator};
pub use light::{Light, LightRegion, relight_at, relight_region, spread_light};
pub use owner::{Task, TaskError, TaskStatus, WorldOwner};
pub use palette::PalettedStorage;
pub use position::{Axis, Face, direction_vector, neighbours, range_3d};
pub use search::blocks_within;
pub use simulation::{BlockAccess, Liquid, LiquidKind, Simulation, displace_liquid};
pub use tick::{RandomTicks, ScheduledTick, TickQueue, in_simulation_range};
pub use time::*;

pub type BlockPos = [i32; 3];
pub type ChunkPos = [i32; 2];

pub const fn chunk_pos([x, _, z]: BlockPos) -> ChunkPos {
    [x >> 4, z >> 4]
}

pub fn block_pos(pos: [f64; 3]) -> BlockPos {
    pos.map(|v| v.floor() as i32)
}

pub const fn sub_chunk_pos([x, y, z]: BlockPos) -> BlockPos {
    [x >> 4, y >> 4, z >> 4]
}

pub const fn local_pos([x, y, z]: BlockPos) -> BlockPos {
    [x & 15, y & 15, z & 15]
}

pub(crate) const fn cell_index([x, y, z]: BlockPos) -> usize {
    (((x & 15) << 8) | ((z & 15) << 4) | (y & 15)) as usize
}

#[cfg(test)]
mod tests;
