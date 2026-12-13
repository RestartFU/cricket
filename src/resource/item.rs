use super::{Texture, identifier_path};
use crate::registry::RegistryBuilder;
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::{
        ItemEntry,
        constants::{ITEM_ENTRY_VERSION_DATA_DRIVEN, ITEM_ENTRY_VERSION_NONE},
    },
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Category {
    Construction = 1,
    Nature = 2,
    Equipment = 3,
    Items = 4,
}

impl Category {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Construction => "construction",
            Self::Nature => "nature",
            Self::Equipment => "equipment",
            Self::Items => "items",
        }
    }
}

pub(super) fn group_name(group: &str) -> String {
    if group.is_empty() || group.starts_with("itemGroup.name.") {
        group.to_owned()
    } else {
        format!("itemGroup.name.{group}")
    }
}

pub(super) fn object<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArmourSlot {
    Head,
    Chest,
    Legs,
    Feet,
}

#[derive(Clone, Debug)]
pub struct CustomItem {
    pub identifier: String,
    pub name: String,
    pub texture: Texture,
    pub category: Category,
    pub group: String,
    pub max_count: u8,
    pub properties: Compound,
    pub components: Compound,
}

impl CustomItem {
    pub fn new(identifier: impl Into<String>, name: impl Into<String>, texture: Texture) -> Self {
        Self {
            identifier: identifier.into(),
            name: name.into(),
            texture,
            category: Category::Items,
            group: String::new(),
            max_count: 64,
            properties: Compound::new(),
            components: Compound::new(),
        }
    }

    pub fn armour(&mut self, slot: ArmourSlot, protection: i32) -> &mut Self {
        let slot = match slot {
            ArmourSlot::Head => "slot.armor.head",
            ArmourSlot::Chest => "slot.armor.chest",
            ArmourSlot::Legs => "slot.armor.legs",
            ArmourSlot::Feet => "slot.armor.feet",
        };
        self.components.insert(
            "minecraft:armor".into(),
            object([("protection", Value::Int(protection))]),
        );
        self.components.insert(
            "minecraft:wearable".into(),
            object([("slot", Value::String(slot.into()))]),
        );
        self
    }

    pub fn consumable(&mut self, duration: Duration, always: bool, drink: bool) -> &mut Self {
        self.properties.insert(
            "use_duration".into(),
            Value::Int((duration.as_secs_f64() * 20.) as i32),
        );
        self.properties.insert(
            "use_animation".into(),
            Value::Int(if drink { 2 } else { 1 }),
        );
        self.components.insert(
            "minecraft:food".into(),
            object([("can_always_eat", Value::Byte(always.into()))]),
        );
        self
    }

    pub fn cooldown(&mut self, duration: Duration) -> &mut Self {
        let name = self
            .identifier
            .split_once(':')
            .map_or(self.identifier.as_str(), |(_, v)| v);
        self.components.insert(
            "minecraft:cooldown".into(),
            object([
                ("category", Value::String(name.into())),
                ("duration", Value::Float(duration.as_secs_f32())),
            ]),
        );
        self
    }

    pub fn durability(&mut self, maximum: i32) -> &mut Self {
        self.components.insert(
            "minecraft:durability".into(),
            object([("max_durability", Value::Int(maximum))]),
        );
        self
    }

    pub fn throwable(&mut self, swing: bool) -> &mut Self {
        self.components.insert(
            "minecraft:projectile".into(),
            object([
                (
                    "projectile_entity",
                    Value::String("minecraft:snowball<>".into()),
                ),
                ("minimum_critical_power", Value::Float(0.)),
            ]),
        );
        self.components.insert(
            "minecraft:throwable".into(),
            object([("do_swing_animation", Value::Byte(swing.into()))]),
        );
        self
    }

    pub fn attack_damage(&mut self, damage: i32) -> &mut Self {
        self.properties.insert("damage".into(), Value::Int(damage));
        self
    }

    pub fn allow_off_hand(&mut self, allowed: bool) -> &mut Self {
        self.properties
            .insert("allow_off_hand".into(), Value::Byte(allowed.into()));
        self
    }

    pub fn glint(&mut self, enabled: bool) -> &mut Self {
        self.properties
            .insert("foil".into(), Value::Byte(enabled.into()));
        self
    }

    pub fn hand_equipped(&mut self, enabled: bool) -> &mut Self {
        self.properties
            .insert("hand_equipped".into(), Value::Byte(enabled.into()));
        self
    }

    pub fn data(&self) -> Result<Compound> {
        identifier_path(&self.identifier)?;
        ensure!(self.max_count > 0, "empty stack limit");
        let mut fields = self.properties.clone();
        let textures = object([("default", Value::String(self.identifier.clone()))]);
        fields.insert("minecraft:icon".into(), object([("textures", textures)]));
        fields.insert(
            "creative_group".into(),
            Value::String(group_name(&self.group)),
        );
        fields.insert("creative_category".into(), Value::Int(self.category as i32));
        fields.insert("max_stack_size".into(), Value::Int(self.max_count.into()));
        let mut components = self.components.clone();
        components.insert("item_properties".into(), Value::Compound(fields));
        components.insert(
            "minecraft:display_name".into(),
            object([("value", Value::String(self.name.clone()))]),
        );
        Ok(Compound::from([(
            "components".into(),
            Value::Compound(components),
        )]))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RegisteredItem {
    pub category: Category,
    pub group: String,
    pub max_count: u8,
}

impl RegistryBuilder {
    pub fn register_item(&mut self, item: CustomItem) -> Result<i16> {
        ensure!(
            !self
                .items
                .iter()
                .any(|existing| existing.name == item.identifier),
            "duplicate item {}",
            item.identifier
        );
        let start = i16::try_from(self.items.len().max(1))?;
        let runtime_id = (start..=i16::MAX)
            .find(|&id| !self.items.iter().any(|entry| entry.runtime_id == id))
            .context("item runtime IDs exhausted")?;
        let block = self.blocks.iter_mut().find(|b| b.name == item.identifier);
        let data = item.data()?;
        let entry = ItemEntry {
            name: item.identifier.clone(),
            runtime_id,
            component_based: block.is_none(),
            version: if block.is_some() {
                ITEM_ENTRY_VERSION_NONE
            } else {
                ITEM_ENTRY_VERSION_DATA_DRIVEN
            },
            data,
        };
        self.resources
            .add_item(&item.identifier, item.name, item.texture)?;
        if let Some(block) = block {
            block.properties.insert(
                "menu_category".into(),
                super::block::menu_category(item.category, &item.group),
            );
        }
        self.resources.registered.insert(
            item.identifier,
            RegisteredItem {
                category: item.category,
                group: group_name(&item.group),
                max_count: item.max_count,
            },
        );
        self.items.push(entry);
        Ok(runtime_id)
    }
}
