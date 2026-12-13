use super::*;
use crate::{
    block::Blocks,
    registry::Registry,
    storage::actors::Actor,
    world::{
        Biomes, BlockAccess, Chunk, Dimension, Flat, Generator, Liquid, LiquidKind, Simulation,
        TickQueue,
    },
};
use rustytunnel::nbt::{Encoding, Tag};
use std::{
    cell::RefCell,
    sync::{Arc, OnceLock},
};

fn level() -> Level {
    static DATA: OnceLock<(Arc<Registry>, Arc<Blocks>)> = OnceLock::new();
    let (registry, blocks) = DATA.get_or_init(|| {
        let reg = Registry::vanilla().unwrap();
        let blocks = Blocks::vanilla(&reg).unwrap();
        (Arc::new(reg), Arc::new(blocks))
    });
    Level::new(
        Dimension::Overworld,
        registry.clone(),
        blocks.clone(),
        Box::new(NopGenerator),
        None,
    )
}

struct Fill(Cell);
impl Structure for Fill {
    fn dimensions(&self) -> BlockPos {
        [1; 3]
    }
    fn at(&self, _: BlockPos, _: &mut dyn FnMut(BlockPos) -> Result<u32>) -> Result<Cell> {
        Ok(self.0.clone())
    }
}

#[test]
fn authoritative_replacement_and_secondary_layer() -> Result<()> {
    let mut world = level();
    let pos = [1, 10, 2];
    let id = world.registry.block_id("minecraft:chest").unwrap();
    let water = Liquid::source(LiquidKind::Water)
        .id(&world.registry)
        .unwrap();
    world.set_block(pos, id)?;
    world.set_block_entity(pos, Compound::from([("opaque".into(), Value::Int(1))]))?;
    world.build_structure(pos, &Fill(Cell::new(None, Some(water))))?;
    assert_eq!(world.get_secondary(pos), water);
    assert!(world.block_entity(pos)?.unwrap().contains_key("opaque"));
    world.build_structure(pos, &Fill(Cell::default()))?;
    assert_eq!(world.get_secondary(pos), world.registry.air());
    assert_eq!(world.block(pos)?, id);
    assert!(world.block_entity(pos)?.is_some());
    world.build_structure(pos, &Fill(Cell::block(id)))?;
    assert!(world.block_entity(pos)?.is_none());
    assert_eq!(world.take_chunk_changes(), [[0, 0]]);
    assert!(world.take_changes().is_empty());
    Ok(())
}

#[test]
fn callback_observes_prior_cells_and_height_clipping() -> Result<()> {
    struct Sample(u32, RefCell<Vec<BlockPos>>);
    impl Structure for Sample {
        fn dimensions(&self) -> BlockPos {
            [3, 2, 2]
        }
        fn at(
            &self,
            [x, y, z]: BlockPos,
            lookup: &mut dyn FnMut(BlockPos) -> Result<u32>,
        ) -> Result<Cell> {
            self.1.borrow_mut().push([x, y, z]);
            Ok(Cell::block(if x == 0 {
                self.0
            } else {
                lookup([x - 1, y, z])?
            }))
        }
    }
    let mut world = level();
    let stone = world.registry.block_id("minecraft:stone").unwrap();
    let sample = Sample(stone, RefCell::new(vec![]));
    let changed = world.build_structure([-2, -65, 15], &sample)?;
    assert_eq!(changed, [[-1, 0], [-1, 1], [0, 0], [0, 1]]);
    assert_eq!(
        sample.1.into_inner(),
        [
            [0, 1, 0],
            [1, 1, 0],
            [0, 1, 1],
            [1, 1, 1],
            [2, 1, 0],
            [2, 1, 1]
        ]
    );
    assert_eq!(world.block([0, -64, 16])?, stone);
    assert_eq!(world.take_chunk_changes(), changed);
    assert!(
        world
            .build_structure([0, 320, 0], &Fill(Cell::block(stone)))?
            .is_empty()
    );
    Ok(())
}

fn tag(bytes: &[u8]) -> Result<Compound> {
    let Value::Compound(root) = Tag::read(&mut &bytes[..], Encoding::LittleEndian)?.value else {
        panic!()
    };
    Ok(root)
}
fn nbt(root: Compound) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    Tag::new(Value::Compound(root)).write(&mut bytes, Encoding::LittleEndian)?;
    Ok(bytes)
}
fn layers(root: &mut Compound) -> &mut Vec<Value> {
    let Value::Compound(data) = root.get_mut("structure").unwrap() else {
        panic!()
    };
    let Value::List(layers) = data.get_mut("block_indices").unwrap() else {
        panic!()
    };
    layers
}

#[test]
fn structure_formats_and_index_order() -> Result<()> {
    let world = level();
    let reg = &world.registry;
    let stone = reg.block_id("minecraft:stone").unwrap();
    let water = Liquid::source(LiquidKind::Water).id(reg).unwrap();
    let mut structure = McStructure::new([2, 3, 4], reg)?;
    structure.origin = [-1024, -45, 7];
    structure
        .metadata
        .insert("neighbor_aware_block_upgrade_version".into(), Value::Int(5));
    structure.set(
        [1, 1, 2],
        Cell {
            primary: Some(stone),
            ..Cell::keep()
        },
    )?;
    for format in [Format::V1, Format::V2, Format::V2Compressed] {
        structure.format = format;
        let bytes = structure.encode(reg)?;
        assert_eq!(McStructure::decode(&bytes, reg)?, structure);
        let mut root = tag(&bytes)?;
        match format {
            Format::V1 => {
                assert_eq!(layers(&mut root).len(), 2);
                let Value::List(indices) = &layers(&mut root)[0] else {
                    panic!()
                };
                assert_eq!(indices[18], Value::Int(0));
                assert_eq!(indices[17], Value::Int(-1));
            }
            Format::V2 => {
                assert_eq!(layers(&mut root).len(), 1);
                let Value::IntArray(indices) = &layers(&mut root)[0] else {
                    panic!()
                };
                assert_eq!(indices[18], 0);
                assert_eq!(indices[17], -1);
            }
            Format::V2Compressed => {
                assert_eq!(root["compression"], Value::Int(1));
                assert!(matches!(root["structure"], Value::ByteArray(_)));
            }
        }
    }
    structure.set([0, 0, 0], Cell::new(Some(stone), Some(water)))?;
    for format in [Format::V1, Format::V2, Format::V2Compressed] {
        structure.format = format;
        let other = McStructure::decode(&structure.encode(reg)?, reg)?;
        assert_eq!(other.block([0, 0, 0], 1)?, Some(water));
        assert_eq!(other.cell([0, 1, 0])?, Cell::keep());
        assert_eq!(other, structure);
    }
    Ok(())
}

#[test]
fn malformed_structure_and_loader_bounds() -> Result<()> {
    let world = level();
    let reg = &world.registry;
    let mut structure = McStructure::new([1, 1, 1], reg)?;
    structure.format = Format::V2;
    structure.set(
        [0; 3],
        Cell {
            primary: Some(reg.air()),
            ..Cell::keep()
        },
    )?;
    let bytes = structure.encode(reg)?;
    for indices in [vec![], vec![0, 0], vec![-2], vec![1]] {
        let mut root = tag(&bytes)?;
        layers(&mut root)[0] = Value::IntArray(indices);
        assert!(McStructure::decode(&nbt(root)?, reg).is_err());
    }
    assert!(McStructure::decode(&bytes[..bytes.len() - 1], reg).is_err());
    assert!(McStructure::new([i32::MAX; 3], reg).is_err());
    assert!(structure.set([-1, 1, 2], Cell::keep()).is_err());
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(path.join("sample/ruins"))?;
    structure.save(path.join("sample/ruins/test.mcstructure"), reg)?;
    let loader = Loader::new(&path);
    assert_eq!(loader.load("sample:ruins/test", reg)?, structure);
    assert!(loader.load("../sample:ruins/test", reg).is_err());
    assert!(loader.load("sample:../sample/ruins/test", reg).is_err());
    std::fs::remove_dir_all(path)?;
    Ok(())
}

#[test]
fn capture_relocates_entities_and_scheduled_ticks() -> Result<()> {
    let mut world = level();
    let origin = [-1, 67, 1];
    let id = world.registry.block_id("minecraft:chest").unwrap();
    world.set_block(origin, id)?;
    world.set_block_entity(
        origin,
        Compound::from([
            ("pairx".into(), Value::Int(0)),
            ("pairz".into(), Value::Int(1)),
            ("CustomName".into(), Value::String("Treasure".into())),
        ]),
    )?;
    let pos = Value::List(vec![
        Value::Float(-0.5),
        Value::Float(67.),
        Value::Float(1.25),
    ]);
    world.actors_mut([-1, 0])?.push(Actor {
        id: 4,
        data: Compound::from([("UniqueID".into(), Value::Long(4)), ("Pos".into(), pos)]),
    });
    let mut ticks = TickQueue::new(130);
    ticks.after_ticks(origin, id, 10);
    let template = McStructure::capture(&mut world, origin, [2, 1, 1], Some(&ticks))?;
    let bytes = template.encode(&world.registry)?;
    let copy = McStructure::decode(&bytes, &world.registry)?;
    assert_eq!(copy, template);
    world.clock.current_tick = 350;
    let dest = [31, 10, -1];
    assert_eq!(copy.place(&mut world, dest, true)?, [[1, -1], [2, -1]]);
    let data = world.block_entity(dest)?.unwrap();
    assert_eq!(data["x"], Value::Int(31));
    assert_eq!(data["pairx"], Value::Int(32));
    assert_eq!(data["pairz"], Value::Int(-1));
    let actors = world.actors([1, -1])?;
    assert_eq!(actors.len(), 1);
    assert_eq!(actors[0].data["UniqueID"], Value::Long(actors[0].id));
    assert_eq!(
        actors[0].data["Pos"],
        Value::List(vec![
            Value::Float(31.5),
            Value::Float(10.),
            Value::Float(-0.75)
        ])
    );
    let mut sim = Simulation::with_tick(world.dimension, 350);
    world.restore_ticks(&mut sim);
    assert_eq!(
        sim.scheduled().pending(),
        [ScheduledTick {
            pos: dest,
            block: id,
            tick: 360
        }]
    );
    Ok(())
}

#[test]
fn biome_and_generation_helpers() -> Result<()> {
    let mut world = level();
    let biomes = Biomes::vanilla()?;
    let p = [-16, 244, -33];
    assert!(world.set_biome(p, 1)?);
    assert_eq!(world.biome_at(p, &biomes)?.name, "plains");
    let plains = biomes.get(1).unwrap();
    assert_eq!(world.temperature(p, &biomes)?, plains.temperature - 0.3);
    world.set_biome_section(p, [[[12345; 4]; 4]; 4])?;
    assert_eq!(world.biome_at(p, &biomes)?.name, "unknown");
    assert!(!world.set_biome([0, -65, 0], 1)?);
    assert_eq!(world.biome([0, 320, 0])?, 0);
    let reg = &world.registry;
    let stone = reg.block_id("minecraft:stone").unwrap();
    let flat = Flat::from_registry(plains, std::slice::from_ref(reg.state(stone).unwrap()), reg)?;
    let mut placed = McStructure::new([2, 1, 1], reg)?;
    for x in 0..2 {
        placed.set([x, 0, 0], Cell::block(stone))?;
    }
    let mut generator = StructureGenerator::new(LockedGenerator::new(flat));
    generator.add([-1, 65, 0], placed)?;
    assert_eq!(generator.default_spawn(world.dimension), [0, -62, 0]);
    for x in [-1, 0] {
        let mut chunk = Chunk::new(world.dimension, reg.air());
        generator.generate_chunk([x, 0], &mut chunk);
        assert_eq!(chunk.block([x, 65, 0], 0), stone);
        assert_eq!(chunk.block([x, 64, 0], 0), reg.air());
        assert_eq!(chunk.block([x, -64, 0], 0), stone);
    }
    Ok(())
}
