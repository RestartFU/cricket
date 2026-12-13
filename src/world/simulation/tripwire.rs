use super::*;

pub(super) const STRING: &str = "minecraft:trip_wire";
pub(super) const HOOK: &str = "minecraft:tripwire_hook";
const RECHECK: i64 = 10;
const MAX_DISTANCE: usize = 41;
const CONNECTS: [&str; 4] = [
    "minecraft:connection_north",
    "minecraft:connection_east",
    "minecraft:connection_south",
    "minecraft:connection_west",
];

fn facing(s: &BlockState) -> Face {
    [Face::South, Face::West, Face::North, Face::East][integer(s, "direction") as usize & 3]
}

fn hooks(world: &mut impl BlockAccess, pos: BlockPos) -> Vec<BlockPos> {
    let mut found = Vec::new();
    for face in HORIZONTAL {
        let mut p = pos;
        for _ in 0..MAX_DISTANCE {
            p = face.side(p);
            let Some(block) = state(world, p) else {
                break;
            };
            if block.name == HOOK && facing(block) == face.opposite() {
                found.push(p);
            }
            if block.name != STRING {
                break;
            }
        }
    }
    found
}

impl Simulation {
    pub fn press_tripwire(&mut self, world: &mut impl BlockAccess, pos: BlockPos) -> bool {
        let Some(s) = state(world, pos).filter(|s| s.name == STRING) else {
            return false;
        };
        let (min, max) = if integer(s, "suspended_bit") == 0 {
            (0.0, 0.09375)
        } else if integer(s, "attached_bit") != 0 {
            (0.0625, 0.15625)
        } else {
            (0.0, 0.5)
        };
        let on = world.tripwire_occupied(pos, min, max);
        let Some(id) = updated_id(world, pos, |s| set_flag(s, "powered_bit", on)) else {
            return false;
        };
        self.replace(world, pos, id);
        if on {
            self.ticks.after_ticks(pos, id, RECHECK);
        }
        true
    }

    pub fn break_tripwire(
        &mut self,
        world: &mut impl BlockAccess,
        pos: BlockPos,
        shears: bool,
    ) -> bool {
        let Some(s) = state(world, pos).filter(|s| s.name == STRING) else {
            return false;
        };
        if !shears && integer(s, "attached_bit") != 0 && integer(s, "disarmed_bit") == 0 {
            for p in hooks(world, pos) {
                if let Some(id) = updated_id(world, p, |s| set_flag(s, "powered_bit", true)) {
                    self.pulses
                        .insert(p, self.ticks.current().saturating_add(RECHECK));
                    self.replace(world, p, id);
                    self.ticks.after_ticks(p, id, RECHECK);
                }
            }
        }
        let air = world.registry().air();
        self.replace(world, pos, air)
    }

    pub(super) fn update_tripwires(
        &mut self,
        world: &mut impl BlockAccess,
        affected: &mut BTreeSet<BlockPos>,
    ) {
        let mut sources = BTreeSet::new();
        for &p in affected.iter() {
            match name(world, p) {
                STRING => {
                    let links = HORIZONTAL.map(|face| name(world, face.side(p)) == STRING);
                    self.adjust_string(world, p, |s| {
                        for (key, linked) in CONNECTS.into_iter().zip(links) {
                            set_flag(s, key, linked);
                        }
                    });
                    sources.extend(hooks(world, p));
                }
                HOOK => {
                    sources.insert(p);
                }
                _ => {}
            }
        }
        for start in sources {
            let Some(s) = state(world, start).filter(|s| s.name == HOOK) else {
                continue;
            };
            let face = facing(s);
            if self
                .pulses
                .get(&start)
                .is_some_and(|&t| t > self.ticks.current())
            {
                continue;
            }
            self.pulses.remove(&start);
            let supported = redstone::solid_top(world, face.opposite().side(start));
            if !supported {
                let air = world.registry().air();
                self.replace(world, start, air);
            }
            let mut path = Vec::new();
            let mut powered = false;
            let mut attached = false;
            let mut p = start;
            for _ in 0..MAX_DISTANCE {
                p = face.side(p);
                let Some(block) = state(world, p) else {
                    break;
                };
                if block.name != STRING {
                    attached = supported
                        && !path.is_empty()
                        && block.name == HOOK
                        && facing(block) == face.opposite();
                    break;
                }
                powered |=
                    integer(block, "powered_bit") != 0 && integer(block, "disarmed_bit") == 0;
                path.push(p);
            }
            if supported {
                self.set_hook(world, affected, start, attached, powered && attached);
            }
            if attached {
                self.set_hook(world, affected, p, true, powered);
            }
            for p in path {
                self.adjust_string(world, p, |s| set_flag(s, "attached_bit", attached));
            }
        }
    }

    fn adjust_string(
        &mut self,
        world: &mut impl BlockAccess,
        p: BlockPos,
        change: impl FnOnce(&mut BlockState),
    ) {
        if let Some(id) = updated_id(world, p, change)
            && self.replace(world, p, id)
            && state(world, p).is_some_and(|s| integer(s, "powered_bit") != 0)
        {
            self.ticks.after_ticks(p, id, RECHECK);
        }
    }

    fn set_hook(
        &mut self,
        world: &mut impl BlockAccess,
        affected: &mut BTreeSet<BlockPos>,
        pos: BlockPos,
        attached: bool,
        powered: bool,
    ) {
        if let Some(id) = updated_id(world, pos, |s| {
            set_flag(s, "attached_bit", attached);
            set_flag(s, "powered_bit", powered);
        }) && self.replace(world, pos, id)
        {
            self.ticks.after_ticks(pos, id, RECHECK);
            affected.insert(pos);
            affected.extend(neighbours(pos, self.dim));
        }
    }
}
