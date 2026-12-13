use crate::{
    registry::{BlockState, Registry},
    world::{Chunk, ChunkPos, Dimension, SerializedChunk},
};
use anyhow::{Context, Result, bail, ensure};
pub mod db;
use db::{Db, WriteBatch};
use rustytunnel::{
    nbt::{Compound, Encoding, Tag, Value},
    protocol::{CURRENT_PROTOCOL, CURRENT_VERSION},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub mod actors;
pub mod player;

pub struct WorldDb {
    path: PathBuf,
    db: Db,
}

pub fn column_key([x, z]: ChunkPos, dimension: Dimension, suffix: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(12 + suffix.len());
    key.extend(x.to_le_bytes());
    key.extend(z.to_le_bytes());
    if dimension.id() != 0 {
        key.extend(dimension.id().to_le_bytes());
    }
    key.extend(suffix);
    key
}

impl WorldDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_owned();
        fs::create_dir_all(&path)?;
        let db = Db::open(path.join("db"), 4)?;
        Ok(Self { path, db })
    }
    pub fn database(&self) -> &Db {
        &self.db
    }
    pub fn level(&self) -> Result<Compound> {
        let path = self.path.join("level.dat");
        if !path.try_exists()? {
            return Ok(Compound::from([
                ("StorageVersion".into(), Value::Int(10)),
                ("LevelName".into(), Value::String("World".into())),
                ("NetworkVersion".into(), Value::Int(CURRENT_PROTOCOL)),
                (
                    "InventoryVersion".into(),
                    Value::String(CURRENT_VERSION.into()),
                ),
                ("Generator".into(), Value::Int(2)),
                ("GameType".into(), Value::Int(1)),
                ("Difficulty".into(), Value::Int(2)),
                ("commandsEnabled".into(), Value::Byte(1)),
                ("dodaylightcycle".into(), Value::Byte(1)),
                ("RandomSeed".into(), Value::Long(rand::random())),
            ]));
        }
        let data = fs::read(path)?;
        ensure!(data.len() >= 8, "short level.dat header");
        let length = u32::from_le_bytes(data[4..8].try_into()?) as usize;
        ensure!(length == data.len() - 8, "invalid level.dat length");
        let mut input = &data[8..];
        let tag = Tag::read(&mut input, Encoding::LittleEndian)?;
        ensure!(input.is_empty(), "trailing level.dat data");
        let Value::Compound(level) = tag.value else {
            bail!("invalid level.dat root")
        };
        Ok(level)
    }
    pub fn save_level(&self, level: &Compound) -> Result<()> {
        let mut bytes = vec![0; 8];
        Tag::new(Value::Compound(level.clone())).write(&mut bytes, Encoding::LittleEndian)?;
        let size = u32::try_from(bytes.len() - 8)?;
        bytes[..4].copy_from_slice(&10i32.to_le_bytes());
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        let tmp = self.path.join("level.dat.tmp");
        fs::write(&tmp, bytes)?;
        let path = self.path.join("level.dat");
        if path.try_exists()? {
            fs::copy(&path, self.path.join("level.dat_old"))?;
        }
        fs::rename(tmp, path)?;
        if let Some(Value::String(name)) = level.get("LevelName") {
            fs::write(self.path.join("levelname.txt"), name)?
        }
        Ok(())
    }
    pub fn load(
        &self,
        pos: ChunkPos,
        dim: Dimension,
        registry: &Registry,
    ) -> Result<Option<Chunk>> {
        let key = |s: &[u8]| column_key(pos, dim, s);
        if self.db.get(&key(b","))?.is_none() && self.db.get(&key(b"v"))?.is_none() {
            return Ok(None);
        }
        let data = self.db.get(&key(b"+"))?.context("missing 3D biome data")?;
        let biomes = data.get(512..).context("short biome data")?.to_vec();
        let mut sub_chunks = Vec::new();
        for y in dim.min_y() >> 4..=dim.max_y() >> 4 {
            let data = self.db.get(&key(&[b'/', y as u8]))?.unwrap_or_default();
            sub_chunks.push(data);
        }
        let chunk = Chunk::decode_disk(
            dim,
            registry.air(),
            &SerializedChunk { sub_chunks, biomes },
            |state| {
                let s = BlockState::from_nbt(state)?;
                registry
                    .exact_state(&s.name, &s.properties)
                    .with_context(|| format!("unknown saved block {}", s.name))
            },
        )?;
        Ok(Some(chunk))
    }
    pub fn save(
        &self,
        pos: ChunkPos,
        dim: Dimension,
        chunk: &Chunk,
        registry: &Registry,
    ) -> Result<()> {
        let data =
            chunk.encode_disk(|id| Ok(registry.state(id).context("unregistered block")?.nbt()))?;
        ensure!(
            data.sub_chunks.len() == dim.height() / 16,
            "dimension mismatch"
        );
        let mut batch = WriteBatch::default();
        let key = |s: &[u8]| column_key(pos, dim, s);
        batch.put(key(b","), vec![42]);
        let mut biomes = vec![0; 512];
        biomes.extend(data.biomes);
        batch.put(key(b"+"), biomes);
        for (i, data) in data.sub_chunks.into_iter().enumerate() {
            batch.put(key(&[b'/', ((dim.min_y() >> 4) + i as i32) as u8]), data);
        }
        batch.put(key(b"6"), 2i32.to_le_bytes().to_vec());
        self.db.write(batch)?;
        Ok(())
    }
    pub fn block_entities(&self, pos: ChunkPos, dim: Dimension) -> Result<Vec<Compound>> {
        let data = self
            .db
            .get(&column_key(pos, dim, b"1"))?
            .unwrap_or_default();
        let mut input = data.as_slice();
        let mut entities = vec![];
        while !input.is_empty() {
            let Value::Compound(entity) = Tag::read(&mut input, Encoding::LittleEndian)?.value
            else {
                bail!("invalid block entity")
            };
            entities.push(entity);
        }
        Ok(entities)
    }
    pub fn save_block_entities(
        &self,
        pos: ChunkPos,
        dim: Dimension,
        entities: &[Compound],
    ) -> Result<()> {
        let key = column_key(pos, dim, b"1");
        if entities.is_empty() {
            self.db.delete(key)?;
        } else {
            let mut bytes = vec![];
            for data in entities {
                Tag::new(Value::Compound(data.clone()))
                    .write(&mut bytes, Encoding::LittleEndian)?;
            }
            self.db.put(key, bytes)?;
        }
        Ok(())
    }
}

impl WorldDb {
    pub fn flush(&self) -> Result<()> {
        self.db.flush()?;
        Ok(())
    }
}

impl Drop for WorldDb {
    fn drop(&mut self) {
        if let Err(err) = self.flush() {
            eprintln!("World flush failed {err:#}");
        }
    }
}
