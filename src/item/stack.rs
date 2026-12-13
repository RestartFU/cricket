use crate::registry::Registry;
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::{ItemInstance, ItemStack, ItemType, Wire},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::{
    LazyLock,
    atomic::{AtomicI32, Ordering},
};

pub(super) fn capacity(name: &str, metadata: i16) -> Option<u16> {
    static ITEMS: LazyLock<Vec<(&'static str, i16, u16)>> = LazyLock::new(|| {
        let mut items: Vec<(&str, i16, u16)> =
            serde_json::from_slice(include_bytes!("../../data/implemented_items.json"))
                .expect("invalid item definitions");
        items.sort_unstable();
        items
    });
    let i = ITEMS
        .binary_search_by(|&(item, meta, _)| (item, meta).cmp(&(name, metadata)))
        .ok()?;
    Some(ITEMS[i].2)
}

#[derive(Clone, Debug, Default)]
pub struct Stack {
    id: i32,
    name: String,
    limit: Option<u8>,
    pub(super) item: ItemStack,
}

fn next_id() -> i32 {
    static NEXT: AtomicI32 = AtomicI32::new(1);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed) & i32::MAX;
        if id > 0 {
            return id;
        }
    }
}

impl Stack {
    pub fn new(registry: &Registry, name: &str, count: u16) -> Result<Self> {
        let name = if name.contains(':') {
            name.to_owned()
        } else {
            format!("minecraft:{name}")
        };
        if count == 0 || name == "minecraft:air" {
            return Ok(Self::default());
        }
        let network_id = registry
            .item_id(&name)
            .with_context(|| format!("unknown item {name}"))?;
        let block_runtime_id = registry.block_id(&name).unwrap_or_default() as i32;
        let limit = registry
            .resources
            .registered
            .get(&name)
            .map(|item| item.max_count);
        Ok(Self::from_parts(
            name,
            limit,
            ItemStack {
                item_type: ItemType {
                    network_id,
                    metadata_value: 0,
                },
                block_runtime_id,
                count,
                ..Default::default()
            },
        ))
    }

    pub fn from_item(registry: &Registry, item: ItemStack) -> Result<Self> {
        if item.count == 0 || item.item_type.network_id == 0 {
            return Ok(Self::default());
        }
        let name = registry
            .item_name(item.item_type.network_id)
            .context("unknown item ID")?;
        let limit = registry
            .resources
            .registered
            .get(name)
            .map(|item| item.max_count);
        Ok(Self::from_parts(name.to_owned(), limit, item))
    }

    pub(super) fn from_parts(name: String, limit: Option<u8>, item: ItemStack) -> Self {
        if item.count == 0 || item.item_type.network_id == 0 {
            return Self::default();
        }
        Self {
            id: next_id(),
            limit,
            name,
            item,
        }
    }

    pub fn name(&self) -> &str {
        if self.is_empty() {
            "minecraft:air"
        } else {
            &self.name
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    pub fn count(&self) -> u16 {
        self.item.count
    }

    pub fn max_count(&self) -> u16 {
        self.limit
            .map(u16::from)
            .or_else(|| capacity(self.name(), self.metadata() as i16))
            .or_else(|| capacity(self.name(), 0))
            .unwrap_or(64)
    }

    pub fn id(&self) -> i32 {
        self.id
    }

    pub fn metadata(&self) -> u32 {
        self.item.item_type.metadata_value
    }
    pub fn nbt(&self) -> &Compound {
        &self.item.nbt_data
    }
    pub fn item(&self) -> &ItemStack {
        &self.item
    }
    pub fn instance(&self) -> ItemInstance {
        let mut stack = self.item.clone();
        if self.max_durability().is_some() {
            stack
                .nbt_data
                .insert("Damage".into(), Value::Int(self.damage()));
        }
        ItemInstance {
            stack_network_id: self.id,
            stack,
        }
    }

    pub fn with_metadata(mut self, meta: u32) -> Self {
        self.item.item_type.metadata_value = meta;
        self
    }

    pub fn with_nbt(mut self, nbt: Compound) -> Self {
        self.item.nbt_data = nbt;
        self
    }

    pub fn with_custom_name(mut self, name: impl Into<String>) -> Self {
        let mut display = self.display().cloned().unwrap_or_default();
        let name = name.into();
        if name.is_empty() {
            display.remove("Name");
        } else {
            display.insert("Name".into(), Value::String(name));
        }
        self.set_display(display);
        self
    }

    pub fn with_lore(mut self, lines: Vec<String>) -> Self {
        let mut display = self.display().cloned().unwrap_or_default();
        if lines.is_empty() {
            display.remove("Lore");
        } else {
            display.insert(
                "Lore".into(),
                Value::List(lines.into_iter().map(Value::String).collect()),
            );
        }
        self.set_display(display);
        self
    }

    pub fn lore(&self) -> impl Iterator<Item = &str> {
        let values = match self.display().and_then(|d| d.get("Lore")) {
            Some(Value::List(lines)) => lines.as_slice(),
            _ => &[],
        };
        values.iter().filter_map(|value| match value {
            Value::String(line) => Some(line.as_str()),
            _ => None,
        })
    }

    fn display(&self) -> Option<&Compound> {
        match self.nbt().get("display") {
            Some(Value::Compound(v)) => Some(v),
            _ => None,
        }
    }

    fn set_display(&mut self, display: Compound) {
        if display.is_empty() {
            self.item.nbt_data.remove("display");
        } else {
            self.item
                .nbt_data
                .insert("display".into(), Value::Compound(display));
        }
    }

    pub fn custom_name(&self) -> &str {
        match self.display().and_then(|v| v.get("Name")) {
            Some(Value::String(v)) => v,
            _ => "",
        }
    }

    pub fn damage(&self) -> i32 {
        match self.nbt().get("Damage") {
            Some(Value::Int(v)) => *v,
            Some(Value::Short(v)) => i32::from(*v),
            _ => 0,
        }
    }

    pub fn with_damage(mut self, damage: i32) -> Self {
        if damage <= 0 {
            self.item.nbt_data.remove("Damage");
        } else {
            self.item
                .nbt_data
                .insert("Damage".into(), Value::Int(damage));
        }
        self
    }

    pub fn comparable(&self, other: &Self) -> bool {
        self.is_empty()
            || other.is_empty()
            || self.name == other.name
                && self.item.item_type == other.item.item_type
                && self.item.block_runtime_id == other.item.block_runtime_id
                && self.item.can_be_placed_on == other.item.can_be_placed_on
                && self.item.can_break == other.item.can_break
                && self
                    .nbt()
                    .iter()
                    .filter(|(k, _)| k.as_str() != "Damage")
                    .eq(other.nbt().iter().filter(|(k, _)| k.as_str() != "Damage"))
    }

    pub fn with_count(&self, count: u16) -> Self {
        if self.is_empty() || count == 0 {
            return Self::default();
        }
        let mut result = self.clone();
        result.item.count = count;
        result.id = next_id();
        result
    }

    pub fn grow(&self, amount: i32) -> Self {
        self.with_count(
            i32::from(self.count())
                .saturating_add(amount)
                .clamp(0, i32::from(u16::MAX)) as u16,
        )
    }

    pub fn decrement(&mut self, count: u16) -> u16 {
        let removed = count.min(self.count());
        if removed > 0 {
            *self = self.with_count(self.count() - removed);
        }
        removed
    }

    pub fn add_stack(&mut self, source: &mut Self) -> u16 {
        if source.is_empty() || !self.comparable(source) {
            return 0;
        }
        let target = if self.is_empty() { &*source } else { &*self };
        let amount = target
            .max_count()
            .saturating_sub(self.count())
            .min(source.count());
        if amount > 0 {
            *self = target.with_count(self.count() + amount);
            source.decrement(amount);
        }
        amount
    }

    pub(super) fn transfer(&mut self, source: &mut Self, count: u16) -> Result<()> {
        ensure!(
            count > 0 && count <= source.count(),
            "invalid transfer amount"
        );
        let mut part = source.with_count(count);
        ensure!(
            self.add_stack(&mut part) == count,
            "incompatible or full destination"
        );
        source.decrement(count);
        Ok(())
    }
}

impl PartialEq for Stack {
    fn eq(&self, other: &Self) -> bool {
        self.count() == other.count() && self.comparable(other) && self.damage() == other.damage()
    }
}

impl Serialize for Stack {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.is_empty() {
            return serializer.serialize_none();
        }
        let bytes = self.item.encode().map_err(serde::ser::Error::custom)?;
        serializer.serialize_some(&(&self.name, bytes, self.item.blocking_tick, self.limit))
    }
}

impl<'de> Deserialize<'de> for Stack {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Saved(String, Vec<u8>, i64, #[serde(default)] Option<u8>);
        let Some(Saved(name, bytes, tick, limit)) = Option::<Saved>::deserialize(deserializer)?
        else {
            return Ok(Self::default());
        };
        let mut item = ItemStack::decode(&bytes).map_err(serde::de::Error::custom)?;
        item.blocking_tick = tick;
        if limit == Some(0) {
            return Err(serde::de::Error::custom("invalid item stack limit"));
        }
        Ok(Self::from_parts(name, limit, item))
    }
}
