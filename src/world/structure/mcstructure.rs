use super::{McStructure, volume};
use crate::{
    registry::{BlockState, Registry},
    world::BlockPos,
};
use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use rustytunnel::nbt::{Compound, Encoding, Tag, Value};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Format {
    V1,
    V2,
    #[default]
    V2Compressed,
}

const MAX_BYTES: u64 = 128 * 1024 * 1024;

fn read_limited(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "structure exceeds byte limit"
    );
    Ok(bytes)
}
fn compound(value: Value) -> Result<Compound> {
    let Value::Compound(data) = value else {
        bail!("expected structure compound")
    };
    Ok(data)
}
fn parse(mut bytes: &[u8]) -> Result<Compound> {
    let root = Tag::read(&mut bytes, Encoding::LittleEndian)?;
    ensure!(bytes.is_empty(), "trailing structure data");
    compound(root.value)
}
fn serialize(data: Compound) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    Tag::new(Value::Compound(data)).write(&mut bytes, Encoding::LittleEndian)?;
    Ok(bytes)
}
fn take(data: &mut Compound, key: &str) -> Result<Value> {
    data.remove(key)
        .with_context(|| format!("missing structure field {key}"))
}
fn list(value: Value) -> Result<Vec<Value>> {
    let Value::List(items) = value else {
        bail!("expected structure list")
    };
    Ok(items)
}
fn integers(value: Value) -> Result<Vec<i32>> {
    list(value)?
        .into_iter()
        .map(|v| match v {
            Value::Int(n) => Ok(n),
            _ => bail!("expected structure integer"),
        })
        .collect()
}
fn coordinates(value: Value) -> Result<BlockPos> {
    integers(value)?
        .try_into()
        .ok()
        .context("expected a list of three coordinates")
}
fn coordinate_list(values: BlockPos) -> Value {
    Value::List(values.map(Value::Int).to_vec())
}

impl McStructure {
    pub fn load(path: impl AsRef<Path>, registry: &Registry) -> Result<Self> {
        Self::read(File::open(path)?, registry)
    }
    pub fn read(reader: impl Read, registry: &Registry) -> Result<Self> {
        Self::decode(&read_limited(reader)?, registry)
    }
    pub fn decode(bytes: &[u8], registry: &Registry) -> Result<Self> {
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "structure exceeds byte limit"
        );
        let mut root = parse(bytes)?;
        let format = match (
            take(&mut root, "format_version")?,
            root.remove("compression"),
        ) {
            (Value::Int(1), None | Some(Value::Int(0))) => Format::V1,
            (Value::Int(2), None | Some(Value::Int(0))) => Format::V2,
            (Value::Int(2), Some(Value::Int(1))) => Format::V2Compressed,
            _ => bail!("unsupported structure format or compression"),
        };
        let size = coordinates(take(&mut root, "size")?)?;
        let origin = coordinates(take(&mut root, "structure_world_origin")?)?;
        let count = volume(size)?;
        let payload = take(&mut root, "structure")?;
        let mut structure = if format == Format::V2Compressed {
            let Value::ByteArray(bytes) = payload else {
                bail!("expected compressed structure bytes")
            };
            let mut reader = ZlibDecoder::new(bytes.as_slice());
            let unpacked = read_limited(&mut reader)?;
            ensure!(
                reader.total_in() == bytes.len() as u64,
                "trailing compressed bytes"
            );
            parse(&unpacked)?
        } else {
            compound(payload)?
        };
        let layers = list(take(&mut structure, "block_indices")?)?;
        ensure!(
            layers.len() == 2 || (format != Format::V1 && layers.len() == 1),
            "invalid layer count"
        );
        let mut indices = Vec::new();
        for entry in layers {
            let values = if format == Format::V1 {
                integers(entry)?
            } else {
                let Value::IntArray(array) = entry else {
                    bail!("expected a version 2 int array")
                };
                array
            };
            ensure!(
                values.len() == count,
                "block index length does not match size"
            );
            indices.push(values);
        }
        let mut palettes = compound(take(&mut structure, "palette")?)?;
        let mut default = compound(take(&mut palettes, "default")?)?;
        let mut palette = Vec::new();
        for entry in list(take(&mut default, "block_palette")?)? {
            let state = BlockState::from_nbt(compound(entry)?)?;
            let id = registry
                .exact_state(&state.name, &state.properties)
                .with_context(|| format!("unknown structure block state {}", state.name))?;
            palette.push(id);
        }
        let mut template = Self::new(size, registry)?;
        template.format = format;
        template.origin = origin;
        template.metadata = root;
        for (layer, values) in indices.into_iter().enumerate() {
            for (cell, index) in template.cells.iter_mut().zip(values) {
                if index != -1 {
                    let i = usize::try_from(index).context("negative palette index")?;
                    cell[layer] = Some(
                        *palette
                            .get(i)
                            .context("structure palette index out of range")?,
                    );
                }
            }
        }
        if let Some(data) = default.remove("block_position_data") {
            for (key, value) in compound(data)? {
                let i = key.parse::<usize>()?;
                ensure!(i < count, "invalid block position data index");
                let record = compound(value)?;
                ensure!(
                    template.cells[i][0].is_some() || !record.contains_key("block_entity_data"),
                    "block entity without primary block"
                );
                ensure!(
                    template.positions.insert(i, record).is_none(),
                    "duplicate block position data"
                );
                let [_, h, l] = size;
                template.cell([(i as i32 / l) / h, (i as i32 / l) % h, i as i32 % l])?;
            }
        }
        if let Some(value) = structure.remove("entities") {
            template.entities = list(value)?
                .into_iter()
                .map(compound)
                .collect::<Result<_>>()?;
        }
        Ok(template)
    }

    pub fn encode(&self, registry: &Registry) -> Result<Vec<u8>> {
        let mut palette = Vec::new();
        let mut by_id = HashMap::new();
        let mut layers = Vec::new();
        for layer in 0..2 {
            if layer == 1 && self.format != Format::V1 && self.cells.iter().all(|c| c[1].is_none())
            {
                break;
            }
            let mut indices = Vec::with_capacity(self.cells.len());
            for cell in &self.cells {
                let Some(id) = cell[layer] else {
                    indices.push(-1);
                    continue;
                };
                let index = if let Some(&i) = by_id.get(&id) {
                    i
                } else {
                    let state = registry
                        .state(id)
                        .context("unknown runtime ID in structure")?;
                    let i = i32::try_from(palette.len())?;
                    palette.push(Value::Compound(state.nbt()));
                    by_id.insert(id, i);
                    i
                };
                indices.push(index);
            }
            layers.push(if self.format == Format::V1 {
                Value::List(indices.into_iter().map(Value::Int).collect())
            } else {
                Value::IntArray(indices)
            });
        }
        let positions = self
            .positions
            .iter()
            .map(|(i, data)| (i.to_string(), Value::Compound(data.clone())))
            .collect();
        let default = Value::Compound(Compound::from([
            ("block_palette".into(), Value::List(palette)),
            ("block_position_data".into(), Value::Compound(positions)),
        ]));
        let content = Compound::from([
            ("block_indices".into(), Value::List(layers)),
            (
                "entities".into(),
                Value::List(self.entities.iter().cloned().map(Value::Compound).collect()),
            ),
            (
                "palette".into(),
                Value::Compound(Compound::from([("default".into(), default)])),
            ),
        ]);
        let mut root = self.metadata.clone();
        root.insert("size".into(), coordinate_list(self.size));
        root.insert(
            "structure_world_origin".into(),
            coordinate_list(self.origin),
        );
        root.insert(
            "format_version".into(),
            Value::Int(if self.format == Format::V1 { 1 } else { 2 }),
        );
        root.remove("compression");
        let payload = if self.format == Format::V2Compressed {
            root.insert("compression".into(), Value::Int(1));
            let mut writer = ZlibEncoder::new(Vec::new(), Compression::default());
            writer.write_all(&serialize(content)?)?;
            Value::ByteArray(writer.finish()?)
        } else {
            Value::Compound(content)
        };
        root.insert("structure".into(), payload);
        serialize(root)
    }
    pub fn write(&self, mut writer: impl Write, registry: &Registry) -> Result<()> {
        writer.write_all(&self.encode(registry)?)?;
        Ok(())
    }
    pub fn save(&self, path: impl AsRef<Path>, registry: &Registry) -> Result<()> {
        let bytes = self.encode(registry)?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Loader {
    root: PathBuf,
}
impl Loader {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn load(&self, identifier: &str, registry: &Registry) -> Result<McStructure> {
        let (namespace, path) = identifier
            .split_once(':')
            .unwrap_or(("mystructure", identifier));
        let valid = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        };
        ensure!(
            valid(namespace) && path.split('/').all(valid),
            "invalid structure identifier"
        );
        let root = self.root.canonicalize()?;
        let file = format!("{path}.mcstructure");
        let mut resolved = root.join(namespace).join(&file);
        if namespace == "mystructure" && !resolved.try_exists()? {
            resolved = root.join(file);
        }
        let target = resolved.canonicalize()?;
        ensure!(
            target.starts_with(root),
            "structure path escapes root directory"
        );
        McStructure::load(target, registry)
    }
}
