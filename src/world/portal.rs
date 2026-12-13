use super::{
    Axis, BlockAccess, BlockPos, Dimension, Face, LightRegion, blocks_within, range_3d,
    simulation::{integer, state, string},
};
use rustytunnel::nbt::Value;
use std::collections::{HashSet, VecDeque};

const SIDES: [Face; 4] = [Face::North, Face::South, Face::East, Face::West];

pub fn end_spawn(player: bool) -> [f64; 3] {
    [100.5, if player { 49.0 } else { 50.0 }, 0.5]
}

pub fn generate_end_platform(world: &mut impl BlockAccess) -> bool {
    let Some(obsidian) = world.registry().block_id("minecraft:obsidian") else {
        return false;
    };
    let air = world.registry().air();
    for p in range_3d([98, 48, -2], [102, 51, 2]) {
        world.set(p, if p[1] == 48 { obsidian } else { air });
    }
    true
}

fn frame(world: &mut impl BlockAccess, pos: BlockPos) -> Option<Face> {
    let s = state(world, pos)?;
    if s.name != "minecraft:end_portal_frame" || integer(s, "end_portal_eye_bit") == 0 {
        return None;
    }
    match string(s, "minecraft:cardinal_direction") {
        "north" => Some(Face::North),
        "east" => Some(Face::East),
        "south" => Some(Face::South),
        "west" => Some(Face::West),
        _ => None,
    }
}

fn line(pos: BlockPos, normal: Face) -> [BlockPos; 3] {
    let mid = normal.side(normal.side(pos));
    [
        normal.rotate_left().side(mid),
        mid,
        normal.rotate_right().side(mid),
    ]
}
fn square(pos: BlockPos) -> impl Iterator<Item = BlockPos> {
    range_3d(
        Face::North.side(Face::West.side(pos)),
        Face::South.side(Face::East.side(pos)),
    )
}
fn ring(world: &mut impl BlockAccess, center: BlockPos) -> bool {
    SIDES.into_iter().all(|side| {
        line(center, side)
            .into_iter()
            .all(|p| frame(world, p) == Some(side.opposite()))
    })
}
pub fn end_ring_intact(world: &mut impl BlockAccess, pos: BlockPos) -> bool {
    square(pos).any(|p| ring(world, p))
}
pub fn activate_end(world: &mut impl BlockAccess, pos: BlockPos) -> bool {
    let Some(face) = frame(world, pos) else {
        return false;
    };
    let Some(center) = line(pos, face).into_iter().find(|&p| ring(world, p)) else {
        return false;
    };
    let Some(id) = world.registry().block_id("minecraft:end_portal") else {
        return false;
    };
    let positions: Vec<_> = square(center).collect();
    if positions.iter().all(|&p| world.get(p) == id)
        || !world.on_portal(Dimension::End, false, &positions)
    {
        return false;
    }
    for p in positions {
        if world.get(p) != id {
            world.set(p, id);
        }
    }
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetherPortal {
    pub axis: Axis,
    pub width: usize,
    pub height: usize,
    pub spawn: BlockPos,
    pub positions: Vec<BlockPos>,
    pub active: bool,
}

fn portal_id(world: &impl BlockAccess, axis: Axis) -> Option<u32> {
    let key = match axis {
        Axis::X => "x",
        Axis::Z => "z",
        _ => return None,
    };
    world.registry().exact_state(
        "minecraft:portal",
        &[("portal_axis".into(), Value::String(key.into()))].into(),
    )
}
fn direction(axis: Axis) -> Face {
    if axis == Axis::X {
        Face::East
    } else {
        Face::South
    }
}

fn scan<W: BlockAccess>(
    world: &mut W,
    pos: BlockPos,
    axis: Axis,
    active: bool,
) -> Option<NetherPortal> {
    let obsidian = world.registry().block_id("minecraft:obsidian")?;
    let air = world.registry().air();
    let id = portal_id(world, axis)?;
    let matches = |world: &mut W, pos| {
        let value = world.get(pos);
        if active {
            value == id
        } else {
            value == air
                || world
                    .registry()
                    .state(value)
                    .is_some_and(|s| s.name == "minecraft:fire")
        }
    };
    if !matches(world, pos) {
        return None;
    }
    let right = direction(axis);
    let mut origin = pos;
    for face in [Face::Down, right.opposite()] {
        for step in 0..=21 {
            let next = face.side(origin);
            if !matches(world, next) {
                break;
            }
            if step == 21 {
                return None;
            }
            origin = next;
        }
    }
    let mut positions = Vec::new();
    let mut row = origin;
    let mut width = 0;
    let mut height = 0;
    while matches(world, row) {
        if height == 21 || world.get(right.opposite().side(row)) != obsidian {
            return None;
        }
        let mut p = row;
        let mut count = 0;
        while matches(world, p) {
            if count == 21 || (height == 0 && world.get(Face::Down.side(p)) != obsidian) {
                return None;
            }
            positions.push(p);
            p = right.side(p);
            count += 1;
        }
        if count < 2 || world.get(p) != obsidian || (height > 0 && width != count) {
            return None;
        }
        width = count;
        height += 1;
        row = Face::Up.side(row);
    }
    if height < 3 {
        return None;
    }
    for _ in 0..width {
        if world.get(row) != obsidian {
            return None;
        }
        row = right.side(row);
    }
    Some(NetherPortal {
        axis,
        width,
        height,
        positions,
        spawn: pos,
        active,
    })
}

pub fn nether_from_pos(
    world: &mut impl BlockAccess,
    dim: Dimension,
    pos: BlockPos,
) -> Option<NetherPortal> {
    if dim == Dimension::End {
        return None;
    }
    for active in [false, true] {
        for axis in [Axis::Z, Axis::X] {
            if let Some(portal) = scan(world, pos, axis, active) {
                return Some(portal);
            }
        }
    }
    None
}

pub fn activate_nether(world: &mut impl BlockAccess, dim: Dimension, pos: BlockPos) -> bool {
    let Some(portal) = nether_from_pos(world, dim, pos) else {
        return false;
    };
    let Some(id) = portal_id(world, portal.axis) else {
        return false;
    };
    if portal.active || !world.on_portal(Dimension::Nether, false, &portal.positions) {
        return false;
    }
    for p in portal.positions {
        world.set(p, id);
    }
    true
}

pub fn deactivate(world: &mut impl BlockAccess, pos: BlockPos) -> bool {
    let id = world.get(pos);
    let faces = if Some(id) == world.registry().block_id("minecraft:end_portal") {
        SIDES
    } else if let Some(axis) = [Axis::Z, Axis::X]
        .into_iter()
        .find(|&axis| portal_id(world, axis) == Some(id))
    {
        let right = direction(axis);
        [Face::Up, Face::Down, right, right.opposite()]
    } else {
        return false;
    };
    let mut seen = HashSet::from([pos]);
    let mut pending = VecDeque::from([pos]);
    let air = world.registry().air();
    while let Some(p) = pending.pop_front() {
        if world.get(p) != id {
            continue;
        }
        world.set(p, air);
        for face in faces {
            let next = face.side(p);
            if seen.insert(next) {
                pending.push_back(next);
            }
        }
    }
    true
}

pub fn find_nether(
    world: &mut (impl BlockAccess + LightRegion),
    dim: Dimension,
    origin: BlockPos,
    radius: i32,
) -> Option<NetherPortal> {
    let ids = [portal_id(world, Axis::X)?, portal_id(world, Axis::Z)?];
    let candidates = blocks_within(world, origin, radius, &ids).collect::<Vec<_>>();
    let mut seen = HashSet::new();
    let mut best = None;
    let mut distance = f64::INFINITY;
    for p in candidates {
        if seen.contains(&p) {
            continue;
        }
        let Some(portal) = nether_from_pos(world, dim, p).filter(|p| p.active) else {
            continue;
        };
        let mut closer = false;
        for &point in &portal.positions {
            seen.insert(point);
            let d = point
                .into_iter()
                .zip(origin)
                .map(|(x, y)| f64::from(x.abs_diff(y)).powi(2))
                .sum::<f64>();
            if d < distance {
                closer = true;
                distance = d;
            }
        }
        if closer {
            best = Some(portal);
        }
    }
    best
}

fn offset([x, y, z]: BlockPos, rotation: i32, width: i32, height: i32, depth: i32) -> BlockPos {
    let sign = if rotation & 2 == 0 { 1 } else { -1 };
    let dx = (rotation & 1) * sign;
    let dz = (1 - (rotation & 1)) * sign;
    [
        x.wrapping_add(dx * width + dz * depth),
        y + height,
        z.wrapping_add(dz * width - dx * depth),
    ]
}

fn suitable(world: &mut impl BlockAccess, pos: BlockPos, rotation: i32, wide: bool) -> bool {
    let air = world.registry().air();
    let width = if wide { -1..3 } else { 0..3 };
    let depth = if wide { 3 } else { 1 };
    for d in 0..depth {
        for w in width.clone() {
            let floor = world.get(offset(pos, rotation, w, -1, d));
            if !world
                .blocks()
                .get(floor)
                .is_some_and(|b| b.filter == 15 && !b.liquid)
            {
                return false;
            }
            for h in 0..4 {
                if world.get(offset(pos, rotation, w, h, d)) != air {
                    return false;
                }
            }
        }
    }
    true
}

fn site(
    world: &mut impl BlockAccess,
    dim: Dimension,
    origin: BlockPos,
    seed: i32,
    wide: bool,
) -> Option<(BlockPos, i32)> {
    let air = world.registry().air();
    let mut best = None;
    let mut minimum = f64::INFINITY;
    let count = if wide { 4 } else { 2 };
    for x in origin[0].saturating_sub(16)..=origin[0].saturating_add(16) {
        for z in origin[2].saturating_sub(16)..=origin[2].saturating_add(16) {
            let mut y = dim.max_y() - 1;
            while y >= dim.min_y() {
                if world.get([x, y, z]) == air {
                    while y > dim.min_y() && world.get([x, y - 1, z]) == air {
                        y -= 1;
                    }
                    let p = [x, y, z];
                    let distance = p
                        .into_iter()
                        .zip(origin)
                        .map(|(a, b)| (f64::from(a) - f64::from(b) + 0.5).powi(2))
                        .sum::<f64>();
                    if distance < minimum && suitable(world, p, seed % count, wide) {
                        best = Some((p, seed % count));
                        minimum = distance;
                    }
                }
                y -= 1;
            }
        }
    }
    best
}

pub fn create_nether(
    world: &mut impl BlockAccess,
    dim: Dimension,
    origin: BlockPos,
    rng: &mut impl rand::Rng,
) -> Option<NetherPortal> {
    if dim == Dimension::End {
        return None;
    }
    let rotation = rng.random_range(0..4);
    let site = site(world, dim, origin, rotation, true)
        .or_else(|| site(world, dim, origin, rotation, false));
    let [x, y, z] = origin;
    let (spawn, orientation) = site.unwrap_or((
        [x, y.max(70).min(dim.max_y() - 10).max(dim.min_y() + 1), z],
        0,
    ));
    let axis = if orientation & 1 == 0 {
        Axis::Z
    } else {
        Axis::X
    };
    let air = world.registry().air();
    let obsidian = world.registry().block_id("minecraft:obsidian")?;
    let id = portal_id(world, axis)?;
    let mut positions = Vec::with_capacity(6);
    let mut changes = Vec::new();
    if site.is_none() {
        for d in [-1, 1] {
            for w in 0..2 {
                for h in -1..3 {
                    changes.push((
                        offset(spawn, orientation, w, h, d),
                        if h < 0 { obsidian } else { air },
                    ));
                }
            }
        }
    }
    for w in -1..3 {
        for h in -1..4 {
            let p = offset(spawn, orientation, w, h, 0);
            let block = if (0..2).contains(&w) && (0..3).contains(&h) {
                positions.push(p);
                id
            } else {
                obsidian
            };
            changes.push((p, block));
        }
    }
    let affected: Vec<_> = changes.iter().map(|&(p, _)| p).collect();
    if !world.on_portal(Dimension::Nether, true, &affected) {
        return None;
    }
    for (p, id) in changes {
        world.set(p, id);
    }
    Some(NetherPortal {
        axis,
        width: 2,
        height: 3,
        spawn,
        positions,
        active: true,
    })
}

pub fn find_or_create_nether(
    world: &mut (impl BlockAccess + LightRegion),
    dim: Dimension,
    origin: BlockPos,
    radius: i32,
    rng: &mut impl rand::Rng,
) -> Option<NetherPortal> {
    find_nether(world, dim, origin, radius).or_else(|| create_nether(world, dim, origin, rng))
}
