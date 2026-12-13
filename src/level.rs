use crate::{
    block::Blocks,
    registry::Registry,
    storage::{WorldDb, actors::Actor},
    world::{
        BlockAccess, BlockPos, Chunk, ChunkPos, Clock, Dimension, Flat, Generator, Light,
        RandomTicks, ScheduledTick, Simulation, block_pos, chunk_pos, in_simulation_range,
    },
};
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::{Compound, Encoding, Tag, Value},
    protocol::{LevelChunk, SubChunk, SubChunkEntry, SubChunkRequest, UpdateBlock},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

struct Column {
    chunk: Chunk,
    entities: Vec<Compound>,
    actors: Vec<Actor>,
    actors_dirty: bool,
    saved_ticks: bool,
    dirty: bool,
    used: i64,
}

pub struct Level {
    pub dimension: Dimension,
    pub spawn: BlockPos,
    pub clock: Clock,
    pub registry: Arc<Registry>,
    pub blocks: Arc<Blocks>,
    pub relight_changes: bool,
    pub random_tick_speed: i32,
    pub tick_range: u32,
    pending_ticks: Vec<ScheduledTick>,
    occupants: Vec<[f64; 3]>,
    generator: Box<dyn Generator>,
    storage: Option<Arc<WorldDb>>,
    columns: HashMap<ChunkPos, Column>,
    changes: Vec<UpdateBlock>,
    changed_columns: BTreeSet<ChunkPos>,
}

pub fn flat(dim: Dimension, reg: &Registry) -> Result<Flat> {
    let (biome, top, soil) = match dim {
        Dimension::Nether => (8, "netherrack", "netherrack"),
        Dimension::End => (9, "end_stone", "end_stone"),
        _ => (1, "grass_block", "dirt"),
    };
    let layers = [top, soil, soil, "bedrock"]
        .into_iter()
        .map(|name| {
            reg.block_id(&format!("minecraft:{name}"))
                .or_else(|| {
                    if name == "grass_block" {
                        reg.block_id("minecraft:grass")
                    } else {
                        None
                    }
                })
                .with_context(|| format!("missing block {name}"))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Flat::new(biome, layers))
}
impl Level {
    pub fn new(
        dimension: Dimension,
        registry: Arc<Registry>,
        blocks: Arc<Blocks>,
        generator: Box<dyn Generator>,
        storage: Option<Arc<WorldDb>>,
    ) -> Self {
        Self {
            dimension,
            spawn: generator.default_spawn(dimension),
            clock: Clock::default(),
            registry,
            blocks,
            relight_changes: false,
            random_tick_speed: 3,
            tick_range: 6,
            pending_ticks: vec![],
            occupants: vec![],
            generator,
            storage,
            columns: HashMap::new(),
            changes: vec![],
            changed_columns: BTreeSet::new(),
        }
    }
    pub fn chunk(&mut self, pos: ChunkPos) -> Result<&Chunk> {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.columns.entry(pos) {
            let existing = self
                .storage
                .as_ref()
                .map(|db| db.load(pos, self.dimension, &self.registry))
                .transpose()?
                .flatten();
            let mut chunk = if let Some(saved) = existing {
                saved
            } else {
                let mut c = Chunk::new(self.dimension, self.registry.air());
                self.generator.generate_chunk(pos, &mut c);
                c
            };
            let (entities, actors, ticks) = if let Some(db) = &self.storage {
                (
                    db.block_entities(pos, self.dimension)?,
                    db.actors(pos, self.dimension)?,
                    db.scheduled_ticks(
                        pos,
                        self.dimension,
                        self.clock.current_tick,
                        &self.registry,
                    )?,
                )
            } else {
                Default::default()
            };
            let saved_ticks = !ticks.is_empty();
            self.pending_ticks.extend(ticks);
            chunk.relight(|id| light(&self.blocks, id));
            entry.insert(Column {
                chunk,
                entities,
                actors,
                actors_dirty: false,
                saved_ticks,
                dirty: false,
                used: self.clock.current_tick,
            });
            let blocks = self.blocks.clone();
            crate::world::spread_light(self, pos, |id| light(&blocks, id));
        }
        let col = self.columns.get_mut(&pos).context("missing column")?;
        col.used = self.clock.current_tick;
        Ok(&col.chunk)
    }
    pub fn loaded(&self) -> usize {
        self.columns.len()
    }
    pub fn block(&mut self, pos: BlockPos) -> Result<u32> {
        Ok(self.chunk(chunk_pos(pos))?.block(pos, 0))
    }
    pub fn set_block(&mut self, pos: BlockPos, id: u32) -> Result<bool> {
        ensure!(self.dimension.contains_y(pos[1]), "outside dimension");
        ensure!(self.registry.state(id).is_some(), "unknown block");
        let cp = chunk_pos(pos);
        self.chunk(cp)?;
        let col = self.columns.get_mut(&cp).context("missing column")?;
        let old = col.chunk.block(pos, 0);
        let secondary = col.chunk.block(pos, 1);
        let [id, fluid] =
            crate::world::displace_liquid(&self.registry, &self.blocks, old, secondary, id);
        if secondary != fluid {
            col.chunk.set_block(pos, 1, fluid);
            col.dirty = true;
            self.changes.push(UpdateBlock {
                position: pos,
                new_block_runtime_id: fluid,
                flags: 3,
                layer: 1,
            });
        }
        let changed = col.chunk.set_block(pos, 0, id);
        if changed {
            col.dirty = true;
            col.entities.retain(|e| entity_pos(e) != Some(pos));
            self.changes.push(UpdateBlock {
                position: pos,
                new_block_runtime_id: id,
                flags: 3,
                layer: 0,
            });
        }
        if self.relight_changes
            && (light(&self.blocks, old) != light(&self.blocks, id)
                || light(&self.blocks, secondary) != light(&self.blocks, fluid))
        {
            let blocks = self.blocks.clone();
            crate::world::relight_at(self, pos, |id| light(&blocks, id));
        }
        Ok(changed || secondary != fluid)
    }
    pub fn block_entity_positions(&self) -> Vec<BlockPos> {
        self.columns
            .values()
            .flat_map(|column| column.entities.iter().filter_map(entity_pos))
            .collect()
    }
    pub fn block_entity(&mut self, pos: BlockPos) -> Result<Option<&Compound>> {
        let cp = chunk_pos(pos);
        self.chunk(cp)?;
        Ok(self.columns[&cp]
            .entities
            .iter()
            .find(|e| entity_pos(e) == Some(pos)))
    }
    pub fn actors(&mut self, pos: ChunkPos) -> Result<&[Actor]> {
        self.chunk(pos)?;
        Ok(&self.columns[&pos].actors)
    }
    pub fn actors_mut(&mut self, pos: ChunkPos) -> Result<&mut Vec<Actor>> {
        self.chunk(pos)?;
        let col = self.columns.get_mut(&pos).context("missing column")?;
        col.actors_dirty = true;
        Ok(&mut col.actors)
    }
    pub fn set_block_entity(&mut self, pos: BlockPos, mut data: Compound) -> Result<()> {
        ensure!(self.dimension.contains_y(pos[1]), "outside dimension");
        let cp = chunk_pos(pos);
        self.chunk(cp)?;
        let col = self.columns.get_mut(&cp).context("missing column")?;
        for (key, n) in ["x", "y", "z"].into_iter().zip(pos) {
            data.insert(key.into(), Value::Int(n));
        }
        col.entities.retain(|e| entity_pos(e) != Some(pos));
        col.entities.push(data);
        col.dirty = true;
        Ok(())
    }
    pub(crate) fn structure_column(
        &mut self,
        pos: ChunkPos,
    ) -> Result<(Chunk, BTreeMap<BlockPos, Compound>)> {
        self.chunk(pos)?;
        let col = &self.columns[&pos];
        let data = col
            .entities
            .iter()
            .filter_map(|e| entity_pos(e).map(|p| (p, e.clone())))
            .collect();
        Ok((col.chunk.clone(), data))
    }
    pub(crate) fn replace_structure_column(
        &mut self,
        pos: ChunkPos,
        mut chunk: Chunk,
        entities: BTreeMap<BlockPos, Compound>,
        ticks: Vec<ScheduledTick>,
    ) -> Result<()> {
        let col = self
            .columns
            .get_mut(&pos)
            .context("missing structure column")?;
        if self.relight_changes {
            chunk.relight(|id| light(&self.blocks, id));
        }
        col.chunk = chunk;
        col.entities.retain(|e| entity_pos(e).is_none());
        col.entities.extend(entities.into_values());
        col.dirty = true;
        self.pending_ticks.extend(ticks);
        self.changed_columns.insert(pos);
        if self.relight_changes {
            let blocks = self.blocks.clone();
            crate::world::spread_light(self, pos, |id| light(&blocks, id));
        }
        Ok(())
    }
    pub fn take_chunk_changes(&mut self) -> Vec<ChunkPos> {
        let dirty = std::mem::take(&mut self.changed_columns);
        if !dirty.is_empty() {
            self.changes
                .retain(|change| !dirty.contains(&chunk_pos(change.position)));
        }
        dirty
            .into_iter()
            .filter(|p| self.columns.contains_key(p))
            .collect()
    }
    pub fn biome(&mut self, pos: BlockPos) -> Result<u32> {
        if !self.dimension.contains_y(pos[1]) {
            return Ok(0);
        }
        Ok(self.chunk(chunk_pos(pos))?.biome(pos))
    }
    pub fn set_biome(&mut self, pos: BlockPos, id: u32) -> Result<bool> {
        if !self.dimension.contains_y(pos[1]) {
            return Ok(false);
        }
        let cp = chunk_pos(pos);
        self.chunk(cp)?;
        let col = self.columns.get_mut(&cp).context("missing column")?;
        let changed = col.chunk.set_biome(pos, id);
        if changed {
            col.dirty = true;
            self.changed_columns.insert(cp);
        }
        Ok(changed)
    }
    pub fn set_biome_section(&mut self, pos: BlockPos, biomes: [[[u32; 4]; 4]; 4]) -> Result<bool> {
        if !self.dimension.contains_y(pos[1]) {
            return Ok(false);
        }
        let cp = chunk_pos(pos);
        self.chunk(cp)?;
        let col = self.columns.get_mut(&cp).context("missing column")?;
        let changed = col.chunk.set_biome_section(pos[1], biomes);
        if changed {
            col.dirty = true;
            self.changed_columns.insert(cp);
        }
        Ok(changed)
    }
    pub fn take_changes(&mut self) -> Vec<UpdateBlock> {
        std::mem::take(&mut self.changes)
    }
    pub fn save(&mut self) -> Result<()> {
        let Some(db) = &self.storage else {
            return Ok(());
        };
        for (&pos, col) in &mut self.columns {
            if col.actors_dirty {
                db.save_actors(pos, self.dimension, &col.actors)?;
                col.actors_dirty = false;
            }
            if col.dirty {
                db.save(pos, self.dimension, &col.chunk, &self.registry)?;
                db.save_block_entities(pos, self.dimension, &col.entities)?;
                col.dirty = false;
            }
        }
        Ok(())
    }
    pub fn restore_ticks(&mut self, simulation: &mut Simulation) {
        if !self.pending_ticks.is_empty() {
            simulation.scheduled().restore(self.pending_ticks.drain(..));
        }
    }
    pub fn save_with_simulation(&mut self, simulation: &mut Simulation) -> Result<()> {
        self.restore_ticks(simulation);
        self.save()?;
        let Some(db) = &self.storage else {
            return Ok(());
        };
        let mut by_chunk: HashMap<ChunkPos, Vec<ScheduledTick>> = HashMap::new();
        let queue = simulation.scheduled();
        for &scheduled in queue.pending() {
            by_chunk
                .entry(chunk_pos(scheduled.pos))
                .or_default()
                .push(scheduled);
        }
        for (&pos, col) in &mut self.columns {
            let updates = by_chunk.remove(&pos).unwrap_or_default();
            if col.saved_ticks || !updates.is_empty() {
                db.save_scheduled_ticks(
                    pos,
                    self.dimension,
                    self.clock.current_tick,
                    &updates,
                    &self.registry,
                )?;
                col.saved_ticks = !updates.is_empty();
            }
        }
        Ok(())
    }
    pub fn unload_unused(&mut self, active: &HashSet<ChunkPos>, age: i64) -> Result<()> {
        self.save()?;
        self.evict(active, age, None);
        Ok(())
    }
    pub fn unload_with_simulation(
        &mut self,
        active: &HashSet<ChunkPos>,
        age: i64,
        simulation: &mut Simulation,
    ) -> Result<()> {
        self.save_with_simulation(simulation)?;
        self.evict(active, age, Some(simulation));
        Ok(())
    }
    fn evict(
        &mut self,
        active: &HashSet<ChunkPos>,
        age: i64,
        mut simulation: Option<&mut Simulation>,
    ) {
        self.columns.retain(|&p, c| {
            if active.contains(&p)
                || self.clock.current_tick.saturating_sub(c.used) < age
                || (self.storage.is_none() && (c.dirty || c.actors_dirty))
            {
                return true;
            }
            if let Some(sim) = simulation.as_deref_mut() {
                if self.storage.is_none() && sim.scheduled().from_chunk(p).next().is_some() {
                    return true;
                }
                sim.remove_chunk(p);
            }
            false
        });
        self.pending_ticks
            .retain(|t| self.columns.contains_key(&chunk_pos(t.pos)));
    }
    pub fn tick_simulation(
        &mut self,
        simulation: &mut Simulation,
        players: &[[f64; 3]],
        rng: &mut impl rand::Rng,
    ) {
        self.restore_ticks(simulation);
        self.occupants.clear();
        self.occupants.extend_from_slice(players);
        let mut contacts = HashSet::new();
        let mut loaders = Vec::with_capacity(players.len());
        for &position in players {
            loaders.push(chunk_pos(block_pos(position)));
            for dx in [-0.3, 0.3] {
                for dz in [-0.3, 0.3] {
                    let [x, y, z] = position;
                    let mut p = block_pos([x + dx, y, z + dz]);
                    contacts.insert(p);
                    p[1] = p[1].saturating_add(1);
                    contacts.insert(p);
                }
            }
        }
        for pos in contacts {
            let id = self.get(pos);
            if let Some(s) = self.registry.state(id) {
                if s.name.ends_with("_pressure_plate")
                    && matches!(s.properties.get("redstone_signal"), Some(Value::Int(0)))
                {
                    simulation.press_plate(self, pos);
                } else if s.name == "minecraft:trip_wire"
                    && !matches!(
                        s.properties.get("powered_bit"),
                        Some(Value::Byte(1) | Value::Bool(true))
                    )
                {
                    simulation.press_tripwire(self, pos);
                }
            }
        }
        simulation.tick(self, self.clock.current_tick);
        if self.random_tick_speed < 0 || self.tick_range == 0 || loaders.is_empty() {
            return;
        }
        let speed = if self.random_tick_speed == 0 {
            3
        } else {
            self.random_tick_speed as u32
        };
        let mut random = RandomTicks::default();
        let mut selected = Vec::new();
        for (&pos, col) in &self.columns {
            if in_simulation_range(pos, &loaders, self.tick_range) {
                selected.extend(random.sample(rng, &col.chunk, pos, speed, |id| {
                    self.blocks.get(id).is_some_and(|p| p.random_tick)
                }));
            }
        }
        for p in selected {
            simulation.random_tick(self, p, rng);
        }
    }
    fn count_occupants(&self, [x, y, z]: BlockPos, inset: f64, min: f64, max: f64) -> usize {
        self.occupants
            .iter()
            .filter(|&&[px, py, pz]| {
                let dx = (px - f64::from(x) - 0.5).abs();
                let dz = (pz - f64::from(z) - 0.5).abs();
                let dy = py - f64::from(y);
                dx < 0.8 - inset && dz < 0.8 - inset && dy + 1.8 > min && dy < max
            })
            .count()
    }
    pub fn packet(&mut self, position: ChunkPos) -> Result<LevelChunk> {
        let data = self.chunk(position)?.encode_network();
        let mut raw_payload = data.network_payload();
        for entity in &self.columns[&position].entities {
            Tag::new(Value::Compound(entity.clone()))
                .write(&mut raw_payload, Encoding::NetworkLittleEndian)?;
        }
        Ok(LevelChunk {
            position,
            dimension: self.dimension.id(),
            sub_chunk_count: data.sub_chunks.len() as u32,
            raw_payload,
            ..Default::default()
        })
    }
    pub fn sub_chunks(&self, request: &SubChunkRequest) -> Result<SubChunk> {
        ensure!(request.offsets.len() <= 256, "too many subchunks");
        let mut result = SubChunk {
            dimension: request.dimension,
            position: request.position,
            ..Default::default()
        };
        for &offset in &request.offsets {
            let [x, y, z] =
                std::array::from_fn(|i| request.position[i].saturating_add(i32::from(offset[i])));
            let mut entry = SubChunkEntry {
                offset,
                ..Default::default()
            };
            if request.dimension != self.dimension.id() {
                entry.result = 3
            } else if !(self.dimension.min_y() >> 4..=self.dimension.max_y() >> 4).contains(&y) {
                entry.result = 5
            } else if let Some(col) = self.columns.get(&[x, z]) {
                let index = (y - (self.dimension.min_y() >> 4)) as usize;
                let mut payload = col
                    .chunk
                    .encode_sub_chunk(index)
                    .context("invalid subchunk")?;
                for e in &col.entities {
                    if entity_pos(e).is_some_and(|p| p[1] >> 4 == y) {
                        Tag::new(Value::Compound(e.clone()))
                            .write(&mut payload, Encoding::NetworkLittleEndian)?;
                    }
                }
                entry.result = 1;
                entry.raw_payload = Some(payload);
            } else {
                entry.result = 2
            }
            result.sub_chunk_entries.push(entry);
        }
        Ok(result)
    }
}
fn light(blocks: &Blocks, id: u32) -> Light {
    blocks.get(id).map_or(
        Light {
            filter: 15,
            emission: 0,
        },
        |p| Light {
            filter: p.filter,
            emission: p.emission,
        },
    )
}
fn entity_pos(entity: &Compound) -> Option<BlockPos> {
    let int = |key: &str| match entity.get(key) {
        Some(Value::Int(n)) => Some(*n),
        _ => None,
    };
    Some([int("x")?, int("y")?, int("z")?])
}

impl crate::world::BlockAccess for Level {
    fn get(&mut self, pos: BlockPos) -> u32 {
        self.columns
            .get(&chunk_pos(pos))
            .map_or(self.registry.air(), |c| c.chunk.block(pos, 0))
    }
    fn set(&mut self, pos: BlockPos, id: u32) {
        if self.columns.contains_key(&chunk_pos(pos)) && self.dimension.contains_y(pos[1]) {
            let _ = self.set_block(pos, id);
        }
    }
    fn get_secondary(&mut self, pos: BlockPos) -> u32 {
        self.columns
            .get(&chunk_pos(pos))
            .map_or(self.registry.air(), |c| c.chunk.block(pos, 1))
    }
    fn set_secondary(&mut self, pos: BlockPos, id: u32) {
        if let Some(col) = self.columns.get_mut(&chunk_pos(pos))
            && col.chunk.set_block(pos, 1, id)
        {
            col.dirty = true;
            self.changes.push(UpdateBlock {
                position: pos,
                new_block_runtime_id: id,
                flags: 3,
                layer: 1,
            });
            if self.relight_changes {
                let blocks = self.blocks.clone();
                crate::world::relight_at(self, pos, |id| light(&blocks, id));
            }
        }
    }
    fn plate_occupants(&mut self, pos: BlockPos, _living_only: bool) -> usize {
        self.count_occupants(pos, 0.0625, 0., 0.25)
    }
    fn tripwire_occupied(&mut self, pos: BlockPos, min: f64, max: f64) -> bool {
        self.count_occupants(pos, 0., min, max) > 0
    }
    fn light(&self, pos: BlockPos) -> u8 {
        self.columns
            .get(&chunk_pos(pos))
            .map_or(0, |col| col.chunk.light(pos))
    }
    fn block_light(&self, pos: BlockPos) -> u8 {
        self.columns
            .get(&chunk_pos(pos))
            .map_or(0, |col| col.chunk.block_light(pos))
    }
    fn registry(&self) -> &Registry {
        &self.registry
    }
    fn blocks(&self) -> &Blocks {
        &self.blocks
    }
}

impl crate::world::LightRegion for Level {
    fn get_chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.columns.get(&pos).map(|c| &c.chunk)
    }
    fn get_chunk_mut(&mut self, pos: ChunkPos) -> Option<&mut Chunk> {
        self.columns.get_mut(&pos).map(|c| &mut c.chunk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Liquid, LiquidKind};
    use rand::{SeedableRng, rngs::StdRng};
    use std::sync::OnceLock;

    fn vanilla() -> (Arc<Registry>, Arc<Blocks>) {
        static DATA: OnceLock<(Arc<Registry>, Arc<Blocks>)> = OnceLock::new();
        DATA.get_or_init(|| {
            let registry = Registry::vanilla().unwrap();
            let blocks = Blocks::vanilla(&registry).unwrap();
            (Arc::new(registry), Arc::new(blocks))
        })
        .clone()
    }

    #[test]
    fn reload_rebases_pending_liquids_and_preserves_entities() -> Result<()> {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        {
            let (reg, blocks) = vanilla();
            let dim = Dimension::Overworld;
            let db = Arc::new(WorldDb::open(&path)?);
            let mut level = Level::new(
                dim,
                reg.clone(),
                blocks,
                Box::new(flat(dim, &reg)?),
                Some(db.clone()),
            );
            level.clock.current_tick = 100;
            let mut sim = Simulation::with_tick(dim, 100);
            let mut rng = StdRng::seed_from_u64(40);
            let pos = [-12, -56, 21];
            let cp = chunk_pos(pos);
            let water = Liquid::source(LiquidKind::Water);
            level.set_block(pos, water.id(&reg).unwrap())?;
            sim.changed(&mut level, pos);
            let chest = [-10, -55, 20];
            level.set_block(chest, reg.block_id("minecraft:chest").unwrap())?;
            level.set_block_entity(
                chest,
                Compound::from([("id".into(), Value::String("Chest".into()))]),
            )?;
            level.actors_mut(cp)?.push(Actor {
                id: -72,
                data: Compound::new(),
            });
            level.unload_with_simulation(&HashSet::new(), 0, &mut sim)?;
            assert_eq!(level.loaded(), 0);
            assert!(sim.scheduled().pending().is_empty());
            level.clock.current_tick = 900;
            assert_eq!(
                level.block_entity(chest)?.unwrap()["id"],
                Value::String("Chest".into())
            );
            assert_eq!(level.block_entity_positions(), [chest]);
            assert_eq!(level.actors(cp)?[0].id, -72);
            level.tick_simulation(&mut sim, &[], &mut rng);
            assert_eq!(sim.scheduled().pending().len(), 1);
            assert_eq!(sim.scheduled().pending()[0].tick, 905);
            level.clock.current_tick = 905;
            level.tick_simulation(&mut sim, &[], &mut rng);
            assert_eq!(
                Liquid::at(&mut level, [-12, -57, 21]),
                Some(water.flowing(8, true))
            );
            level.set_block(chest, reg.air())?;
            assert!(level.block_entity(chest)?.is_none());
            sim.remove_chunk(cp);
            level.save_with_simulation(&mut sim)?;
            assert!(db.scheduled_ticks(cp, dim, 905, &reg)?.is_empty());
        }
        std::fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn lighting_is_initialized_before_optional_live_updates() -> Result<()> {
        let (reg, blocks) = vanilla();
        let dim = Dimension::Overworld;
        let mut level = Level::new(dim, reg.clone(), blocks, Box::new(flat(dim, &reg)?), None);
        let source = [15, -56, 0];
        let neighbour = [16, -56, 0];
        let glow = reg.block_id("minecraft:glowstone").unwrap();
        level.chunk([0, 0])?;
        assert_eq!(level.light(source), 15);
        level.set_block(source, glow)?;
        assert_eq!(level.block_light(source), 0);
        level.set_block(source, reg.air())?;
        level.relight_changes = true;
        level.set_block(source, glow)?;
        level.chunk([1, 0])?;
        assert_eq!(level.block_light(neighbour), 14);
        level.set_block(source, reg.air())?;
        assert_eq!(level.block_light(neighbour), 0);
        Ok(())
    }

    #[test]
    fn random_ticks_respect_viewers_speed_and_distance() -> Result<()> {
        let (reg, blocks) = vanilla();
        let dim = Dimension::Overworld;
        let lit = reg.block_id("minecraft:lit_redstone_ore").unwrap();
        let generator = Flat::new(1, vec![lit; 16]);
        let mut level = Level::new(dim, reg.clone(), blocks, Box::new(generator), None);
        let mut rng = StdRng::seed_from_u64(18);
        let mut sim = Simulation::new(dim);
        level.chunk([0, 0])?;
        level.chunk([10, 10])?;
        let players = [[8., -48., 8.]];
        level.random_tick_speed = -1;
        level.tick_simulation(&mut sim, &players, &mut rng);
        assert!(level.take_changes().is_empty());
        level.random_tick_speed = 2;
        level.tick_simulation(&mut sim, &[], &mut rng);
        assert!(level.take_changes().is_empty());
        level.tick_simulation(&mut sim, &players, &mut rng);
        let changes = level.take_changes();
        assert!((1..=2).contains(&changes.len()));
        for change in changes {
            assert_eq!(chunk_pos(change.position), [0, 0]);
            assert_eq!(
                change.new_block_runtime_id,
                reg.block_id("minecraft:redstone_ore").unwrap()
            );
        }
        Ok(())
    }
}
