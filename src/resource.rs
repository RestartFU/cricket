mod block;
mod item;
mod texture;

pub use block::{BlockBox, BlockProperties, CustomBlock, Material, RenderMethod};
pub use item::{ArmourSlot, Category, CustomItem};
pub use texture::Texture;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustytunnel::protocol::CURRENT_VERSION;
pub use rustytunnel::resource::Pack;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
};
use uuid::Uuid;
use zip::{ZipWriter, write::SimpleFileOptions};

type Files = BTreeMap<String, Vec<u8>>;

#[derive(Clone, Debug, Default)]
pub struct PackBuilder {
    items: BTreeMap<String, (String, Texture)>,
    blocks: BTreeMap<String, BlockAssets>,
    icon: Option<Texture>,
    next_block_id: i32,
    pub(crate) registered: BTreeMap<String, item::RegisteredItem>,
}

#[derive(Clone, Debug)]
struct BlockAssets {
    name: String,
    geometry: Option<Vec<u8>>,
    textures: BTreeMap<String, Texture>,
}

fn valid_key(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn identifier_path(identifier: &str) -> Result<&str> {
    let (namespace, name) = identifier
        .split_once(':')
        .context("resource identifier must use namespace:name")?;
    ensure!(
        valid_key(namespace) && valid_key(name),
        "invalid resource identifier {identifier}"
    );
    Ok(name)
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.contains(['\r', '\n', '\0']),
        "invalid resource display name"
    );
    Ok(())
}

fn insert(files: &mut Files, path: String, bytes: Vec<u8>) -> Result<()> {
    if let Some(previous) = files.get(&path) {
        ensure!(previous == &bytes, "conflicting resources at {path}");
    } else {
        files.insert(path, bytes);
    }
    Ok(())
}

fn manifest(files: &Files) -> Result<Value> {
    let mut hash = Sha256::new();
    for (path, data) in files {
        hash.update(format!("{:x}  {path}\n", Sha256::digest(data)));
    }
    let sum = format!("h1:{}", STANDARD.encode(hash.finalize()));
    let header = Uuid::from_slice(&sum.as_bytes()[..16])?;
    let module = Uuid::from_slice(&sum.as_bytes()[16..32])?;
    let version = CURRENT_VERSION
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(version.len() == 3, "invalid Bedrock version");
    let description = "This resource pack contains auto-generated content from dragonfly";
    Ok(json!({
        "format_version":2,
        "header":{
            "name":"dragonfly auto-generated resource pack",
            "description":description,
            "uuid":header,
            "version":[0,0,1],
            "min_engine_version":version,
        },
        "modules":[{"type":"resources","uuid":module,"description":description,"version":[0,0,1]}],
    }))
}

impl PackBuilder {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.blocks.is_empty()
    }

    pub fn set_icon(&mut self, icon: Texture) -> &mut Self {
        self.icon = Some(icon);
        self
    }

    pub fn add_item(
        &mut self,
        identifier: impl Into<String>,
        name: impl Into<String>,
        texture: Texture,
    ) -> Result<&mut Self> {
        let identifier = identifier.into();
        let name = name.into();
        identifier_path(&identifier)?;
        check_name(&name)?;
        ensure!(!texture.pixels().is_empty(), "empty item texture");
        ensure!(
            !self.items.contains_key(&identifier),
            "duplicate item {identifier}"
        );
        self.items.insert(identifier, (name, texture));
        Ok(self)
    }

    pub fn add_block(
        &mut self,
        identifier: impl Into<String>,
        name: impl Into<String>,
        textures: BTreeMap<String, Texture>,
        geometry: Option<Vec<u8>>,
    ) -> Result<&mut Self> {
        let identifier = identifier.into();
        let name = name.into();
        identifier_path(&identifier)?;
        check_name(&name)?;
        ensure!(
            !self.blocks.contains_key(&identifier),
            "duplicate block {identifier}"
        );
        for (key, texture) in &textures {
            ensure!(
                key.split('/').all(valid_key),
                "invalid block texture key {key}"
            );
            ensure!(!texture.pixels().is_empty(), "empty block texture");
        }
        if let Some(model) = &geometry {
            ensure!(
                serde_json::from_slice::<Value>(model)?.is_object(),
                "invalid block geometry"
            );
        }
        self.blocks.insert(
            identifier,
            BlockAssets {
                name,
                textures,
                geometry,
            },
        );
        Ok(self)
    }

    pub fn build(&self) -> Result<Option<Pack>> {
        if self.is_empty() {
            return Ok(None);
        }
        let mut files = Files::new();
        let mut lang = Vec::new();
        let mut items = BTreeMap::new();
        for (identifier, (name, texture)) in &self.items {
            let file = identifier_path(identifier)?;
            let path = format!("textures/items/{file}.png");
            lang.push(format!("item.{identifier}.name={name}"));
            items.insert(identifier, json!({"textures":path}));
            insert(&mut files, path, texture.png()?)?;
        }
        let mut terrain = BTreeMap::new();
        for (identifier, b) in &self.blocks {
            let file = identifier_path(identifier)?;
            lang.push(format!("tile.{identifier}.name={}", b.name));
            for (key, texture) in &b.textures {
                let path = format!("textures/blocks/{key}");
                terrain.insert(key, json!({"textures":path}));
                insert(&mut files, format!("{path}.png"), texture.png()?)?;
            }
            if let Some(model) = &b.geometry {
                insert(
                    &mut files,
                    format!("models/blocks/{file}.geo.json"),
                    model.clone(),
                )?;
            }
        }
        files.insert("texts/en_US.lang".into(), lang.join("\n").into_bytes());
        files.insert(
            "textures/item_texture.json".into(),
            serde_json::to_vec(&json!({
                "resource_pack_name":"vanilla", "texture_name":"atlas.items", "texture_data":items
            }))?,
        );
        files.insert(
            "textures/terrain_texture.json".into(),
            serde_json::to_vec(&json!({
                "resource_pack_name":"vanilla", "texture_name":"atlas.terrain",
                "padding":8,"num_mip_levels":4, "texture_data":terrain
            }))?,
        );
        files.insert(
            "pack_icon.png".into(),
            match &self.icon {
                Some(texture) => texture.png()?,
                None => include_bytes!("resource/pack_icon.png").to_vec(),
            },
        );
        files.insert(
            "manifest.json".into(),
            serde_json::to_vec(&manifest(&files)?)?,
        );
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(
                name,
                SimpleFileOptions::default().last_modified_time(zip::DateTime::default()),
            )?;
            zip.write_all(&bytes)?;
        }
        Ok(Some(Pack::read(zip.finish()?.into_inner())?))
    }
}

#[cfg(test)]
mod tests;
