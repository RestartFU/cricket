use super::{BlockPos, Chunk, ChunkPos, Dimension, Face, chunk_pos, neighbours};
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Light {
    pub filter: u8,
    pub emission: u8,
}
impl Light {
    pub const AIR: Self = Self {
        filter: 0,
        emission: 0,
    };
    pub const OPAQUE: Self = Self {
        filter: 15,
        emission: 0,
    };
}

pub trait LightRegion {
    fn get_chunk(&self, pos: ChunkPos) -> Option<&Chunk>;
    fn get_chunk_mut(&mut self, pos: ChunkPos) -> Option<&mut Chunk>;
}
impl LightRegion for HashMap<ChunkPos, Chunk> {
    fn get_chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.get(&pos)
    }
    fn get_chunk_mut(&mut self, pos: ChunkPos) -> Option<&mut Chunk> {
        self.get_mut(&pos)
    }
}
impl LightRegion for Chunk {
    fn get_chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        (pos == [0, 0]).then_some(self)
    }
    fn get_chunk_mut(&mut self, pos: ChunkPos) -> Option<&mut Chunk> {
        (pos == [0, 0]).then_some(self)
    }
}

fn lighting(chunk: &Chunk, pos: BlockPos, lookup: &impl Fn(u32) -> Light) -> Light {
    let Some(sub) = chunk.sub_chunk(pos[1]) else {
        return Light::AIR;
    };
    let mut light = Light::AIR;
    for layer in sub.layers().iter().take(2) {
        let sample = lookup(layer.at(pos));
        light.filter = light.filter.max(sample.filter.min(15));
        light.emission = light.emission.max(sample.emission.min(15));
    }
    light
}

#[derive(Clone, Copy)]
enum Channel {
    Sky,
    Block,
}
impl Channel {
    fn get(self, chunk: &Chunk, pos: BlockPos) -> u8 {
        match self {
            Self::Sky => chunk.sky_light(pos),
            Self::Block => chunk.block_light(pos),
        }
    }
    fn set(self, chunk: &mut Chunk, pos: BlockPos, level: u8) {
        match self {
            Self::Sky => chunk.set_light(pos, level, chunk.block_light(pos)),
            Self::Block => chunk.set_light(pos, chunk.sky_light(pos), level),
        }
    }
}

#[derive(Clone, Copy)]
struct Node {
    pos: BlockPos,
    channel: Channel,
    level: u8,
}
impl Node {
    fn spread(
        self,
        region: &impl LightRegion,
        lookup: &impl Fn(u32) -> Light,
        dim: Dimension,
        queue: &mut VecDeque<Self>,
    ) {
        if self.level <= 1 {
            return;
        }
        for pos in neighbours(self.pos, dim) {
            let Some(chunk) = region.get_chunk(chunk_pos(pos)) else {
                continue;
            };
            let existing = self.channel.get(chunk, pos);
            if existing + 1 >= self.level {
                continue;
            }
            let loss = lighting(chunk, pos, lookup).filter + 1;
            if self.level > existing + loss {
                queue.push_back(Self {
                    pos,
                    level: self.level - loss,
                    ..self
                });
            }
        }
    }
}

fn propagate(
    region: &mut impl LightRegion,
    queue: &mut VecDeque<Node>,
    lookup: &impl Fn(u32) -> Light,
) {
    while let Some(node) = queue.pop_front() {
        let Some(chunk) = region.get_chunk_mut(chunk_pos(node.pos)) else {
            continue;
        };
        let dim = chunk.dimension();
        if !dim.contains_y(node.pos[1]) || node.channel.get(chunk, node.pos) >= node.level {
            continue;
        }
        node.channel.set(chunk, node.pos, node.level);
        node.spread(region, lookup, dim, queue);
    }
}

impl Chunk {
    pub fn relight(&mut self, lookup: impl Fn(u32) -> Light) {
        let top = self.highest_filled_sub_chunk();
        for (i, sub) in self.sub_chunks.iter_mut().enumerate() {
            sub.reset_light(i >= top);
        }
        if top == 0 {
            return;
        }
        let highest = self.dim.min_y() + top as i32 * 16 - 1;
        let mut queue = VecDeque::new();
        let heights = self.height_map(|id| lookup(id).filter.min(15));
        for x in 0..16 {
            for z in 0..16 {
                let height = heights[x as usize][z as usize];
                let mut max_neighbour = height;
                for face in [Face::East, Face::West, Face::South, Face::North] {
                    let [nx, _, nz] = face.side([x, height, z]);
                    if (0..16).contains(&nx) && (0..16).contains(&nz) {
                        max_neighbour = max_neighbour.max(heights[nx as usize][nz as usize]);
                    }
                }
                for y in self.dim.min_y()..=highest {
                    let pos = [x, y, z];
                    let emission = lighting(self, pos, &lookup).emission;
                    if emission > 0 {
                        queue.push_back(Node {
                            pos,
                            channel: Channel::Block,
                            level: emission,
                        });
                    }
                    if y >= height {
                        if y < max_neighbour - 1 {
                            queue.push_back(Node {
                                pos,
                                channel: Channel::Sky,
                                level: 15,
                            });
                        } else {
                            self.set_light(pos, 15, 0);
                        }
                    }
                }
            }
        }
        propagate(self, &mut queue, &lookup);
    }
}

pub fn relight_region(chunks: &mut HashMap<ChunkPos, Chunk>, lookup: impl Fn(u32) -> Light) {
    for chunk in chunks.values_mut() {
        chunk.relight(&lookup);
    }
    for pos in chunks.keys().copied().collect::<Vec<_>>() {
        spread_light(chunks, pos, &lookup);
    }
}

pub fn spread_light(
    region: &mut impl LightRegion,
    origin: ChunkPos,
    lookup: impl Fn(u32) -> Light,
) {
    let Some(chunk) = region.get_chunk(origin) else {
        return;
    };
    let mut queue = VecDeque::new();
    let x = origin[0] << 4;
    let z = origin[1] << 4;
    let ceiling = chunk.light_ceiling();
    for (corner, face) in [
        ([x, 0, z], Face::West),
        ([x + 15, 0, z], Face::East),
        ([x, 0, z], Face::North),
        ([x, 0, z + 15], Face::South),
    ] {
        let Some(other) = region.get_chunk(chunk_pos(face.side(corner))) else {
            continue;
        };
        let limit = ceiling.max(other.light_ceiling());
        for offset in 0..16 {
            let mut source = corner;
            let along = if matches!(face, Face::West | Face::East) {
                2
            } else {
                0
            };
            source[along] += offset;
            for y in chunk.dim.min_y()..limit {
                let a = [source[0], y, source[2]];
                let b = face.side(a);
                for channel in [Channel::Block, Channel::Sky] {
                    let va = channel.get(chunk, a);
                    let vb = channel.get(other, b);
                    if va.abs_diff(vb) <= 1 {
                        continue;
                    }
                    let (dst, pos, level) = if va > vb {
                        (other, b, va)
                    } else {
                        (chunk, a, vb)
                    };
                    let level = level.saturating_sub(lighting(dst, pos, &lookup).filter + 1);
                    if channel.get(dst, pos) < level {
                        queue.push_back(Node {
                            pos,
                            channel,
                            level,
                        });
                    }
                }
            }
        }
    }
    propagate(region, &mut queue, &lookup);
}

pub fn relight_at(region: &mut impl LightRegion, pos: BlockPos, lookup: impl Fn(u32) -> Light) {
    let Some(chunk) = region.get_chunk_mut(chunk_pos(pos)) else {
        return;
    };
    let dim = chunk.dimension();
    if !dim.contains_y(pos[1]) {
        return;
    }
    let mut remove = VecDeque::new();
    let mut add = VecDeque::new();
    let mut seeds = Vec::new();
    for channel in [Channel::Sky, Channel::Block] {
        let level = channel.get(chunk, pos);
        if level > 0 {
            remove.push_back(Node {
                pos,
                channel,
                level,
            });
            channel.set(chunk, pos, 0);
        }
        seeds.extend(neighbours(pos, dim).map(|p| (p, channel)));
    }
    let [x, y, z] = pos;
    let height = chunk
        .highest_where(x, z, |id| lookup(id).filter >= 15)
        .map_or(dim.min_y(), |h| h + 1);
    for yy in (dim.min_y()..y).rev() {
        let p = [x, yy, z];
        if yy >= height || chunk.sky_light(p) != 15 {
            break;
        }
        Channel::Sky.set(chunk, p, 0);
        remove.push_back(Node {
            pos: p,
            channel: Channel::Sky,
            level: 15,
        });
    }
    for yy in height..=y {
        add.push_back(Node {
            pos: [x, yy, z],
            channel: Channel::Sky,
            level: 15,
        });
    }
    let emission = lighting(chunk, pos, &lookup).emission;
    if emission > 0 {
        add.push_back(Node {
            pos,
            channel: Channel::Block,
            level: emission,
        });
    }
    while let Some(node) = remove.pop_front() {
        let channel = node.channel;
        for p in neighbours(node.pos, dim) {
            let Some(target) = region.get_chunk_mut(chunk_pos(p)) else {
                continue;
            };
            let level = channel.get(target, p);
            if level == 0 {
                continue;
            }
            if level >= node.level {
                seeds.push((p, channel));
                continue;
            }
            channel.set(target, p, 0);
            remove.push_back(Node {
                pos: p,
                channel,
                level,
            });
            if matches!(channel, Channel::Block) {
                let level = lighting(target, p, &lookup).emission;
                if level > 0 {
                    add.push_back(Node {
                        pos: p,
                        channel,
                        level,
                    });
                }
            }
        }
    }
    for (p, channel) in seeds {
        if let Some(target) = region.get_chunk(chunk_pos(p)) {
            Node {
                pos: p,
                channel,
                level: channel.get(target, p),
            }
            .spread(region, &lookup, dim, &mut add);
        }
    }
    propagate(region, &mut add, &lookup);
}
