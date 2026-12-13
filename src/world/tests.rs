use super::*;
use anyhow::{Result, bail};
use rand::{SeedableRng, rngs::StdRng};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::{BiomeDefinitionList, Wire},
};
use std::{collections::HashMap, time::Duration};

#[test]
fn dimensions_and_coordinates() -> Result<()> {
    let mut registry = Dimensions::default();
    for (id, dim, range) in [
        (0, Dimension::Overworld, -64..=319),
        (1, Dimension::Nether, 0..=127),
        (2, Dimension::End, 0..=255),
    ] {
        assert_eq!(registry.get(id), Some(dim));
        assert_eq!(dim.height(), range.clone().count());
        assert!(dim.contains_y(*range.end()));
        assert!(!dim.contains_y(*range.start() - 1));
    }
    let custom = Dimension::custom(1000, -128, 511)?;
    registry.register("test", custom)?;
    assert_eq!(registry.get(1000), Some(custom));
    assert!(registry.register("second", custom).is_err());
    assert!(Dimension::custom(999, 0, 15).is_err());
    assert!(Dimension::custom(1001, 1, 15).is_err());
    let pos = block_pos([-0.1, -63.9, -16.01]);
    assert_eq!(pos, [-1, -64, -17]);
    assert_eq!(chunk_pos(pos), [-1, -2]);
    assert_eq!(sub_chunk_pos(pos), [-1, -4, -2]);
    assert_eq!(local_pos(pos), [15, 0, 15]);
    assert_eq!(neighbours(pos, Dimension::Overworld).count(), 5);
    assert_eq!(range_3d(pos, [0, -63, -18]).count(), 8);
    for face in Face::ALL {
        assert_eq!(Face::between(pos, face.side(pos)), Some(face));
        assert_eq!(face.opposite().side(face.side(pos)), pos);
        assert_eq!(face.rotate_left().rotate_right(), face);
    }
    assert_eq!(Face::from_yaw(45.), Face::South);
    assert_eq!(Face::from_yaw(-45.), Face::East);
    Ok(())
}

#[test]
fn palette_resize_padding_and_compaction() {
    let mut p = PalettedStorage::uniform(0);
    let pos = |i: i32| [i >> 8, i & 15, (i >> 4) & 15];
    for (count, bits, words) in [
        (1, 0, 0),
        (2, 1, 128),
        (3, 2, 256),
        (5, 3, 410),
        (9, 4, 512),
        (17, 5, 683),
        (33, 6, 820),
        (65, 8, 1024),
        (257, 16, 2048),
    ] {
        for i in 1..count {
            p.set(pos(i), i as u32);
        }
        assert_eq!(p.bits(), bits);
        assert_eq!(p.words().len(), words);
        for i in 0..count {
            assert_eq!(p.at(pos(i)), i as u32);
        }
    }
    for i in 1..257 {
        p.set(pos(i), if i == 10 { 4 } else { 0 });
    }
    p.compact();
    assert_eq!(p.bits(), 1);
    assert_eq!(p.palette(), [0, 4]);
    p.set(pos(10), 0);
    p.compact_for_runtime_cache();
    assert_eq!(p, PalettedStorage::uniform(0));
}

#[test]
fn network_and_disk_round_trip() -> Result<()> {
    let dim = Dimension::Overworld;
    let air = 11;
    let mut c = Chunk::new(dim, air);
    assert_eq!(c.highest_filled_sub_chunk(), 0);
    assert_eq!(c.encode_sub_chunk(0), Some(vec![9, 0, 252]));
    assert_eq!(c.encode_biomes(), [1, 0].repeat(24));
    assert!(!c.set_block([0, 320, 0], 0, 0));
    c.set_block([-3, 319, -1], 1, 31);
    c.set_block([0, -64, 0], 0, 22);
    c.set_block([0, 37, 0], 0, 8);
    c.set_biome_section(0, [[[14; 4]; 4]; 4]);
    c.set_biome([0, -64, 0], 1);
    assert_eq!(c.highest_filled_sub_chunk(), 24);
    assert_eq!(c.highest_block(0, 0), 37);
    assert_eq!(c.block([13, 319, 15], 1), 31);
    let network = c.encode_network();
    assert_eq!(Chunk::decode_network(dim, air, &network)?, c);
    let payload = network.network_payload();
    let mut input = payload.as_slice();
    assert_eq!(Chunk::decode_network_payload(dim, air, &mut input, 24)?, c);
    assert_eq!(input, [0]);
    let disk = c.encode_disk(|id| {
        Ok(Compound::from([
            ("name".into(), Value::String(id.to_string())),
            ("states".into(), Value::Compound(Compound::new())),
        ]))
    })?;
    let restored = Chunk::decode_disk(dim, air, &disk, |state| {
        assert_eq!(state["version"], Value::Int(CURRENT_BLOCK_VERSION));
        match &state["name"] {
            Value::String(name) => Ok(name.parse()?),
            _ => bail!("missing name"),
        }
    })?;
    assert_eq!(restored, c);
    Ok(())
}

#[test]
fn invalid_subchunks_and_palette_reuse() -> Result<()> {
    let dim = Dimension::Nether;
    let mut c = Chunk::new(dim, 0);
    for y in [0, 16] {
        c.set_biome_section(y, [[[1; 4]; 4]; 4]);
        c.set_biome([0, y, 0], 2);
    }
    let mut data = c.encode_network();
    assert_eq!(data.biomes[516], 255);
    let mut copy = Chunk::decode_network(dim, 0, &data)?;
    copy.set_biome([0, 0, 0], 3);
    assert_eq!(copy.biome([0, 16, 0]), 2);
    for raw in [
        vec![],
        vec![9, 0, 8],
        vec![9, 1, 0, 255],
        vec![8, 1, 15],
        vec![1, 1, 128, 128, 128, 128, 128],
    ] {
        data.sub_chunks[0] = raw;
        assert!(Chunk::decode_network(dim, 0, &data).is_err());
    }
    let mut invalid = vec![1, 3];
    invalid.extend([255; 512]);
    invalid.extend([2, 0]);
    data.sub_chunks[0] = invalid;
    assert!(Chunk::decode_network(dim, 0, &data).is_err());
    data.sub_chunks[0] = vec![1, 1, 18];
    assert_eq!(Chunk::decode_network(dim, 0, &data)?.block([0, 0, 0], 0), 9);
    data.biomes = vec![255];
    assert!(Chunk::decode_network(dim, 0, &data).is_err());
    Ok(())
}

#[test]
fn flat_layer_order_and_biomes() {
    let flat = Flat::new(1, vec![3, 2, 2, 1]);
    let dim = Dimension::Overworld;
    let chunk = flat.generate(dim, 0);
    assert_eq!(flat.default_spawn(dim), [0, -59, 0]);
    assert_eq!(chunk.block([0, -64, 0], 0), 1);
    assert_eq!(chunk.block([0, -61, 0], 0), 3);
    assert_eq!(chunk.block([0, -60, 0], 0), 0);
    assert_eq!(chunk.biome([15, 255, 15]), 1);
    assert_eq!(chunk.biome([15, 256, 15]), 0);
}

#[test]
fn biome_definition_round_trip() -> Result<()> {
    let mut biomes = Biomes::vanilla()?;
    assert_eq!(biomes.iter().len(), 90);
    let plains = biomes.by_name("plains").unwrap().clone();
    assert_eq!(plains.id, 1);
    biomes.register(Biome {
        name: "cricket:plains".into(),
        id: 1000,
        ..plains
    })?;
    let packet = biomes.definitions();
    let bytes = packet.encode()?;
    assert_eq!(BiomeDefinitionList::decode(&bytes)?, packet);
    assert_eq!(packet.biome_definitions.last().unwrap().biome_id, 1000);
    assert_eq!(
        packet.biome_definitions[1].map_water_colour,
        i32::from_be_bytes([0xa5, 0x44, 0xaf, 0xf5])
    );
    Ok(())
}

#[test]
fn light_spreads_across_chunk_edges_and_is_removed() {
    let lookup = |id| match id {
        1 => Light::OPAQUE,
        2 => Light {
            filter: 0,
            emission: 15,
        },
        _ => Light::AIR,
    };
    let mut chunks = HashMap::from([
        ([-1, 0], Chunk::new(Dimension::Nether, 0)),
        ([0, 0], Chunk::new(Dimension::Nether, 0)),
    ]);
    let left = chunks.get_mut(&[-1, 0]).unwrap();
    left.set_block([-1, 1, 7], 0, 2);
    left.set_block([-2, 1, 7], 0, 1);
    relight_region(&mut chunks, lookup);
    assert_eq!(chunks[&[0, 0]].block_light([0, 1, 7]), 14);
    assert_eq!(chunks[&[-1, 0]].block_light([-2, 1, 7]), 0);
    assert_eq!(chunks[&[-1, 0]].sky_light([-2, 0, 7]), 14);
    chunks
        .get_mut(&[-1, 0])
        .unwrap()
        .set_block([-1, 1, 7], 0, 0);
    relight_region(&mut chunks, lookup);
    assert_eq!(chunks[&[0, 0]].block_light([0, 1, 7]), 0);
}

#[test]
fn clock_freeze_sleep_and_precipitation() {
    let mut rng = StdRng::seed_from_u64(42);
    let mut clock = Clock {
        weather: Weather::clear(&mut rng),
        ..Clock::default()
    };
    assert!(clock.advance(0, false, &mut rng));
    assert!(!clock.advance(0, false, &mut rng));
    assert!(clock.advance(0, true, &mut rng));
    let dim = Dimension::Overworld;
    assert!(!clock.can_sleep(dim));
    clock.weather.start_thundering(Duration::from_secs(10));
    let b = Biome {
        temperature: 0.3,
        rainfall: 0.4,
        ..Biome::unknown(9)
    };
    assert_eq!(
        clock.weather.precipitation_at(dim, &b, 64, 30),
        Precipitation::Thunder
    );
    assert_eq!(
        clock.weather.precipitation_at(dim, &b, 190, 30),
        Precipitation::Snow
    );
    assert_eq!(
        clock.weather.precipitation_at(dim, &b, 64, 65),
        Precipitation::None
    );
    assert!(!clock.skip_night(dim, 1, 1, &mut rng));
    assert!(clock.skip_night(dim, 2, 0, &mut rng));
    assert_eq!(clock.time, TICKS_PER_DAY);
    assert!(!clock.weather.raining);
}

#[test]
fn schedule_retarget_unload_and_restore() {
    let mut ticks = TickQueue::new(5);
    let pos = [-1, 7, 0];
    assert!(ticks.schedule(pos, 3, Duration::ZERO));
    assert!(ticks.after_ticks(pos, 3, 10));
    assert!(!ticks.after_ticks(pos, 3, 4));
    ticks.retarget(pos, 3, 9);
    let saved = ticks.remove_chunk([-1, 0]);
    assert_eq!(saved.len(), 2);
    assert!(ticks.pending().is_empty());
    ticks.restore(saved);
    let mut processed = vec![];
    ticks.tick(
        6,
        |_, layer| if layer == 1 { 9 } else { 0 },
        |_, t| processed.push(t.tick),
    );
    ticks.tick(15, |_, _| 3, |_, t| processed.push(t.tick));
    assert_eq!(processed, [6]);
    assert!(ticks.pending().is_empty());
}

#[test]
fn incremental_lighting_matches_full_after_edits() {
    let lookup = |id| match id {
        1 => Light::OPAQUE,
        2 => Light {
            filter: 0,
            emission: 15,
        },
        3 => Light {
            filter: 0,
            emission: 6,
        },
        _ => Light::AIR,
    };
    let mut chunks = HashMap::from([
        ([-1, 0], Chunk::new(Dimension::Overworld, 0)),
        ([0, 0], Chunk::new(Dimension::Overworld, 0)),
    ]);
    relight_region(&mut chunks, lookup);
    for (pos, id) in [
        ([-1, -58, 7], 3),
        ([0, -58, 7], 2),
        ([0, -55, 7], 1),
        ([0, -58, 7], 0),
        ([0, -55, 7], 0),
        ([-1, -58, 7], 0),
    ] {
        chunks
            .get_mut(&chunk_pos(pos))
            .unwrap()
            .set_block(pos, 0, id);
        relight_at(&mut chunks, pos, lookup);
        let mut other = chunks.clone();
        relight_region(&mut other, lookup);
        for p in range_3d([-16, -64, 0], [15, -40, 15]) {
            let (a, b) = (&chunks[&chunk_pos(p)], &other[&chunk_pos(p)]);
            assert_eq!(
                a.sky_light(p),
                b.sky_light(p),
                "sky at {p:?} after {pos:?} = {id}"
            );
            assert_eq!(
                a.block_light(p),
                b.block_light(p),
                "block at {p:?} after {pos:?} = {id}"
            );
        }
    }
}

#[test]
fn random_tick_range_and_sampling() {
    let mut rng = StdRng::seed_from_u64(47);
    let mut ticks = RandomTicks::default();
    let origin = [-2, 5];
    assert!(in_simulation_range(origin, &[[1, 1]], 5));
    assert!(!in_simulation_range(origin, &[[1, 1]], 4));
    assert!(!in_simulation_range(origin, &[origin], 0));
    let chunk = Flat::new(1, vec![2; 32]).generate(Dimension::Overworld, 0);
    assert!(
        ticks
            .sample(&mut rng, &chunk, origin, 3, |id| id == 1)
            .is_empty()
    );
    let samples = ticks.sample(&mut rng, &chunk, origin, 3, |id| id == 2);
    assert_eq!(samples.len(), 6);
    for (i, pos) in samples.into_iter().enumerate() {
        assert_eq!(chunk_pos(pos), origin);
        assert_eq!(pos[1] >> 4, -4 + (i as i32 % 2));
    }
}

#[test]
fn block_search_clips_horizontal_bounds_and_ignores_secondary() {
    let mut chunks = HashMap::from([
        ([-1, 0], Chunk::new(Dimension::Overworld, 0)),
        ([0, 0], Chunk::new(Dimension::Overworld, 0)),
    ]);
    for p in [[-3, 0, 0], [-2, 300, 0], [0, -64, 1], [2, 0, 0], [1, 0, 2]] {
        chunks.get_mut(&chunk_pos(p)).unwrap().set_block(p, 0, 1);
    }
    chunks.get_mut(&[0, 0]).unwrap().set_block([1, 3, 0], 1, 1);
    assert_eq!(
        blocks_within(&chunks, [0, 4, 0], 2, &[1]).collect::<Vec<_>>(),
        [[-2, 300, 0], [0, -64, 1]]
    );
    assert!(blocks_within(&chunks, [0, 4, 0], 0, &[1]).next().is_none());
}
