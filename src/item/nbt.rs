use super::Stack;
use crate::registry::Registry;
use anyhow::{Context, Result};
use rustytunnel::nbt::{Compound, Value};

impl Stack {
    pub fn disk_nbt(&self, registry: &Registry) -> Result<Compound> {
        if self.is_empty() {
            return Ok(Compound::new());
        }
        let mut root = Compound::from([
            ("Name".into(), Value::String(self.name().to_owned())),
            ("Damage".into(), Value::Short(self.metadata() as i16)),
            ("Count".into(), Value::Byte(self.count().try_into()?)),
        ]);
        if let Some(state) = registry
            .state(self.item.block_runtime_id as u32)
            .filter(|state| state.name == self.name())
        {
            root.insert("Block".into(), Value::Compound(state.nbt()));
        }
        let mut tag = self.nbt().clone();
        if self.max_durability().is_some() {
            tag.insert("Damage".into(), Value::Short(self.damage().try_into()?));
        }
        if !tag.is_empty() {
            root.insert("tag".into(), Value::Compound(tag));
        }
        Ok(root)
    }

    pub fn from_disk_nbt(registry: &Registry, mut root: Compound) -> Result<Self> {
        let count = match root.remove("Count") {
            Some(Value::Byte(n)) if n > 0 => n,
            _ => return Ok(Self::default()),
        };
        let state = match root.remove("Block") {
            Some(Value::Compound(b)) => Some(b),
            _ => None,
        };
        let name = match root.get("Name").or_else(|| state.as_ref()?.get("name")) {
            Some(Value::String(name)) => name,
            _ => return Ok(Self::default()),
        };
        let mut stack = Self::new(registry, name, count.into())?;
        if let Some(Value::Short(meta)) = root.get("Damage") {
            stack = stack.with_metadata(*meta as u32);
        }
        if let Some(Value::Compound(properties)) = state.as_ref().and_then(|b| b.get("states")) {
            stack.item.block_runtime_id = registry
                .block_id_with_properties(name, properties)
                .context("missing item block state")?
                as i32;
        }
        if let Some(Value::Compound(mut tag)) = root.remove("tag") {
            if stack.max_durability().is_some()
                && let Some(Value::Short(damage)) = tag.get("Damage")
            {
                let damage = i32::from(*damage);
                if damage > 0 {
                    tag.insert("Damage".into(), Value::Int(damage));
                } else {
                    tag.remove("Damage");
                }
            }
            stack = stack.with_nbt(tag);
        }
        Ok(stack)
    }

    pub fn anvil_cost(&self) -> i32 {
        match self.nbt().get("RepairCost") {
            Some(Value::Int(v)) => *v,
            _ => 0,
        }
    }

    pub fn with_anvil_cost(mut self, cost: i32) -> Self {
        if cost <= 0 {
            self.item.nbt_data.remove("RepairCost");
        } else if self.max_durability().is_some() || self.vanilla_key() == "enchanted_book" {
            self.item
                .nbt_data
                .insert("RepairCost".into(), Value::Int(cost));
        }
        self
    }

    pub fn values(&self) -> Option<&Compound> {
        match self.nbt().get("cricketData") {
            Some(Value::Compound(v)) => Some(v),
            _ => None,
        }
    }

    pub fn value(&self, key: &str) -> Option<&Value> {
        self.values()?.get(key)
    }

    pub fn with_value(mut self, key: impl Into<String>, value: Option<Value>) -> Self {
        let mut data = self.values().cloned().unwrap_or_default();
        if let Some(value) = value {
            data.insert(key.into(), value);
        } else {
            data.remove(&key.into());
        }
        if data.is_empty() {
            self.item.nbt_data.remove("cricketData");
        } else {
            self.item
                .nbt_data
                .insert("cricketData".into(), Value::Compound(data));
        }
        self
    }
}
