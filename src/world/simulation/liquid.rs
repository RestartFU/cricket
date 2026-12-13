use super::*;
use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquidKind {
    Water,
    Lava,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Liquid {
    pub kind: LiquidKind,
    pub depth: u8,
    pub falling: bool,
    pub still: bool,
}
impl Liquid {
    pub fn source(kind: LiquidKind) -> Self {
        Self {
            kind,
            depth: 8,
            falling: false,
            still: true,
        }
    }
    pub fn is_source(self) -> bool {
        self.depth == 8 && !self.falling
    }
    pub fn decay(self) -> u8 {
        match self.kind {
            LiquidKind::Water => 1,
            LiquidKind::Lava => 2,
        }
    }
    pub fn flowing(self, depth: u8, falling: bool) -> Self {
        Self {
            depth,
            falling,
            still: false,
            ..self
        }
    }
    pub fn from_id(registry: &Registry, id: u32) -> Option<Self> {
        let s = registry.state(id)?;
        let kind = match s.name.as_str() {
            "minecraft:water" | "minecraft:flowing_water" => LiquidKind::Water,
            "minecraft:lava" | "minecraft:flowing_lava" => LiquidKind::Lava,
            _ => return None,
        };
        let raw = integer(s, "liquid_depth");
        Some(Self {
            kind,
            depth: 8 - (raw & 7) as u8,
            falling: raw & 8 != 0,
            still: !s.name.starts_with("minecraft:flowing_"),
        })
    }
    pub fn at(world: &mut impl BlockAccess, pos: BlockPos) -> Option<Self> {
        Self::layer_at(world, pos).map(|(_, liquid)| liquid)
    }
    pub(super) fn layer_at(world: &mut impl BlockAccess, pos: BlockPos) -> Option<(u32, Self)> {
        let id = world.get(pos);
        if let Some(liquid) = Self::from_id(world.registry(), id) {
            return Some((id, liquid));
        }
        let id = world.get_secondary(pos);
        Self::from_id(world.registry(), id).map(|liquid| (id, liquid))
    }
    pub fn id(self, registry: &Registry) -> Option<u32> {
        if !(1..=8).contains(&self.depth) {
            return None;
        }
        let name = match (self.kind, self.still) {
            (LiquidKind::Water, true) => "minecraft:water",
            (LiquidKind::Water, false) => "minecraft:flowing_water",
            (LiquidKind::Lava, true) => "minecraft:lava",
            (LiquidKind::Lava, false) => "minecraft:flowing_lava",
        };
        let value = i32::from(8 - self.depth) + if self.falling { 8 } else { 0 };
        registry.exact_state(name, &[("liquid_depth".into(), Value::Int(value))].into())
    }
}
fn accepts(registry: &Registry, blocks: &crate::block::Blocks, id: u32, liquid: Liquid) -> bool {
    if liquid.kind != LiquidKind::Water || !blocks.get(id).is_some_and(|p| p.displaces_liquid) {
        return false;
    }
    match registry.state(id).map(|state| state.name.as_str()) {
        Some("minecraft:lever" | "minecraft:end_rod" | "minecraft:tripwire_hook") => true,
        Some(name) if name.starts_with("minecraft:light_block") => true,
        Some(name) if name.ends_with("_slab") => liquid.depth == 8 && !name.contains("double"),
        _ => liquid.is_source(),
    }
}

pub fn displace_liquid(
    registry: &Registry,
    blocks: &crate::block::Blocks,
    before: u32,
    secondary: u32,
    new: u32,
) -> [u32; 2] {
    let air = registry.air();
    if new == air {
        return [secondary, air];
    }
    if !blocks.get(new).is_some_and(|p| p.displaces_liquid) {
        return [new, air];
    }
    let displaced = Liquid::from_id(registry, before)
        .filter(|&liquid| accepts(registry, blocks, new, liquid))
        .map_or(secondary, |_| before);
    [new, displaced]
}
fn side_closed(world: &mut impl BlockAccess, pos: BlockPos, other: BlockPos) -> bool {
    let Some(s) = state(world, pos) else {
        return false;
    };
    if s.name.ends_with("_slab") {
        return other[1] < pos[1] && string(s, "minecraft:vertical_half") != "top";
    }
    if s.name.ends_with("_stairs") {
        let top = integer(s, "upside_down_bit") == 1;
        if other[1] != pos[1] {
            return (other[1] > pos[1]) == top;
        }
        let face = [Face::East, Face::West, Face::South, Face::North]
            [(integer(s, "weirdo_direction") & 3) as usize];
        return face.side(pos) == other;
    }
    false
}
fn removable(name: &str) -> bool {
    matches!(
        name,
        "minecraft:air"
            | "minecraft:fire"
            | "minecraft:soul_fire"
            | "minecraft:web"
            | "minecraft:trip_wire"
            | "minecraft:deadbush"
            | "minecraft:short_grass"
            | "minecraft:tall_grass"
            | "minecraft:fern"
            | "minecraft:large_fern"
            | "minecraft:vine"
            | "minecraft:waterlily"
            | "minecraft:nether_wart"
            | "minecraft:nether_sprouts"
            | "minecraft:reeds"
            | "minecraft:redstone_wire"
            | "minecraft:torch"
            | "minecraft:sea_pickle"
            | "minecraft:cocoa"
            | "minecraft:dandelion"
            | "minecraft:poppy"
            | "minecraft:wheat"
            | "minecraft:carrots"
            | "minecraft:potatoes"
            | "minecraft:beetroot"
    ) || [
        "_torch",
        "_carpet",
        "_tulip",
        "_sapling",
        "_coral",
        "_flower",
        "_mushroom",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}
fn can_flow(
    world: &mut impl BlockAccess,
    dim: Dimension,
    liquid: Liquid,
    dest: BlockPos,
    sideways: bool,
) -> bool {
    if !dim.contains_y(dest[1]) {
        return false;
    }
    if let Some(there) = Liquid::at(world, dest) {
        return !sideways || (there.kind == liquid.kind && !there.is_source());
    }
    let id = world.get(dest);
    removable(name(world, dest))
        || accepts(
            world.registry(),
            world.blocks(),
            id,
            liquid.flowing(liquid.depth.saturating_sub(liquid.decay()), !sideways),
        )
}

impl Simulation {
    fn write_liquid(
        &mut self,
        world: &mut impl BlockAccess,
        src: BlockPos,
        dest: BlockPos,
        id: u32,
    ) -> bool {
        if !world.on_liquid(src, dest, id) {
            return false;
        }
        let block = world.get(dest);
        let secondary = world.get_secondary(dest);
        let waterlogged = if id == world.registry().air() {
            secondary != id && Liquid::from_id(world.registry(), secondary).is_some()
        } else {
            Liquid::from_id(world.registry(), id)
                .is_some_and(|liquid| accepts(world.registry(), world.blocks(), block, liquid))
        };
        if waterlogged {
            if secondary == id {
                return false;
            }
            world.set_secondary(dest, id);
            if world.get_secondary(dest) != id {
                return false;
            }
            self.invalidate(world, dest);
            return true;
        }
        self.replace(world, dest, id)
    }
    fn solidify(
        &mut self,
        world: &mut impl BlockAccess,
        src: BlockPos,
        dest: BlockPos,
        material: &str,
    ) -> bool {
        let Some(id) = world.registry().block_id(material) else {
            return false;
        };
        self.write_liquid(world, src, dest, id)
    }
    pub(super) fn react(
        &mut self,
        world: &mut impl BlockAccess,
        pos: BlockPos,
        liquid: Liquid,
    ) -> bool {
        if liquid.kind == LiquidKind::Water {
            if !self.dim.water_evaporates() {
                return false;
            }
            let air = world.registry().air();
            return self.write_liquid(world, pos, pos, air);
        }
        let basalt = name(world, Face::Down.side(pos)) == "minecraft:soul_soil";
        for neighbour in neighbours(pos, self.dim) {
            if neighbour[1] < pos[1] {
                continue;
            }
            if basalt && name(world, neighbour) == "minecraft:blue_ice" {
                return self.solidify(world, neighbour, pos, "minecraft:basalt");
            }
            if Liquid::at(world, neighbour).is_some_and(|other| other.kind == LiquidKind::Water) {
                return self.solidify(
                    world,
                    neighbour,
                    pos,
                    if liquid.is_source() {
                        "minecraft:obsidian"
                    } else {
                        "minecraft:cobblestone"
                    },
                );
            }
        }
        false
    }
    fn flow(
        &mut self,
        world: &mut impl BlockAccess,
        src: BlockPos,
        dest: BlockPos,
        liquid: Liquid,
    ) {
        if !self.dim.contains_y(dest[1]) {
            return;
        }
        let block = world.get(dest);
        if world.get_secondary(dest) != world.registry().air() {
            return;
        }
        if let Some(there) = Liquid::from_id(world.registry(), block) {
            if there.kind != liquid.kind {
                if there.kind == LiquidKind::Lava {
                    self.solidify(
                        world,
                        src,
                        dest,
                        if there.is_source() {
                            "minecraft:obsidian"
                        } else {
                            "minecraft:cobblestone"
                        },
                    );
                } else if src[1] > dest[1] {
                    self.solidify(world, src, dest, "minecraft:stone");
                } else {
                    self.solidify(world, dest, src, "minecraft:cobblestone");
                }
                return;
            }
            if there.falling || there.depth >= liquid.depth {
                return;
            }
        } else if !removable(name(world, dest))
            && !accepts(world.registry(), world.blocks(), block, liquid)
        {
            return;
        }
        if let Some(id) = liquid.id(world.registry()) {
            self.write_liquid(world, src, dest, id);
        }
    }
    pub(super) fn tick_liquid(
        &mut self,
        world: &mut impl BlockAccess,
        pos: BlockPos,
        mut liquid: Liquid,
    ) {
        if self.react(world, pos, liquid) {
            return;
        }
        let below = Face::Down.side(pos);
        if liquid.kind == LiquidKind::Water && liquid.depth == 7 {
            let sources = HORIZONTAL
                .into_iter()
                .filter(|f| {
                    Liquid::at(world, f.side(pos))
                        .is_some_and(|l| l.kind == LiquidKind::Water && l.is_source())
                })
                .count();
            if sources >= 2
                && !can_flow(world, self.dim, liquid, below, true)
                && let Some(id) = Liquid::source(LiquidKind::Water).id(world.registry())
                && !self.write_liquid(world, pos, pos, id)
            {
                return;
            }
        }
        if !liquid.is_source()
            && !neighbours(pos, self.dim).any(|p| {
                p[1] >= pos[1]
                    && !side_closed(world, p, pos)
                    && Liquid::at(world, p).is_some_and(|l| {
                        l.kind == liquid.kind
                            && (p[1] > pos[1] || l.is_source() || l.depth > liquid.depth)
                    })
            })
        {
            let id = if liquid.depth > 4 {
                liquid
                    .flowing(liquid.depth - 2 * liquid.decay(), false)
                    .id(world.registry())
            } else {
                None
            }
            .unwrap_or_else(|| world.registry().air());
            self.write_liquid(world, pos, pos, id);
            return;
        }
        let down = can_flow(world, self.dim, liquid, below, false);
        if down {
            if !side_closed(world, pos, below) {
                self.flow(world, pos, below, liquid.flowing(8, true));
            }
        } else if liquid.falling {
            liquid = liquid.flowing(8, true);
        }
        if liquid.depth <= liquid.decay() || (!liquid.is_source() && down) {
            return;
        }
        let directions = shortest_paths(world, self.dim, liquid, pos);
        let flowing = liquid.flowing(liquid.depth - liquid.decay(), false);
        for (i, face) in HORIZONTAL.into_iter().enumerate() {
            if directions[i] && !side_closed(world, pos, face.side(pos)) {
                self.flow(world, pos, face.side(pos), flowing);
            }
        }
    }
}

fn shortest_paths(
    world: &mut impl BlockAccess,
    dim: Dimension,
    liquid: Liquid,
    pos: BlockPos,
) -> [bool; 4] {
    let steps = (liquid.depth + 2) / (2 * liquid.decay());
    let mut directions = [false; 4];
    let mut best = steps + 1;
    let mut queue = VecDeque::new();
    let mut seen = HashSet::new();
    for (i, face) in HORIZONTAL.into_iter().enumerate() {
        if !side_closed(world, pos, face.side(pos)) {
            queue.push_back((face.side(pos), i, 1));
        }
    }
    while let Some((p, first, distance)) = queue.pop_front() {
        if distance > best || distance > steps {
            break;
        }
        if !seen.insert((p, first)) || !can_flow(world, dim, liquid, p, true) {
            continue;
        }
        if can_flow(world, dim, liquid, Face::Down.side(p), false) {
            best = distance;
            directions[first] = true;
        } else if distance < best && distance < steps {
            for face in HORIZONTAL {
                queue.push_back((face.side(p), first, distance + 1));
            }
        }
    }
    if directions.contains(&true) {
        directions
    } else {
        [true; 4]
    }
}
