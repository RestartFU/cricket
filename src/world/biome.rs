use anyhow::{Result, ensure};
use rustytunnel::protocol::{BiomeDefinition, BiomeDefinitionList};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Biome {
    pub id: u32,
    pub name: String,
    pub temperature: f64,
    pub rainfall: f64,
    pub depth: f64,
    pub scale: f64,
    pub colour: [u8; 4],
    pub tags: Vec<String>,
}

impl Biome {
    pub fn temperature_at(&self, y: i32) -> f64 {
        self.temperature - f64::from(y.saturating_sub(64).max(0)) / 600.0
    }
    pub fn unknown(id: u32) -> Self {
        Self {
            id,
            name: "unknown".into(),
            temperature: 0.5,
            rainfall: 0.,
            depth: 0.1,
            scale: 0.1,
            colour: [255, 0x44, 0xaf, 0xf5],
            tags: vec![],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Biomes {
    by_id: BTreeMap<u32, Biome>,
    by_name: HashMap<String, u32>,
    strings: BTreeSet<String>,
    vanilla_max: Option<u32>,
}
impl Biomes {
    pub fn vanilla() -> Result<Self> {
        let mut result = Self::default();
        let entries: Vec<Biome> = serde_json::from_str(include_str!("../../data/biomes.json"))?;
        for entry in entries {
            result.register(entry)?;
        }
        result.vanilla_max = result.by_id.keys().next_back().copied();
        Ok(result)
    }
    pub fn register(&mut self, biome: Biome) -> Result<()> {
        ensure!(
            biome.id <= i16::MAX as u32,
            "biome ID exceeds protocol limit"
        );
        ensure!(!self.by_id.contains_key(&biome.id), "duplicate biome ID");
        ensure!(
            !biome.name.is_empty() && !self.by_name.contains_key(&biome.name),
            "duplicate or empty biome name"
        );
        ensure!(self.by_id.len() <= i16::MAX as usize, "too many biomes");
        let added = std::iter::once(&biome.name)
            .chain(&biome.tags)
            .filter(|s| !self.strings.contains(*s))
            .collect::<BTreeSet<_>>();
        ensure!(
            added.len() + self.strings.len() <= 65536,
            "too many biome strings"
        );
        self.strings.extend(added.into_iter().cloned());
        self.by_name.insert(biome.name.clone(), biome.id);
        self.by_id.insert(biome.id, biome);
        Ok(())
    }
    pub fn get(&self, id: u32) -> Option<&Biome> {
        self.by_id.get(&id)
    }
    pub fn by_name(&self, name: &str) -> Option<&Biome> {
        self.get(*self.by_name.get(name)?)
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Biome> {
        self.by_id.values()
    }
    pub fn definitions(&self) -> BiomeDefinitionList {
        let mut strings = Vec::with_capacity(self.strings.len());
        let mut indices = HashMap::with_capacity(self.strings.len());
        for b in self.iter() {
            indices.insert(b.name.as_str(), strings.len() as u16);
            strings.push(b.name.clone());
        }
        let mut definitions = Vec::with_capacity(self.by_id.len());
        for b in self.iter() {
            let tags = b
                .tags
                .iter()
                .map(|tag| {
                    *indices.entry(tag.as_str()).or_insert_with(|| {
                        let index = strings.len() as u16;
                        strings.push(tag.clone());
                        index
                    })
                })
                .collect();
            definitions.push(BiomeDefinition {
                name_index: indices[b.name.as_str()] as i16,
                biome_id: if self.vanilla_max.is_some_and(|max| b.id <= max) {
                    -1
                } else {
                    b.id as i16
                },
                temperature: b.temperature as f32,
                downfall: b.rainfall as f32,
                depth: b.depth as f32,
                scale: b.scale as f32,
                map_water_colour: i32::from_be_bytes(b.colour),
                rain: b.rainfall > 0.,
                tags: Some(tags),
                ..Default::default()
            });
        }
        BiomeDefinitionList {
            biome_definitions: definitions,
            string_list: strings,
        }
    }
}
