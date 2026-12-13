use super::db::WriteBatch;
use super::{WorldDb, column_key};
use crate::{
    registry::{BlockState, Registry},
    world::{CURRENT_BLOCK_VERSION, ChunkPos, Dimension, ScheduledTick, chunk_pos},
};
use anyhow::{Context, Result, bail, ensure};
use rustytunnel::nbt::{Compound, Encoding, Tag, Value};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct Actor {
    pub id: i64,
    pub data: Compound,
}

fn index_key(pos: ChunkPos, dim: Dimension) -> Vec<u8> {
    let mut key = b"digp".to_vec();
    key.extend(column_key(pos, dim, &[]));
    key
}

fn actor_key(id: i64) -> Vec<u8> {
    let mut key = b"actorprefix".to_vec();
    key.extend(id.to_le_bytes());
    key
}

fn decode(input: &mut &[u8]) -> Result<Compound> {
    let Value::Compound(data) = Tag::read(input, Encoding::LittleEndian)?.value else {
        bail!("expected a compound tag")
    };
    Ok(data)
}

fn record(mut input: &[u8]) -> Result<Compound> {
    let data = decode(&mut input)?;
    ensure!(input.is_empty(), "trailing record data");
    Ok(data)
}

fn encode(data: Compound) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    Tag::new(Value::Compound(data)).write(&mut bytes, Encoding::LittleEndian)?;
    Ok(bytes)
}

impl WorldDb {
    fn actor_ids(&self, pos: ChunkPos, dim: Dimension) -> Result<Option<Vec<i64>>> {
        let Some(data) = self.db.get(&index_key(pos, dim))? else {
            return Ok(None);
        };
        ensure!(data.len().is_multiple_of(8), "truncated actor index");
        let mut ids = Vec::with_capacity(data.len() / 8);
        for bytes in data.as_chunks::<8>().0 {
            ids.push(i64::from_le_bytes(*bytes));
        }
        Ok(Some(ids))
    }

    pub fn actors(&self, pos: ChunkPos, dim: Dimension) -> Result<Vec<Actor>> {
        let Some(ids) = self.actor_ids(pos, dim)? else {
            let bytes = self
                .db
                .get(&column_key(pos, dim, b"2"))?
                .unwrap_or_default();
            let mut input = bytes.as_slice();
            let mut actors = Vec::new();
            while !input.is_empty() {
                let data = decode(&mut input).context("legacy actor")?;
                let id = match data.get("UniqueID") {
                    Some(Value::Long(id)) => *id,
                    _ => rand::random::<i64>() & i64::MAX,
                };
                actors.push(Actor { id, data });
            }
            return Ok(actors);
        };
        ids.into_iter()
            .map(|id| {
                let bytes = self
                    .db
                    .get(&actor_key(id))?
                    .with_context(|| format!("missing actor {id}"))?;
                let data = record(&bytes).with_context(|| format!("invalid actor {id}"))?;
                Ok(Actor { id, data })
            })
            .collect()
    }

    fn stage_actors(
        &self,
        batch: &mut WriteBatch,
        pos: ChunkPos,
        dim: Dimension,
        actors: &[Actor],
        moved: Option<i64>,
    ) -> Result<()> {
        let mut previous: HashSet<_> = self
            .actor_ids(pos, dim)?
            .unwrap_or_default()
            .into_iter()
            .collect();
        let mut indexed = HashSet::with_capacity(actors.len());
        let mut ids = Vec::with_capacity(actors.len() * 8);
        for actor in actors {
            let id = actor.id;
            ensure!(indexed.insert(id), "duplicate actor {id}");
            let key = actor_key(id);
            ensure!(
                previous.remove(&id) || moved == Some(id) || self.db.get(&key)?.is_none(),
                "actor {id} already exists in another column"
            );
            let mut data = actor.data.clone();
            data.insert("UniqueID".into(), Value::Long(id));
            batch.put(key, encode(data)?);
            ids.extend(id.to_le_bytes());
        }
        for id in previous {
            if moved != Some(id) {
                batch.delete(actor_key(id));
            }
        }
        if ids.is_empty() {
            batch.delete(index_key(pos, dim));
        } else {
            batch.put(index_key(pos, dim), ids);
        }
        batch.delete(column_key(pos, dim, b"2"));
        Ok(())
    }

    pub fn save_actors(&self, pos: ChunkPos, dim: Dimension, actors: &[Actor]) -> Result<()> {
        let mut batch = WriteBatch::default();
        self.stage_actors(&mut batch, pos, dim, actors, None)?;
        self.db.write(batch)?;
        Ok(())
    }

    pub fn delete_actor(&self, pos: ChunkPos, dim: Dimension, id: i64) -> Result<bool> {
        let mut actors = self.actors(pos, dim)?;
        let before = actors.len();
        actors.retain(|a| a.id != id);
        if actors.len() == before {
            return Ok(false);
        }
        self.save_actors(pos, dim, &actors)?;
        Ok(true)
    }

    pub fn move_actor(
        &self,
        from: (ChunkPos, Dimension),
        to: (ChunkPos, Dimension),
        id: i64,
    ) -> Result<()> {
        let mut source = self.actors(from.0, from.1)?;
        let index = source
            .iter()
            .position(|a| a.id == id)
            .with_context(|| format!("actor {id} missing from source"))?;
        if from == to {
            return Ok(());
        }
        let mut dest = self.actors(to.0, to.1)?;
        dest.push(source.remove(index));
        let mut batch = WriteBatch::default();
        self.stage_actors(&mut batch, from.0, from.1, &source, Some(id))?;
        self.stage_actors(&mut batch, to.0, to.1, &dest, Some(id))?;
        self.db.write(batch)?;
        Ok(())
    }

    pub fn scheduled_ticks(
        &self,
        pos: ChunkPos,
        dim: Dimension,
        current_tick: i64,
        registry: &Registry,
    ) -> Result<Vec<ScheduledTick>> {
        let Some(bytes) = self.db.get(&column_key(pos, dim, b"3"))? else {
            return Ok(vec![]);
        };
        let mut root = record(&bytes)?;
        let Some(Value::Int(saved)) = root.remove("currentTick") else {
            bail!("invalid scheduled tick clock")
        };
        let Some(Value::List(list)) = root.remove("tickList") else {
            bail!("missing scheduled tick list")
        };
        let mut result = Vec::with_capacity(list.len());
        for value in list {
            let Value::Compound(mut entry) = value else {
                bail!("invalid scheduled tick entry")
            };
            let coordinate = |key: &str| match entry.get(key) {
                Some(Value::Int(n)) => Ok(*n),
                _ => bail!("missing tick coordinate {key}"),
            };
            let block_pos = [coordinate("x")?, coordinate("y")?, coordinate("z")?];
            ensure!(
                chunk_pos(block_pos) == pos && dim.contains_y(block_pos[1]),
                "tick outside column"
            );
            let Some(Value::Long(time)) = entry.remove("time") else {
                bail!("invalid scheduled tick time")
            };
            let Some(Value::Compound(state)) = entry.remove("blockState") else {
                bail!("missing scheduled block state")
            };
            let state = BlockState::from_nbt(state)?;
            let block = registry
                .exact_state(&state.name, &state.properties)
                .with_context(|| format!("unknown scheduled block {}", state.name))?;
            let remaining = time
                .checked_sub(i64::from(saved))
                .context("invalid scheduled tick delay")?;
            let tick = current_tick
                .checked_add(remaining)
                .context("scheduled tick overflow")?;
            result.push(ScheduledTick {
                pos: block_pos,
                block,
                tick,
            });
        }
        Ok(result)
    }

    pub fn save_scheduled_ticks(
        &self,
        pos: ChunkPos,
        dim: Dimension,
        current_tick: i64,
        ticks: &[ScheduledTick],
        registry: &Registry,
    ) -> Result<()> {
        let key = column_key(pos, dim, b"3");
        if ticks.is_empty() {
            self.db.delete(key)?;
            return Ok(());
        }
        let mut list = Vec::with_capacity(ticks.len());
        for tick in ticks {
            let [x, y, z] = tick.pos;
            ensure!(
                chunk_pos(tick.pos) == pos && dim.contains_y(y),
                "tick outside column"
            );
            let mut block = registry
                .state(tick.block)
                .context("unknown scheduled block")?
                .nbt();
            block.insert("version".into(), Value::Int(CURRENT_BLOCK_VERSION));
            list.push(Value::Compound(Compound::from([
                ("x".into(), Value::Int(x)),
                ("y".into(), Value::Int(y)),
                ("z".into(), Value::Int(z)),
                ("time".into(), Value::Long(tick.tick)),
                ("blockState".into(), Value::Compound(block)),
            ])));
        }
        let data = encode(Compound::from([
            ("currentTick".into(), Value::Int(current_tick as i32)),
            ("tickList".into(), Value::List(list)),
        ]))?;
        self.db.put(key, data)?;
        Ok(())
    }

    pub fn delete_column(&self, pos: ChunkPos, dim: Dimension) -> Result<()> {
        let mut batch = WriteBatch::default();
        self.stage_actors(&mut batch, pos, dim, &[], None)?;
        for &suffix in b",v136+-;|" {
            batch.delete(column_key(pos, dim, &[suffix]));
        }
        for y in dim.min_y() >> 4..=dim.max_y() >> 4 {
            batch.delete(column_key(pos, dim, &[b'/', y as u8]));
        }
        self.db.write(batch)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Chunk, TickQueue};
    use std::fs;

    fn fixture(test: impl FnOnce(&WorldDb) -> Result<()>) -> Result<()> {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let db = WorldDb::open(&path)?;
        let result = test(&db);
        drop(db);
        fs::remove_dir_all(path)?;
        result
    }

    fn actor(id: i64) -> Actor {
        Actor {
            id,
            data: Compound::from([
                ("UniqueID".into(), Value::Long(id)),
                ("identifier".into(), Value::String("minecraft:cow".into())),
                (
                    "Pos".into(),
                    Value::List(vec![
                        Value::Float(1.0),
                        Value::Float(70.0),
                        Value::Float(-0.25),
                    ]),
                ),
            ]),
        }
    }

    #[test]
    fn convert_legacy_and_move_between_dimensions() -> Result<()> {
        fixture(|db| {
            let from = ([0, -1], Dimension::Overworld);
            let to = ([0, -1], Dimension::Nether);
            let key = column_key(from.0, from.1, b"2");
            let mut bytes = encode(actor(-7).data)?;
            bytes.extend(encode(actor(24).data)?);
            db.db.put(key.clone(), bytes)?;
            assert_eq!(db.actors(from.0, from.1)?, [actor(-7), actor(24)]);
            db.save_actors(to.0, to.1, &[actor(55)])?;
            db.move_actor(from, to, -7)?;
            assert!(db.db.get(&key)?.is_none());
            assert_eq!(db.actors(from.0, from.1)?, [actor(24)]);
            assert_eq!(db.actors(to.0, to.1)?, [actor(55), actor(-7)]);
            let ids = db.db.get(&index_key(to.0, to.1))?.unwrap();
            assert_eq!(
                ids.as_slice(),
                [55i64.to_le_bytes(), (-7i64).to_le_bytes()].concat()
            );
            assert!(
                db.save_actors(from.0, from.1, &[actor(24), actor(-7)])
                    .is_err()
            );
            assert!(db.save_actors(to.0, to.1, &[actor(55), actor(55)]).is_err());
            assert_eq!(db.actors(to.0, to.1)?, [actor(55), actor(-7)]);
            db.move_actor(to, from, -7)?;
            assert_eq!(db.actors(from.0, from.1)?, [actor(24), actor(-7)]);
            db.save_actors(from.0, from.1, &[actor(24)])?;
            assert!(db.db.get(&actor_key(-7))?.is_none());
            assert!(db.delete_actor(from.0, from.1, 24)?);
            assert!(!db.delete_actor(from.0, from.1, 24)?);
            assert!(db.db.get(&index_key(from.0, from.1))?.is_none());
            assert!(db.db.get(&actor_key(24))?.is_none());
            assert_eq!(db.actors(to.0, to.1)?, [actor(55)]);
            Ok(())
        })
    }

    #[test]
    fn malformed_index_and_missing_records_fail_without_writing() -> Result<()> {
        fixture(|db| {
            let cp = [2, -3];
            let dim = Dimension::End;
            let key = index_key(cp, dim);
            db.db.put(key.clone(), vec![1; 7])?;
            assert!(db.actors(cp, dim).is_err());
            assert!(db.save_actors(cp, dim, &[]).is_err());
            assert_eq!(db.db.get(&key)?.unwrap().len(), 7);
            db.db.put(key, 13i64.to_le_bytes().to_vec())?;
            assert!(db.actors(cp, dim).is_err());
            Ok(())
        })
    }

    #[test]
    fn scheduled_ticks_rebase_and_column_deletion() -> Result<()> {
        fixture(|db| {
            let cp = [-2, 1];
            let dim = Dimension::Overworld;
            let reg = Registry::vanilla()?;
            let block = reg.block_id("minecraft:flowing_water").unwrap();
            let pos = [-25, -54, 18];
            let mut queue = TickQueue::new(200);
            queue.after_ticks(pos, block, 5);
            queue.after_ticks(pos, block, 30);
            let saved = queue.remove_chunk(cp);
            db.save_scheduled_ticks(cp, dim, 200, &saved, &reg)?;
            let ticks = db.scheduled_ticks(cp, dim, 5000, &reg)?;
            assert_eq!(
                ticks,
                [
                    ScheduledTick {
                        pos,
                        block,
                        tick: 5005
                    },
                    ScheduledTick {
                        pos,
                        block,
                        tick: 5030
                    }
                ]
            );
            assert!(
                db.save_scheduled_ticks([0, 0], dim, 200, &saved, &reg)
                    .is_err()
            );
            db.save_scheduled_ticks(cp, dim, 0, &[], &reg)?;
            assert!(db.scheduled_ticks(cp, dim, 0, &reg)?.is_empty());
            db.save_scheduled_ticks(cp, dim, 200, &saved, &reg)?;
            db.save_actors(cp, dim, &[actor(99)])?;
            db.save_actors(cp, Dimension::End, &[actor(100)])?;
            let mut c = Chunk::new(dim, reg.air());
            c.set_block(pos, 0, block);
            db.save(cp, dim, &c, &reg)?;
            db.save_block_entities(cp, dim, &[Compound::new()])?;
            db.delete_column(cp, dim)?;
            assert!(db.load(cp, dim, &reg)?.is_none());
            assert!(db.block_entities(cp, dim)?.is_empty());
            assert!(db.actors(cp, dim)?.is_empty());
            assert!(db.db.get(&actor_key(99))?.is_none());
            assert!(db.scheduled_ticks(cp, dim, 0, &reg)?.is_empty());
            assert_eq!(db.actors(cp, Dimension::End)?, [actor(100)]);
            Ok(())
        })
    }
}
