use anyhow::{Context, Result, bail, ensure};
use rustytunnel::{
    nbt::{Compound, Encoding, Tag, Value},
    protocol::{BlockEntry, ItemEntry, VoxelShapes},
};
use std::collections::HashMap;

mod vanilla;

#[derive(Clone, Debug, PartialEq)]
pub struct BlockState {
    pub name: String,
    pub properties: Compound,
    pub version: i32,
}

impl BlockState {
    pub fn from_nbt(mut tag: Compound) -> Result<Self> {
        let Some(Value::String(name)) = tag.remove("name") else {
            bail!("missing block name")
        };
        let properties = match tag.remove("states") {
            Some(Value::Compound(states)) => states,
            None => Compound::new(),
            _ => bail!("invalid block properties"),
        };
        let version = match tag.get("version") {
            Some(Value::Int(n)) => *n,
            _ => 18168865,
        };
        Ok(Self {
            name,
            properties,
            version,
        })
    }
    pub fn nbt(&self) -> Compound {
        Compound::from([
            ("name".to_owned(), Value::String(self.name.clone())),
            (
                "states".to_owned(),
                Value::Compound(self.properties.clone()),
            ),
            ("version".to_owned(), Value::Int(self.version)),
        ])
    }
    pub fn network_hash(&self) -> Result<u32> {
        if self.name == "minecraft:unknown" {
            return Ok(0xffff_fffe);
        }
        let mut data = self.nbt();
        data.remove("version");
        let mut bytes = vec![];
        Tag::new(Value::Compound(data)).write(&mut bytes, Encoding::LittleEndian)?;
        Ok(bytes.into_iter().fold(2166136261u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(16777619)
        }))
    }
}

fn name_hash(name: &str) -> u64 {
    name.bytes().fold(14695981039346656037u64, |h, b| {
        h.wrapping_mul(1099511628211) ^ u64::from(b)
    })
}

#[derive(Default)]
pub struct RegistryBuilder {
    pub resources: crate::resource::PackBuilder,
    pub states: Vec<BlockState>,
    pub items: Vec<ItemEntry>,
    pub blocks: Vec<BlockEntry>,
    pub shapes: VoxelShapes,
}

impl RegistryBuilder {
    pub fn build(mut self) -> Result<Registry> {
        self.states.sort_by_cached_key(|s| name_hash(&s.name));
        let mut names: HashMap<String, Vec<u32>> = HashMap::new();
        let mut hashes = Vec::with_capacity(self.states.len());
        let mut network = HashMap::new();
        for (index, state) in self.states.iter().enumerate() {
            let id = u32::try_from(index)?;
            let hash = state.network_hash()?;
            hashes.push(hash);
            ensure!(
                network.insert(hash, id).is_none(),
                "duplicate network hash for {}",
                state.name
            );
            names.entry(state.name.clone()).or_default().push(id);
        }
        let air = *names
            .get("minecraft:air")
            .and_then(|v| v.first())
            .context("missing minecraft:air")?;
        let mut item_names = HashMap::new();
        let mut item_ids = HashMap::new();
        for (index, entry) in self.items.iter().enumerate() {
            ensure!(
                item_names.insert(entry.name.clone(), index).is_none(),
                "duplicate item name {}",
                entry.name
            );
            ensure!(
                item_ids
                    .insert(i32::from(entry.runtime_id), index)
                    .is_none(),
                "duplicate item ID {}",
                entry.runtime_id
            );
        }
        Ok(Registry {
            resources: self.resources,
            states: self.states,
            items: self.items,
            blocks: self.blocks,
            shapes: self.shapes,
            names,
            hashes,
            network,
            item_names,
            item_ids,
            air,
        })
    }
}

pub struct Registry {
    pub resources: crate::resource::PackBuilder,
    states: Vec<BlockState>,
    items: Vec<ItemEntry>,
    pub blocks: Vec<BlockEntry>,
    pub shapes: VoxelShapes,
    names: HashMap<String, Vec<u32>>,
    hashes: Vec<u32>,
    network: HashMap<u32, u32>,
    item_names: HashMap<String, usize>,
    item_ids: HashMap<i32, usize>,
    air: u32,
}

impl Registry {
    pub fn vanilla() -> Result<Self> {
        RegistryBuilder::vanilla()?.build()
    }
    pub fn air(&self) -> u32 {
        self.air
    }
    pub fn items(&self) -> &[ItemEntry] {
        &self.items
    }
    pub fn states(&self) -> &[BlockState] {
        &self.states
    }
    pub fn item_id(&self, name: &str) -> Option<i32> {
        Some(self.items[*self.item_names.get(name)?].runtime_id.into())
    }
    pub fn item_name(&self, id: i32) -> Option<&str> {
        Some(&self.items[*self.item_ids.get(&id)?].name)
    }
    pub fn state(&self, id: u32) -> Option<&BlockState> {
        self.states.get(id as usize)
    }
    pub fn block_id(&self, name: &str) -> Option<u32> {
        self.names.get(name)?.first().copied()
    }
    pub fn exact_state(&self, name: &str, properties: &Compound) -> Option<u32> {
        self.names
            .get(name)?
            .iter()
            .copied()
            .find(|&id| self.states[id as usize].properties == *properties)
    }
    pub fn block_id_with_properties(&self, name: &str, properties: &Compound) -> Option<u32> {
        self.exact_state(name, properties)
            .or_else(|| self.block_id(name))
    }
    pub fn network_hash(&self, id: u32) -> Option<u32> {
        self.hashes.get(id as usize).copied()
    }
    pub fn from_network_hash(&self, hash: u32) -> Option<u32> {
        self.network.get(&hash).copied()
    }
}
