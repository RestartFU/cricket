use super::{BlockPos, ChunkPos, Dimension, Face, TickQueue, chunk_pos, neighbours};
use crate::registry::{BlockState, Registry};
use rustytunnel::nbt::Value;
use std::collections::{BTreeSet, HashMap};

mod liquid;
mod random;
mod redstone;
mod tripwire;
pub use liquid::{Liquid, LiquidKind, displace_liquid};

pub trait BlockAccess {
    fn get(&mut self, pos: BlockPos) -> u32;
    fn set(&mut self, pos: BlockPos, id: u32);
    fn get_secondary(&mut self, _pos: BlockPos) -> u32 {
        self.registry().air()
    }
    fn set_secondary(&mut self, _pos: BlockPos, _id: u32) {}
    fn light(&self, _pos: BlockPos) -> u8 {
        15
    }
    fn block_light(&self, _pos: BlockPos) -> u8 {
        0
    }
    fn registry(&self) -> &Registry;
    fn blocks(&self) -> &crate::block::Blocks;
    fn on_redstone(&mut self, _pos: BlockPos, _old: u8, _new: u8) -> bool {
        true
    }
    fn on_liquid(&mut self, _src: BlockPos, _dest: BlockPos, _new: u32) -> bool {
        true
    }
    fn tripwire_occupied(&mut self, pos: BlockPos, _min: f64, _max: f64) -> bool {
        self.plate_occupants(pos, false) > 0
    }
    fn on_portal(&mut self, _target: Dimension, _creating: bool, _positions: &[BlockPos]) -> bool {
        true
    }
    fn prime_tnt(&mut self, _pos: BlockPos) {}
    fn play_note(&mut self, _pos: BlockPos) {}
    fn plate_occupants(&mut self, _pos: BlockPos, _living_only: bool) -> usize {
        0
    }
}

const HORIZONTAL: [Face; 4] = [Face::North, Face::East, Face::South, Face::West];

pub(super) fn state(world: &mut impl BlockAccess, pos: BlockPos) -> Option<&BlockState> {
    let id = world.get(pos);
    world.registry().state(id)
}
fn name(world: &mut impl BlockAccess, pos: BlockPos) -> &str {
    state(world, pos).map_or("", |s| s.name.as_str())
}
pub(super) fn integer(state: &BlockState, key: &str) -> i32 {
    match state.properties.get(key) {
        Some(Value::Byte(x)) => i32::from(*x),
        Some(Value::Int(x)) => *x,
        Some(Value::Bool(x)) => i32::from(*x),
        _ => 0,
    }
}
pub(super) fn string<'a>(state: &'a BlockState, key: &str) -> &'a str {
    match state.properties.get(key) {
        Some(Value::String(s)) => s,
        _ => "",
    }
}
fn updated_id(
    world: &mut impl BlockAccess,
    pos: BlockPos,
    update: impl FnOnce(&mut BlockState),
) -> Option<u32> {
    let mut block = state(world, pos)?.clone();
    update(&mut block);
    world.registry().exact_state(&block.name, &block.properties)
}
fn set_flag(state: &mut BlockState, key: &str, on: bool) {
    if let Some(v) = state.properties.get_mut(key) {
        *v = match v {
            Value::Bool(_) => Value::Bool(on),
            Value::Int(_) => Value::Int(i32::from(on)),
            _ => Value::Byte(u8::from(on)),
        };
    }
}

#[derive(Clone, Debug)]
pub struct Simulation {
    dim: Dimension,
    ticks: TickQueue,
    dirty: BTreeSet<BlockPos>,
    power: HashMap<BlockPos, u8>,
    torches: HashMap<BlockPos, redstone::Torch>,
    pulses: HashMap<BlockPos, i64>,
}

impl Simulation {
    pub fn new(dim: Dimension) -> Self {
        Self {
            dim,
            ticks: TickQueue::default(),
            dirty: BTreeSet::new(),
            power: HashMap::new(),
            torches: HashMap::new(),
            pulses: HashMap::new(),
        }
    }
    pub fn with_tick(dim: Dimension, tick: i64) -> Self {
        Self {
            ticks: TickQueue::new(tick),
            ..Self::new(dim)
        }
    }
    pub fn scheduled(&mut self) -> &mut TickQueue {
        &mut self.ticks
    }
    pub fn remove_chunk(&mut self, pos: ChunkPos) {
        self.ticks.remove_chunk(pos);
        self.dirty.retain(|&p| chunk_pos(p) != pos);
        self.power.retain(|&p, _| chunk_pos(p) != pos);
        self.pulses.retain(|&p, _| chunk_pos(p) != pos);
        self.torches.retain(|&p, _| chunk_pos(p) != pos);
    }
    pub fn changed(&mut self, world: &mut impl BlockAccess, pos: BlockPos) {
        self.pulses.remove(&pos);
        self.torches.remove(&pos);
        self.power.remove(&pos);
        self.invalidate(world, pos);
    }
    fn invalidate(&mut self, world: &mut impl BlockAccess, pos: BlockPos) {
        if !self.dim.contains_y(pos[1]) {
            return;
        }
        self.dirty.insert(pos);
        for p in std::iter::once(pos).chain(neighbours(pos, self.dim)) {
            if let Some((id, liquid)) = Liquid::layer_at(world, p) {
                let delay = match liquid.kind {
                    LiquidKind::Water if self.dim.water_evaporates() => 1,
                    LiquidKind::Water => 5,
                    LiquidKind::Lava => self.dim.lava_spread().as_millis() as i64 / 50,
                };
                self.ticks.after_ticks(p, id, delay);
            }
        }
    }
    fn replace(&mut self, world: &mut impl BlockAccess, pos: BlockPos, id: u32) -> bool {
        if !self.dim.contains_y(pos[1]) || world.get(pos) == id {
            return false;
        }
        world.set(pos, id);
        self.invalidate(world, pos);
        true
    }
    pub fn tick(&mut self, world: &mut impl BlockAccess, tick: i64) {
        for due in self.ticks.take_due(tick) {
            if world.get(due.pos) != due.block && world.get_secondary(due.pos) != due.block {
                continue;
            }
            if let Some(liquid) = Liquid::from_id(world.registry(), due.block) {
                self.tick_liquid(world, due.pos, liquid);
            } else {
                self.tick_component(world, due.pos);
            }
        }
        let dirty = std::mem::take(&mut self.dirty);
        if dirty.is_empty() {
            return;
        }
        let mut affected = BTreeSet::new();
        for &pos in &dirty {
            for p in std::iter::once(pos).chain(neighbours(pos, self.dim)) {
                if affected.insert(p)
                    && let Some(liquid) = Liquid::at(world, p)
                {
                    self.react(world, p, liquid);
                }
            }
        }
        self.update_tripwires(world, &mut affected);
        self.propagate(world, affected);
    }
}

#[cfg(test)]
mod tests;
