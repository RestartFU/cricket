use super::{BlockPos, ChunkPos, TICK_DURATION, chunk_pos};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledTick {
    pub pos: BlockPos,
    pub block: u32,
    pub tick: i64,
}

#[derive(Debug, Default, Clone)]
pub struct TickQueue {
    current: i64,
    ticks: Vec<ScheduledTick>,
    furthest: HashMap<(BlockPos, u32), i64>,
}
impl TickQueue {
    pub fn new(current: i64) -> Self {
        Self {
            current,
            ..Self::default()
        }
    }
    pub fn current(&self) -> i64 {
        self.current
    }
    pub fn pending(&self) -> &[ScheduledTick] {
        &self.ticks
    }
    pub fn schedule(&mut self, pos: BlockPos, block: u32, delay: Duration) -> bool {
        let count = delay.as_millis() / TICK_DURATION.as_millis();
        self.after_ticks(pos, block, count.min(i64::MAX as u128) as i64)
    }
    pub fn after_ticks(&mut self, pos: BlockPos, block: u32, delay: i64) -> bool {
        let tick = self.current.saturating_add(delay.max(1));
        let key = (pos, block);
        if self
            .furthest
            .get(&key)
            .is_some_and(|&t| t >= tick && t > self.current)
        {
            return false;
        }
        self.furthest.insert(key, tick);
        self.ticks.push(ScheduledTick { pos, block, tick });
        true
    }
    pub fn retarget(&mut self, pos: BlockPos, from: u32, to: u32) {
        let Some(furthest) = self.furthest.remove(&(pos, from)) else {
            return;
        };
        for pending in &mut self.ticks {
            if pending.pos == pos && pending.block == from {
                pending.block = to;
            }
        }
        self.furthest
            .entry((pos, to))
            .and_modify(|v| *v = (*v).max(furthest))
            .or_insert(furthest);
    }
    pub fn take_due(&mut self, now: i64) -> Vec<ScheduledTick> {
        self.current = now;
        self.furthest.retain(|_, time| *time > now);
        self.ticks.extract_if(.., |t| t.tick <= now).collect()
    }
    pub fn tick(
        &mut self,
        now: i64,
        mut block: impl FnMut(BlockPos, u8) -> u32,
        mut run: impl FnMut(&mut Self, ScheduledTick),
    ) {
        for due in self.take_due(now) {
            if block(due.pos, 0) == due.block || block(due.pos, 1) == due.block {
                run(self, due);
            }
        }
    }
    pub fn from_chunk(&self, pos: ChunkPos) -> impl Iterator<Item = ScheduledTick> + '_ {
        self.ticks
            .iter()
            .copied()
            .filter(move |t| chunk_pos(t.pos) == pos)
    }
    pub fn remove_chunk(&mut self, pos: ChunkPos) -> Vec<ScheduledTick> {
        self.furthest.retain(|&(p, _), _| chunk_pos(p) != pos);
        self.ticks
            .extract_if(.., |t| chunk_pos(t.pos) == pos)
            .collect()
    }
    pub fn restore(&mut self, ticks: impl IntoIterator<Item = ScheduledTick>) {
        for t in ticks {
            self.furthest
                .entry((t.pos, t.block))
                .and_modify(|v| *v = (*v).max(t.tick))
                .or_insert(t.tick);
            self.ticks.push(t);
        }
    }
}

pub fn in_simulation_range(pos: ChunkPos, loaders: &[ChunkPos], radius: u32) -> bool {
    radius > 0
        && loaders.iter().any(|&[x, z]| {
            let dx = u64::from(pos[0].abs_diff(x));
            let dz = u64::from(pos[1].abs_diff(z));
            (dx * dx).saturating_add(dz * dz) <= u64::from(radius).pow(2)
        })
}

#[derive(Debug, Clone, Default)]
pub struct RandomTicks {
    bits: u64,
    remaining: u8,
}

impl RandomTicks {
    fn coordinate(&mut self, rng: &mut impl rand::RngCore) -> i32 {
        if self.remaining == 0 {
            self.bits = rng.next_u64();
            self.remaining = 16;
        }
        let n = (self.bits & 15) as i32;
        self.bits >>= 4;
        self.remaining -= 1;
        n
    }
    pub fn sample(
        &mut self,
        rng: &mut impl rand::RngCore,
        chunk: &super::Chunk,
        pos: ChunkPos,
        speed: u32,
        tickable: impl Fn(u32) -> bool,
    ) -> Vec<BlockPos> {
        let mut out = Vec::new();
        let mut next = || std::array::from_fn(|_| self.coordinate(rng));
        for _ in 0..speed {
            let mut local = next();
            for (i, sub) in chunk.sub_chunks().iter().enumerate() {
                if sub.empty(chunk.air()) || !tickable(sub.layers()[0].at(local)) {
                    continue;
                }
                let [x, y, z] = local;
                out.push([
                    (pos[0] << 4) + x,
                    chunk.dimension().min_y() + (i as i32 * 16) + y,
                    (pos[1] << 4) + z,
                ]);
                local = next();
            }
        }
        out
    }
}
