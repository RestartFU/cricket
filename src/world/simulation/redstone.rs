use super::*;
use std::collections::{BTreeMap, VecDeque};

const WIRE: &str = "minecraft:redstone_wire";
const TORCH: &str = "minecraft:redstone_torch";
const OFF_TORCH: &str = "minecraft:unlit_redstone_torch";
const LEVER: &str = "minecraft:lever";
const WIRE_FACES: [&str; 4] = [
    "redstone_north",
    "redstone_east",
    "redstone_south",
    "redstone_west",
];
const TORCH_WINDOW: i64 = 60;
const TORCH_LIMIT: usize = 8;

#[derive(Default, Clone, Debug)]
pub(super) struct Torch {
    off: VecDeque<i64>,
    burned_out: bool,
    self_triggered: bool,
}
impl Torch {
    fn prune(&mut self, tick: i64) {
        while self
            .off
            .front()
            .is_some_and(|&t| tick.saturating_sub(t) >= TORCH_WINDOW)
        {
            self.off.pop_front();
        }
    }
}

fn direction(s: &str) -> Face {
    match s.split('_').next().unwrap_or_default() {
        "north" => Face::North,
        "south" => Face::South,
        "west" => Face::West,
        "east" => Face::East,
        "up" => Face::Up,
        _ => Face::Down,
    }
}
fn source(n: &str) -> bool {
    matches!(
        n,
        LEVER | TORCH | OFF_TORCH | "minecraft:redstone_block" | "minecraft:tripwire_hook"
    ) || n.ends_with("_pressure_plate")
        || n.ends_with("_button")
}
fn openable(n: &str) -> bool {
    n.ends_with("_door") || n.ends_with("trapdoor") || n.ends_with("fence_gate")
}
fn lamp(n: &str) -> bool {
    matches!(n, "minecraft:redstone_lamp" | "minecraft:lit_redstone_lamp")
}
fn sink(n: &str) -> bool {
    openable(n)
        || lamp(n)
        || matches!(
            n,
            TORCH | OFF_TORCH | "minecraft:tnt" | "minecraft:noteblock"
        )
}
fn conductive(world: &mut impl BlockAccess, p: BlockPos) -> bool {
    let id = world.get(p);
    let Some(s) = world.registry().state(id) else {
        return false;
    };
    if matches!(
        s.name.as_str(),
        WIRE | "minecraft:tnt" | "minecraft:glowstone" | "minecraft:barrier" | "minecraft:slime"
    ) || source(&s.name)
        || openable(&s.name)
    {
        return false;
    }
    world
        .blocks()
        .get(id)
        .is_some_and(|s| s.filter > 0 && !s.liquid)
}
pub(super) fn solid_top(world: &mut impl BlockAccess, p: BlockPos) -> bool {
    let Some(s) = state(world, p) else {
        return false;
    };
    if s.name.ends_with("_slab") && !s.name.contains("double") {
        return string(s, "minecraft:vertical_half") == "top" || integer(s, "top_slot_bit") != 0;
    }
    matches!(
        s.name.as_str(),
        "minecraft:glass"
            | "minecraft:glowstone"
            | "minecraft:redstone_block"
            | "minecraft:barrier"
            | "minecraft:slime"
            | "minecraft:tnt"
    ) || s.name.ends_with("_stained_glass")
        || conductive(world, p)
}

fn output(s: &BlockState, face: Face, strong: bool) -> u8 {
    match s.name.as_str() {
        "minecraft:redstone_block" if !strong => 15,
        TORCH
            if (!strong || face == Face::Up)
                && face != direction(string(s, "torch_facing_direction")) =>
        {
            15
        }
        LEVER
            if integer(s, "open_bit") != 0
                && (!strong || face == direction(string(s, "lever_direction")).opposite()) =>
        {
            15
        }
        "minecraft:tripwire_hook"
            if integer(s, "powered_bit") != 0
                && (!strong
                    || face
                        == [Face::North, Face::East, Face::South, Face::West]
                            [integer(s, "direction") as usize & 3]) =>
        {
            15
        }
        name if name.ends_with("_pressure_plate") && (!strong || face == Face::Down) => {
            integer(s, "redstone_signal").clamp(0, 15) as u8
        }
        name if name.ends_with("_button")
            && integer(s, "button_pressed_bit") != 0
            && (!strong || integer(s, "facing_direction") == face.opposite() as i32) =>
        {
            15
        }
        WIRE if !strong && face != Face::Up => {
            if let Some(i) = HORIZONTAL.iter().position(|&f| f == face)
                && string(s, WIRE_FACES[i]) == "none"
            {
                return 0;
            }
            integer(s, "redstone_signal").clamp(0, 15) as u8
        }
        _ => 0,
    }
}
fn conducted(world: &mut impl BlockAccess, pos: BlockPos, weak: bool) -> u8 {
    if !conductive(world, pos) {
        return 0;
    }
    let mut power = 0;
    for face in Face::ALL {
        if let Some(s) = state(world, face.side(pos)) {
            let strong = !weak || s.name != WIRE;
            power = power.max(output(s, face.opposite(), strong));
        }
    }
    power
}
fn input(world: &mut impl BlockAccess, pos: BlockPos, include_wires: bool) -> u8 {
    let mut power = 0;
    for face in Face::ALL {
        let p = face.side(pos);
        if let Some(s) = state(world, p)
            && (include_wires || s.name != WIRE)
        {
            power = power.max(output(s, face.opposite(), false));
        }
        power = power.max(conducted(world, p, include_wires));
        if power == 15 {
            break;
        }
    }
    power
}
fn torch_powered(world: &mut impl BlockAccess, pos: BlockPos) -> bool {
    let Some(s) = state(world, pos) else {
        return false;
    };
    let support = direction(string(s, "torch_facing_direction")).side(pos);
    if let Some(block) = state(world, support)
        && Face::ALL
            .into_iter()
            .any(|face| output(block, face, false) > 0)
    {
        return true;
    }
    conducted(world, support, true) > 0
}

struct Wire {
    edges: Vec<BlockPos>,
    shape: [&'static str; 4],
    power: u8,
    source: Option<BlockPos>,
}
impl Wire {
    fn new(world: &mut impl BlockAccess, pos: BlockPos) -> Self {
        let mut shape = ["none"; 4];
        let mut edges = Vec::new();
        let above = Face::Up.side(pos);
        let below = Face::Down.side(pos);
        for (i, face) in HORIZONTAL.into_iter().enumerate() {
            let side = face.side(pos);
            let up = Face::Up.side(side);
            let down = Face::Down.side(side);
            let side_name = name(world, side);
            if side_name == WIRE {
                edges.push(side);
                shape[i] = "side";
            } else if source(side_name)
                || openable(side_name)
                || matches!(side_name, "minecraft:jukebox" | "minecraft:lectern")
            {
                shape[i] = "side";
            }
            if name(world, up) == WIRE && solid_top(world, side) && !conductive(world, above) {
                edges.push(up);
                if !matches!(
                    name(world, above),
                    "minecraft:glowstone" | "minecraft:slime" | "minecraft:barrier"
                ) {
                    shape[i] = if name(world, side).ends_with("_slab") {
                        "side"
                    } else {
                        "up"
                    };
                }
            }
            if name(world, down) == WIRE && !conductive(world, side) {
                if !matches!(
                    name(world, below),
                    "minecraft:glowstone" | "minecraft:slime"
                ) && !name(world, below).ends_with("_slab")
                {
                    edges.push(down);
                }
                if shape[i] == "none"
                    && !matches!(
                        name(world, side),
                        "minecraft:glowstone" | "minecraft:slime" | "minecraft:barrier"
                    )
                {
                    shape[i] = "side";
                }
            }
        }
        match shape.iter().filter(|&&v| v != "none").count() {
            0 => shape.fill("side"),
            1 => {
                if let Some(i) = shape.iter().position(|&v| v != "none") {
                    shape[(i + 2) % 4] = "side";
                }
            }
            _ => {}
        }
        let power = input(world, pos, false);
        let source = if power == 0 {
            None
        } else {
            Face::ALL
                .into_iter()
                .map(|f| f.side(pos))
                .find(|&p| name(world, p) == TORCH)
        };
        Self {
            shape,
            edges,
            power,
            source,
        }
    }
    fn write(&self, world: &mut impl BlockAccess, pos: BlockPos) {
        let Some(s) = state(world, pos) else {
            return;
        };
        let old = integer(s, "redstone_signal") as u8;
        if old != self.power && !world.on_redstone(pos, old, self.power) {
            return;
        }
        if let Some(id) = updated_id(world, pos, |b| {
            b.properties
                .insert("redstone_signal".into(), Value::Int(i32::from(self.power)));
            for (key, link) in WIRE_FACES.into_iter().zip(self.shape) {
                if let Some(v) = b.properties.get_mut(key) {
                    *v = Value::String(link.into());
                }
            }
        }) && world.get(pos) != id
        {
            world.set(pos, id);
        }
    }
}

fn propagate_wires(wires: &mut BTreeMap<BlockPos, Wire>) {
    let mut queue: VecDeque<_> = wires
        .iter()
        .filter_map(|(&p, w)| (w.power > 1).then_some(p))
        .collect();
    while let Some(p) = queue.pop_front() {
        let wire = &wires[&p];
        let power = wire.power - 1;
        let source = wire.source;
        for next in wire.edges.clone() {
            if let Some(target) = wires.get_mut(&next)
                && target.power < power
            {
                target.power = power;
                target.source = source;
                if power > 1 {
                    queue.push_back(next);
                }
            }
        }
    }
}

impl Simulation {
    pub fn power(&self, world: &mut impl BlockAccess, pos: BlockPos) -> u8 {
        if name(world, pos) == WIRE {
            return state(world, pos)
                .map_or(0, |s| integer(s, "redstone_signal").clamp(0, 15) as u8);
        }
        if !sink(name(world, pos)) && conductive(world, pos) {
            return conducted(world, pos, true);
        }
        input(world, pos, true)
    }
    pub(super) fn propagate(
        &mut self,
        world: &mut impl BlockAccess,
        mut affected: BTreeSet<BlockPos>,
    ) {
        let mut wires = BTreeMap::new();
        let mut sinks = BTreeSet::new();
        for p in std::mem::take(&mut affected) {
            affected.insert(p);
            affected.extend(neighbours(p, self.dim));
        }
        let mut seen = BTreeSet::new();
        while let Some(pos) = affected.pop_first() {
            if !seen.insert(pos) {
                continue;
            }
            let n = name(world, pos);
            if sink(n) {
                sinks.insert(pos);
            }
            if n != WIRE {
                continue;
            }
            if !solid_top(world, Face::Down.side(pos)) {
                let air = world.registry().air();
                self.replace(world, pos, air);
                continue;
            }
            let wire = Wire::new(world, pos);
            affected.extend(wire.edges.iter().copied());
            for p in neighbours(pos, self.dim) {
                affected.insert(p);
                if conductive(world, p) {
                    affected.extend(neighbours(p, self.dim));
                }
            }
            wires.insert(pos, wire);
        }
        propagate_wires(&mut wires);
        for (&p, wire) in &wires {
            wire.write(world, p);
        }
        for p in sinks {
            let Some(block) = state(world, p) else {
                continue;
            };
            if matches!(block.name.as_str(), TORCH | OFF_TORCH) {
                let lit = block.name == TORCH;
                let support = direction(string(block, "torch_facing_direction")).side(p);
                let powered = torch_powered(world, p);
                let torch = self.torches.entry(p).or_default();
                torch.prune(self.ticks.current());
                let triggered = neighbours(support, self.dim)
                    .any(|n| wires.get(&n).is_some_and(|w| w.source == Some(p)));
                if torch.burned_out && !triggered && torch.off.len() < TORCH_LIMIT {
                    torch.burned_out = false;
                }
                if lit == powered && !torch.burned_out {
                    torch.self_triggered = triggered;
                    self.ticks.after_ticks(p, world.get(p), 2);
                }
                continue;
            }
            let old = self.power.get(&p).copied().unwrap_or(0);
            let new = self.power(world, p);
            if old == new || !world.on_redstone(p, old, new) {
                continue;
            }
            if new == 0 {
                self.power.remove(&p);
            } else {
                self.power.insert(p, new);
            }
            if (old == 0) != (new == 0) {
                self.edge(world, p, new > 0);
            }
        }
    }
    fn edge(&mut self, world: &mut impl BlockAccess, pos: BlockPos, on: bool) {
        match name(world, pos) {
            "minecraft:tnt" if on => {
                let air = world.registry().air();
                self.replace(world, pos, air);
                world.prime_tnt(pos);
            }
            "minecraft:noteblock" if on => {
                if world.get(Face::Up.side(pos)) == world.registry().air() {
                    world.play_note(pos);
                }
            }
            n if lamp(n) => {
                let target = if on {
                    "minecraft:lit_redstone_lamp"
                } else {
                    "minecraft:redstone_lamp"
                };
                if let Some(id) = world.registry().block_id(target) {
                    self.replace(world, pos, id);
                }
            }
            n if openable(n) => self.open(world, pos, on, true),
            _ => {}
        }
    }
    fn open(&mut self, world: &mut impl BlockAccess, pos: BlockPos, on: bool, automatic: bool) {
        let Some(s) = state(world, pos) else {
            return;
        };
        let door = s.name.ends_with("_door");
        let other = if integer(s, "upper_block_bit") != 0 {
            Face::Down.side(pos)
        } else {
            Face::Up.side(pos)
        };
        let door_name = door.then(|| name(world, pos).to_owned());
        if door_name.is_some_and(|name_here| name(world, other) == name_here) {
            if automatic && !on && self.power(world, other) > 0 {
                return;
            }
            if let Some(id) = updated_id(world, other, |s| set_flag(s, "open_bit", on)) {
                self.replace(world, other, id);
            }
        }
        if let Some(id) = updated_id(world, pos, |s| set_flag(s, "open_bit", on)) {
            self.replace(world, pos, id);
        }
    }
    pub fn activate(&mut self, world: &mut impl BlockAccess, pos: BlockPos) -> bool {
        let Some(s) = state(world, pos) else {
            return false;
        };
        let n = s.name.as_str();
        if openable(n) {
            let on = integer(s, "open_bit") == 0;
            self.open(world, pos, on, false);
            return true;
        }
        let button = n.ends_with("_button");
        let delay = if n.starts_with("minecraft:stone_")
            || n.starts_with("minecraft:polished_blackstone_")
        {
            20
        } else {
            30
        };
        let Some(id) = updated_id(world, pos, |s| {
            let key = match s.name.as_str() {
                LEVER => "open_bit",
                name if name.ends_with("_button") => {
                    set_flag(s, "button_pressed_bit", true);
                    return;
                }
                "minecraft:powered_repeater" | "minecraft:unpowered_repeater" => {
                    let delay = (integer(s, "repeater_delay") + 1) % 4;
                    s.properties
                        .insert("repeater_delay".into(), Value::Int(delay));
                    return;
                }
                "minecraft:powered_comparator" | "minecraft:unpowered_comparator" => {
                    "output_subtract_bit"
                }
                _ => return,
            };
            let on = integer(s, key) == 0;
            set_flag(s, key, on);
        }) else {
            return false;
        };
        if !self.replace(world, pos, id) {
            return false;
        }
        if button {
            self.ticks.after_ticks(pos, id, delay);
        }
        true
    }
    pub fn press_plate(&mut self, world: &mut impl BlockAccess, pos: BlockPos) -> bool {
        let n = name(world, pos);
        if !n.ends_with("_pressure_plate") {
            return false;
        }
        let heavy = n == "minecraft:heavy_weighted_pressure_plate";
        let weighted = heavy || n == "minecraft:light_weighted_pressure_plate";
        let living_only = matches!(
            n,
            "minecraft:stone_pressure_plate" | "minecraft:polished_blackstone_pressure_plate"
        );
        let count = world.plate_occupants(pos, living_only);
        let power = if heavy {
            count.div_ceil(10).min(15)
        } else if weighted {
            count.min(15)
        } else {
            count.min(1) * 15
        };
        let Some(id) = updated_id(world, pos, |s| {
            s.properties
                .insert("redstone_signal".into(), Value::Int(power as i32));
        }) else {
            return false;
        };
        self.replace(world, pos, id);
        if power > 0 {
            self.ticks
                .after_ticks(pos, id, if weighted { 10 } else { 20 });
        }
        true
    }
    pub(super) fn tick_component(&mut self, world: &mut impl BlockAccess, pos: BlockPos) {
        match name(world, pos) {
            tripwire::STRING => {
                self.press_tripwire(world, pos);
            }
            tripwire::HOOK => {
                self.dirty.insert(pos);
            }
            TORCH | OFF_TORCH => {
                let powered = torch_powered(world, pos);
                let torch = self.torches.entry(pos).or_default();
                torch.prune(self.ticks.current());
                if torch.burned_out {
                    return;
                }
                if powered && torch.self_triggered {
                    torch.off.push_back(self.ticks.current());
                    torch.burned_out = torch.off.len() >= TORCH_LIMIT;
                }
                torch.self_triggered = false;
                if let Some(id) = updated_id(world, pos, |s| {
                    s.name = if powered { OFF_TORCH } else { TORCH }.into()
                }) {
                    self.replace(world, pos, id);
                }
            }
            n if n.ends_with("_pressure_plate") => {
                self.press_plate(world, pos);
            }
            n if n.ends_with("_button") => {
                if let Some(id) =
                    updated_id(world, pos, |s| set_flag(s, "button_pressed_bit", false))
                {
                    self.replace(world, pos, id);
                }
            }
            _ => {}
        }
    }
}
