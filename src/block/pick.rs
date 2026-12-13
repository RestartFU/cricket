use super::*;
use crate::item::Stack;
use rustytunnel::nbt::{Compound, Value};
use std::sync::LazyLock;

static PICKS: LazyLock<HashMap<u32, (String, i16)>> = LazyLock::new(|| {
    serde_json::from_reader(GzDecoder::new(
        &include_bytes!("../../data/picks.json.gz")[..],
    ))
    .expect("invalid block picks")
});

impl Properties {
    pub fn pick(&self, registry: &Registry, entity: Option<&Compound>) -> Result<Option<Stack>> {
        let Some((name, metadata)) = PICKS.get(&self.network_hash) else {
            return Ok(None);
        };
        let mut result = Stack::new(registry, name, 1)?.with_metadata(*metadata as u32);
        if let Some(data) = entity {
            match name.as_str() {
                "minecraft:frame" | "minecraft:glow_frame" => {
                    if let Some(Value::Compound(item)) = data.get("Item") {
                        let item = Stack::from_disk_nbt(registry, item.clone())?;
                        if !item.is_empty() {
                            result = item.with_count(1);
                        }
                    }
                }
                "minecraft:banner" => {
                    if let Some(Value::Int(base @ 0..=15)) = data.get("Base") {
                        result = result.with_metadata(*base as u32);
                    }
                    result = result.with_nbt(copy_fields(data, &["Patterns", "Type"]));
                }
                "minecraft:decorated_pot" => {
                    result = result.with_nbt(copy_fields(data, &["sherds"]))
                }
                _ => {}
            }
        }
        Ok((!result.is_empty()).then_some(result))
    }
}

fn copy_fields(data: &Compound, fields: &[&str]) -> Compound {
    fields
        .iter()
        .filter_map(|&key| Some((key.into(), data.get(key)?.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pick_palette() -> Result<()> {
        let registry = Registry::vanilla()?;
        let blocks = Blocks::vanilla(&registry)?;
        let mut picked = 0;
        for (hash, (item, meta)) in PICKS.iter() {
            let id = registry.from_network_hash(*hash).unwrap();
            let stack = blocks
                .get(id)
                .unwrap()
                .pick(&registry, None)?
                .unwrap_or_default();
            assert_eq!(stack.name(), item);
            assert_eq!(stack.metadata(), *meta as u32);
            picked += 1;
        }
        assert_eq!(picked, 14976);
        Ok(())
    }
}
