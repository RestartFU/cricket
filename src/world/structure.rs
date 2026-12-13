use super::{BlockPos, ChunkPos, ScheduledTick, chunk_pos};
use crate::level::Level;
use anyhow::{Context, Result, ensure};
use rustytunnel::nbt::{Compound, Value};

mod generator;
mod mcstructure;
mod template;

pub use generator::{LockedGenerator, NopGenerator, StructureGenerator};
pub use mcstructure::{Format, Loader};
pub use template::McStructure;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Secondary {
    Keep,
    #[default]
    Clear,
    Set(u32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub primary: Option<u32>,
    pub secondary: Secondary,
    pub block_entity: Option<Compound>,
    pub tick_delays: Vec<i32>,
}

impl Cell {
    pub fn new(block: Option<u32>, liquid: Option<u32>) -> Self {
        Self {
            primary: block,
            secondary: liquid.map_or(Secondary::Clear, Secondary::Set),
            ..Self::default()
        }
    }
    pub fn block(id: u32) -> Self {
        Self::new(Some(id), None)
    }
    pub fn keep() -> Self {
        Self {
            secondary: Secondary::Keep,
            ..Self::default()
        }
    }
}

pub trait Structure {
    fn dimensions(&self) -> BlockPos;
    fn at(
        &self,
        local: BlockPos,
        block_at: &mut dyn FnMut(BlockPos) -> Result<u32>,
    ) -> Result<Cell>;
    fn source_origin(&self) -> Option<BlockPos> {
        None
    }
}

fn volume(size: BlockPos) -> Result<usize> {
    ensure!(
        size.iter().all(|&n| n > 0),
        "empty or negative structure dimensions"
    );
    size.into_iter().try_fold(1_usize, |n, side| {
        n.checked_mul(side as usize)
            .context("structure volume overflow")
    })
}

fn add(a: BlockPos, b: BlockPos) -> Result<BlockPos> {
    let mut result = [0; 3];
    for (i, target) in result.iter_mut().enumerate() {
        *target = a[i]
            .checked_add(b[i])
            .context("structure coordinate overflow")?;
    }
    Ok(result)
}

fn end(origin: BlockPos, size: BlockPos) -> Result<BlockPos> {
    volume(size)?;
    add(origin, size.map(|v| v - 1))
}

fn relocate(
    data: &mut Compound,
    pos: BlockPos,
    origin: BlockPos,
    source: Option<BlockPos>,
) -> Result<()> {
    for (key, value) in ["x", "y", "z"].into_iter().zip(pos) {
        data.insert(key.into(), Value::Int(value));
    }
    if let Some(start) = source {
        for (key, i) in [("pairx", 0), ("pairz", 2)] {
            if let Some(Value::Int(n)) = data.get_mut(key) {
                *n = i32::try_from(i64::from(*n) + i64::from(origin[i]) - i64::from(start[i]))?;
            }
        }
    }
    Ok(())
}

impl Level {
    pub fn build_structure(
        &mut self,
        origin: BlockPos,
        structure: &(impl Structure + ?Sized),
    ) -> Result<Vec<ChunkPos>> {
        let [x0, y0, z0] = origin;
        let [x1, y1, z1] = end(origin, structure.dimensions())?;
        let lower = y0.max(self.dimension.min_y());
        let upper = y1.min(self.dimension.max_y());
        if upper < lower {
            return Ok(Vec::new());
        }
        let mut changed = Vec::new();
        for cx in x0 >> 4..=x1 >> 4 {
            for cz in z0 >> 4..=z1 >> 4 {
                let cp = [cx, cz];
                let (mut chunk, mut entities) = self.structure_column(cp)?;
                let mut ticks = Vec::new();
                let mut modified = false;
                for y in lower..=upper {
                    for x in x0.max(cx << 4)..=x1.min((cx << 4) + 15) {
                        for z in z0.max(cz << 4)..=z1.min((cz << 4) + 15) {
                            let pos = [x, y, z];
                            let local = [x - x0, y - y0, z - z0];
                            let cell = structure.at(local, &mut |relative| {
                                let at = add(origin, relative)?;
                                if chunk_pos(at) == cp {
                                    Ok(chunk.block(at, 0))
                                } else {
                                    self.block(at)
                                }
                            })?;
                            if let Some(id) = cell.primary {
                                ensure!(
                                    self.registry.state(id).is_some(),
                                    "unknown structure block {id}"
                                );
                                chunk.set_block(pos, 0, id);
                                if let Some(mut data) = cell.block_entity {
                                    relocate(&mut data, pos, origin, structure.source_origin())?;
                                    entities.insert(pos, data);
                                } else {
                                    entities.remove(&pos);
                                }
                                modified = true;
                            } else {
                                ensure!(
                                    cell.block_entity.is_none(),
                                    "block entity without primary block"
                                );
                            }
                            let secondary = match cell.secondary {
                                Secondary::Keep => None,
                                Secondary::Clear => Some(chunk.air()),
                                Secondary::Set(id) => Some(id),
                            };
                            if let Some(id) = secondary {
                                ensure!(
                                    self.registry.state(id).is_some(),
                                    "unknown secondary block {id}"
                                );
                                modified |= chunk.set_block(pos, 1, id);
                            }
                            for delay in cell.tick_delays {
                                ensure!(delay >= 0, "negative structure tick delay");
                                let block = if cell.primary.is_none()
                                    && matches!(cell.secondary, Secondary::Set(_))
                                {
                                    chunk.block(pos, 1)
                                } else {
                                    chunk.block(pos, 0)
                                };
                                ticks.push(ScheduledTick {
                                    pos,
                                    block,
                                    tick: self.clock.current_tick.saturating_add(i64::from(delay)),
                                });
                            }
                        }
                    }
                }
                if modified || !ticks.is_empty() {
                    self.replace_structure_column(cp, chunk, entities, ticks)?;
                    changed.push(cp);
                }
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests;
