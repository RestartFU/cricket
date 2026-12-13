use super::*;
use crate::block::Blocks;
use std::sync::OnceLock;

struct Map {
    registry: &'static Registry,
    blocks: &'static Blocks,
    states: HashMap<BlockPos, u32>,
    secondary: HashMap<BlockPos, u32>,
    occupants: usize,
    notes: usize,
    forbid_liquid: bool,
}
impl Map {
    fn new() -> Self {
        static DATA: OnceLock<(Registry, Blocks)> = OnceLock::new();
        let (registry, blocks) = DATA.get_or_init(|| {
            let registry = Registry::vanilla().unwrap();
            let blocks = Blocks::vanilla(&registry).unwrap();
            (registry, blocks)
        });
        Self {
            registry,
            blocks,
            states: HashMap::new(),
            secondary: HashMap::new(),
            occupants: 0,
            notes: 0,
            forbid_liquid: false,
        }
    }
    fn put(&mut self, pos: BlockPos, material: &str) {
        let id = self
            .registry
            .block_id(&format!("minecraft:{material}"))
            .unwrap_or_else(|| panic!("missing {material}"));
        self.set(pos, id);
    }
    fn base(&mut self) {
        for p in super::super::range_3d([-8, 0, -8], [20, 0, 8]) {
            self.put(p, "stone");
        }
    }
    fn liquid(&mut self, pos: BlockPos, liquid: Liquid) {
        self.set(pos, liquid.id(self.registry).unwrap());
    }
}
impl BlockAccess for Map {
    fn get(&mut self, p: BlockPos) -> u32 {
        self.states.get(&p).copied().unwrap_or(self.registry.air())
    }
    fn set(&mut self, p: BlockPos, id: u32) {
        self.states.insert(p, id);
    }
    fn get_secondary(&mut self, p: BlockPos) -> u32 {
        self.secondary
            .get(&p)
            .copied()
            .unwrap_or(self.registry.air())
    }
    fn set_secondary(&mut self, p: BlockPos, id: u32) {
        self.secondary.insert(p, id);
    }
    fn registry(&self) -> &Registry {
        self.registry
    }
    fn blocks(&self) -> &Blocks {
        self.blocks
    }
    fn on_liquid(&mut self, _: BlockPos, _: BlockPos, _: u32) -> bool {
        !self.forbid_liquid
    }
    fn plate_occupants(&mut self, _: BlockPos, _: bool) -> usize {
        self.occupants
    }
    fn play_note(&mut self, _: BlockPos) {
        self.notes += 1;
    }
}

#[test]
fn wire_loss_and_removal() {
    let mut w = Map::new();
    let mut sim = Simulation::new(Dimension::Overworld);
    w.base();
    w.put([-1, 1, 0], "redstone_block");
    for x in 0..17 {
        w.put([x, 1, 0], "redstone_wire");
    }
    sim.changed(&mut w, [-1, 1, 0]);
    sim.tick(&mut w, 1);
    for x in 0..17 {
        assert_eq!(sim.power(&mut w, [x, 1, 0]), 15_u8.saturating_sub(x as u8));
    }
    assert_eq!(
        string(state(&mut w, [4, 1, 0]).unwrap(), "redstone_east"),
        "side"
    );
    w.put([-1, 1, 0], "air");
    sim.changed(&mut w, [-1, 1, 0]);
    sim.tick(&mut w, 2);
    for x in 0..17 {
        assert_eq!(sim.power(&mut w, [x, 1, 0]), 0);
    }
}

#[test]
fn lever_only_plays_notes_on_rising_edges() {
    let mut w = Map::new();
    let mut sim = Simulation::new(Dimension::Overworld);
    let lever = [0, 1, 0];
    w.base();
    w.put(lever, "lever");
    let id = updated_id(&mut w, lever, |s| set_flag(s, "open_bit", false)).unwrap();
    w.set(lever, id);
    w.put([1, 1, 0], "noteblock");
    assert!(sim.activate(&mut w, lever));
    sim.tick(&mut w, 1);
    assert_eq!(w.notes, 1);
    sim.changed(&mut w, [1, 2, 0]);
    sim.tick(&mut w, 2);
    assert_eq!(w.notes, 1);
    assert!(sim.activate(&mut w, lever));
    sim.tick(&mut w, 3);
    assert_eq!(w.notes, 1);
    assert!(sim.activate(&mut w, lever));
    sim.tick(&mut w, 4);
    assert_eq!(w.notes, 2);
}

#[test]
fn weighted_plate_schedules_release() {
    let mut w = Map::new();
    let mut sim = Simulation::new(Dimension::Overworld);
    w.base();
    let pos = [0, 1, 1];
    w.put(pos, "heavy_weighted_pressure_plate");
    w.occupants = 23;
    assert!(sim.press_plate(&mut w, pos));
    assert_eq!(integer(state(&mut w, pos).unwrap(), "redstone_signal"), 3);
    w.occupants = 0;
    sim.tick(&mut w, 9);
    assert_eq!(integer(state(&mut w, pos).unwrap(), "redstone_signal"), 3);
    sim.tick(&mut w, 10);
    assert_eq!(integer(state(&mut w, pos).unwrap(), "redstone_signal"), 0);
}

#[test]
fn liquid_depth_and_falling_state() {
    let w = Map::new();
    for kind in [LiquidKind::Water, LiquidKind::Lava] {
        for depth in 1..=8 {
            for falling in [true, false] {
                for still in [true, false] {
                    let liquid = Liquid {
                        kind,
                        depth,
                        falling,
                        still,
                    };
                    assert_eq!(
                        Liquid::from_id(w.registry, liquid.id(w.registry).unwrap()),
                        Some(liquid)
                    );
                }
            }
        }
    }
}

#[test]
fn shortest_flow_path_and_hook() {
    let mut w = Map::new();
    w.base();
    let mut sim = Simulation::new(Dimension::Overworld);
    let pos = [0, 1, 0];
    let water = Liquid::source(LiquidKind::Water);
    w.liquid(pos, water);
    w.put([2, 0, 0], "air");
    w.forbid_liquid = true;
    sim.changed(&mut w, pos);
    sim.tick(&mut w, 5);
    assert!(Liquid::at(&mut w, [1, 1, 0]).is_none());
    w.forbid_liquid = false;
    sim.changed(&mut w, pos);
    sim.tick(&mut w, 10);
    assert_eq!(Liquid::at(&mut w, [1, 1, 0]), Some(water.flowing(7, false)));
    assert!(Liquid::at(&mut w, [-1, 1, 0]).is_none());
    sim.tick(&mut w, 15);
    assert_eq!(Liquid::at(&mut w, [2, 1, 0]), Some(water.flowing(6, false)));
    sim.tick(&mut w, 20);
    assert_eq!(Liquid::at(&mut w, [2, 0, 0]), Some(water.flowing(8, true)));
}

#[test]
fn liquid_hardening_and_water_sources() {
    let mut w = Map::new();
    w.base();
    let mut sim = Simulation::new(Dimension::Overworld);
    let water = Liquid::source(LiquidKind::Water);
    let lava = Liquid::source(LiquidKind::Lava);
    w.liquid([0, 1, 0], lava);
    w.liquid([1, 1, 0], water);
    w.liquid([2, 1, 0], water.flowing(7, false));
    w.liquid([3, 1, 0], water);
    sim.changed(&mut w, [1, 1, 0]);
    sim.tick(&mut w, 1);
    assert_eq!(name(&mut w, [0, 1, 0]), "minecraft:obsidian");
    sim.tick(&mut w, 5);
    assert_eq!(Liquid::at(&mut w, [2, 1, 0]), Some(water));
    let mut nether = Simulation::new(Dimension::Nether);
    nether.changed(&mut w, [2, 1, 0]);
    nether.tick(&mut w, 1);
    assert_eq!(name(&mut w, [2, 1, 0]), "minecraft:air");
}

#[test]
fn flowing_water_and_block_displacement() {
    let mut w = Map::new();
    w.base();
    let mut sim = Simulation::new(Dimension::Overworld);
    let water = Liquid::source(LiquidKind::Water);
    let pos = [1, 1, 0];
    w.put(pos, "lever");
    let lever = w.get(pos);
    let air = w.registry.air();
    let source = water.id(w.registry).unwrap();
    let lava = Liquid::source(LiquidKind::Lava).id(w.registry).unwrap();
    let place =
        |before, secondary, new| displace_liquid(w.registry, w.blocks, before, secondary, new);
    assert_eq!(place(source, air, lever), [lever, source]);
    assert_eq!(place(lava, air, lever), [lever, air]);
    assert_eq!(place(lever, source, air), [source, air]);
    w.liquid([0, 1, 0], water);
    sim.changed(&mut w, [0, 1, 0]);
    sim.tick(&mut w, 5);
    assert_eq!(w.get(pos), lever);
    assert_eq!(Liquid::at(&mut w, pos), Some(water.flowing(7, false)));
    w.put([0, 1, 0], "air");
    sim.changed(&mut w, [0, 1, 0]);
    sim.tick(&mut w, 10);
    assert_eq!(w.get(pos), lever);
    assert_eq!(Liquid::at(&mut w, pos), Some(water.flowing(5, false)));
}

#[test]
fn tripwire_attachment_release_and_break_pulse() {
    let mut w = Map::new();
    let mut sim = Simulation::new(Dimension::Overworld);
    w.base();
    let west = [0, 1, 0];
    let east = [4, 1, 0];
    w.put([-1, 1, 0], "stone");
    w.put([5, 1, 0], "stone");
    for (p, direction) in [(west, 3), (east, 1)] {
        w.put(p, "tripwire_hook");
        let id = updated_id(&mut w, p, |s| {
            s.properties
                .insert("direction".into(), Value::Int(direction));
            set_flag(s, "attached_bit", false);
            set_flag(s, "powered_bit", false);
        })
        .unwrap();
        w.set(p, id);
    }
    for x in 1..4 {
        let p = [x, 1, 0];
        w.put(p, "trip_wire");
        let id = updated_id(&mut w, p, |s| {
            set_flag(s, "disarmed_bit", false);
            set_flag(s, "powered_bit", false);
        })
        .unwrap();
        w.set(p, id);
        sim.changed(&mut w, p);
    }
    sim.tick(&mut w, 1);
    for x in 0..5 {
        assert_eq!(
            integer(state(&mut w, [x, 1, 0]).unwrap(), "attached_bit"),
            1
        );
    }
    let mid = [2, 1, 0];
    w.occupants = 1;
    assert!(sim.press_tripwire(&mut w, mid));
    sim.tick(&mut w, 2);
    for p in [west, east] {
        assert_eq!(integer(state(&mut w, p).unwrap(), "powered_bit"), 1);
    }
    w.occupants = 0;
    sim.tick(&mut w, 11);
    assert_eq!(integer(state(&mut w, west).unwrap(), "powered_bit"), 0);
    assert!(sim.break_tripwire(&mut w, mid, false));
    sim.tick(&mut w, 12);
    assert_eq!(integer(state(&mut w, east).unwrap(), "powered_bit"), 1);
    sim.tick(&mut w, 21);
    for p in [west, east] {
        assert_eq!(integer(state(&mut w, p).unwrap(), "attached_bit"), 0);
        assert_eq!(integer(state(&mut w, p).unwrap(), "powered_bit"), 0);
    }
}

#[test]
fn nether_portal_frame_and_connected_removal() {
    use crate::world::{Axis, portal};
    let mut w = Map::new();
    let pos = [1, 1, 0];
    for y in 0..=4 {
        for x in 0..=3 {
            if (y == 0 || y == 4) != (x == 0 || x == 3) {
                w.put([x, y, 0], "obsidian");
            }
        }
    }
    assert!(!portal::activate_nether(&mut w, Dimension::End, pos));
    let dim = Dimension::Overworld;
    assert!(portal::activate_nether(&mut w, dim, pos));
    assert!(!portal::activate_nether(&mut w, dim, pos));
    let p = portal::nether_from_pos(&mut w, dim, [2, 3, 0]).unwrap();
    assert!(p.active);
    assert_eq!((p.axis, p.width, p.height), (Axis::X, 2, 3));
    w.put([1, 0, 0], "air");
    assert!(portal::nether_from_pos(&mut w, dim, pos).is_none());
    assert!(portal::deactivate(&mut w, pos));
    assert!(
        p.positions
            .into_iter()
            .all(|p| w.get(p) == w.registry.air())
    );
}

#[test]
fn end_portal_ring_and_platform() {
    use crate::world::portal;
    let mut w = Map::new();
    for (face, toward) in [
        (Face::North, "south"),
        (Face::South, "north"),
        (Face::East, "west"),
        (Face::West, "east"),
    ] {
        let mid = face.side(face.side([1, 2, 3]));
        for pos in [
            mid,
            face.rotate_left().side(mid),
            face.rotate_right().side(mid),
        ] {
            w.put(pos, "end_portal_frame");
            let id = updated_id(&mut w, pos, |s| {
                set_flag(s, "end_portal_eye_bit", true);
                s.properties.insert(
                    "minecraft:cardinal_direction".into(),
                    Value::String(toward.into()),
                );
            })
            .unwrap();
            w.set(pos, id);
        }
    }
    assert!(portal::activate_end(&mut w, [0, 2, 1]));
    assert_eq!(name(&mut w, [2, 2, 4]), "minecraft:end_portal");
    assert!(portal::end_ring_intact(&mut w, [2, 2, 4]));
    w.put([0, 2, 1], "air");
    assert!(!portal::end_ring_intact(&mut w, [2, 2, 4]));
    assert!(portal::deactivate(&mut w, [2, 2, 4]));
    assert_eq!(name(&mut w, [1, 2, 3]), "minecraft:air");
    w.put([100, 49, 0], "stone");
    assert!(portal::generate_end_platform(&mut w));
    assert_eq!(name(&mut w, [100, 49, 0]), "minecraft:air");
    assert_eq!(name(&mut w, [98, 48, 2]), "minecraft:obsidian");
}

#[test]
fn creates_floor_when_no_nether_portal_site_exists() {
    use crate::world::portal;
    use rand::{SeedableRng, rngs::StdRng};
    let mut w = Map::new();
    let dim = Dimension::Nether;
    let mut rng = StdRng::seed_from_u64(4);
    let p = portal::create_nether(&mut w, dim, [0, 0, 0], &mut rng).unwrap();
    assert_eq!(p.spawn, [0, 70, 0]);
    assert_eq!(name(&mut w, [-1, 69, 1]), "minecraft:obsidian");
    assert_eq!(p.positions.len(), 6);
    let found = portal::nether_from_pos(&mut w, dim, p.spawn).unwrap();
    assert!(found.active);
    assert!(p.positions.iter().all(|p| found.positions.contains(p)));
}

#[test]
fn farmland_hydration_and_plant_growth() {
    use rand::{SeedableRng, rngs::StdRng};
    let mut w = Map::new();
    let mut rng = StdRng::seed_from_u64(13);
    let mut sim = Simulation::new(Dimension::Overworld);
    let soil = [0, 1, 0];
    let crop = [0, 2, 0];
    w.put(soil, "farmland");
    w.put(crop, "wheat");
    w.liquid([4, 2, 4], Liquid::source(LiquidKind::Water));
    sim.random_tick(&mut w, soil, &mut rng);
    assert_eq!(
        integer(state(&mut w, soil).unwrap(), "moisturized_amount"),
        7
    );
    for _ in 0..500 {
        sim.random_tick(&mut w, crop, &mut rng);
    }
    assert_eq!(integer(state(&mut w, crop).unwrap(), "growth"), 7);
    w.put([4, 2, 4], "air");
    for _ in 0..8 {
        sim.random_tick(&mut w, soil, &mut rng);
    }
    assert_eq!(
        integer(state(&mut w, soil).unwrap(), "moisturized_amount"),
        0
    );
    w.put(crop, "air");
    sim.random_tick(&mut w, soil, &mut rng);
    assert_eq!(name(&mut w, soil), "minecraft:dirt");
}
