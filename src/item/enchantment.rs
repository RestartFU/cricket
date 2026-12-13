use super::Stack;
use crate::registry::Registry;
use anyhow::{Result, ensure};
use rustytunnel::nbt::{Compound, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rarity {
    Common,
    Uncommon,
    Rare,
    VeryRare,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Enchantment {
    pub id: i16,
    pub name: &'static str,
    pub max_level: u16,
    pub rarity: Rarity,
}

impl Enchantment {
    const fn new(id: i16, name: &'static str, max_level: u16, rarity: Rarity) -> Self {
        Self {
            id,
            name,
            max_level,
            rarity,
        }
    }

    pub fn by_id(id: i16) -> Option<&'static Self> {
        ENCHANTMENTS.iter().find(|e| e.id == id)
    }

    pub fn treasure(self, mobs_enabled: bool) -> bool {
        match self.id {
            26 | 28 | 36 | 37 => true,
            10 | 11 | 14 => !mobs_enabled,
            _ => false,
        }
    }

    pub fn compatible_with(self, other: Self) -> bool {
        if self.id == other.id {
            return true;
        }
        !matches!(
            (self.id, other.id),
            (0 | 1 | 3 | 4, 0 | 1 | 3 | 4)
                | (9..=11, 9..=11)
                | (16 | 18, 16 | 18)
                | (22 | 26, 22 | 26)
                | (33 | 34, 33 | 34)
        )
    }

    pub fn accepts(self, item: &Stack) -> bool {
        let key = item.vanilla_key();
        if matches!(key, "book" | "enchanted_book") {
            return true;
        }
        match self.id {
            0 | 1 | 3..=5 => item.armour().is_some(),
            2 | 7 | 36 => key.ends_with("_boots"),
            6 | 8 => key.ends_with("_helmet"),
            9..=11 => key.ends_with("_sword") || key.ends_with("_axe"),
            12..=14 => key.ends_with("_sword"),
            15 | 16 => key == "shears" || item.tool().is_some() && !key.ends_with("_sword"),
            17 | 26 => item.max_durability().is_some(),
            18 => item.tool().is_some() && !key.ends_with("_sword"),
            19..=22 => key == "bow",
            23 | 24 => key == "fishing_rod",
            28 => item.max_durability().is_some() || matches!(key, "compass" | "recovery_compass"),
            33..=35 => key == "crossbow",
            37 => key.ends_with("_leggings"),
            _ => false,
        }
    }

    pub fn cost(self, level: u16) -> Option<(i32, i32)> {
        if level == 0 || level > self.max_level {
            return None;
        }
        let l = i32::from(level);
        let n = l - 1;
        let (minimum, spread) = match self.id {
            0 => (1 + 11 * n, 11),
            1 => (10 + 8 * n, 8),
            2 => (5 + 6 * n, 6),
            3 => (5 + 8 * n, 8),
            4 => (3 + 6 * n, 6),
            5 | 13 => (10 + 20 * n, 50),
            6 => (10 * l, 30),
            7 | 36 => (10 * l, 15),
            8 => (1, 40),
            9 => (1 + 11 * n, 20),
            10 | 11 => (5 + 8 * n, 20),
            12 => (5 + 20 * n, 50),
            14 | 23 | 24 => (15 + 9 * n, 50),
            15 => (1 + 10 * n, 50),
            16 => (15, 50),
            17 => (5 + 8 * n, 50),
            18 => (15 + 9 * n, 50 + l),
            19 => (1 + 10 * n, 15),
            20 => (12 + 20 * n, 25),
            21 | 22 | 33 => (20, 30),
            26 | 37 => (25 * l, 50),
            28 => (25, 25),
            34 => return Some((1 + 10 * n, 50)),
            35 => return Some((12 + 20 * n, 50)),
            _ => return None,
        };
        Some((minimum, minimum + spread))
    }
}

impl Stack {
    pub fn enchantments(&self) -> impl Iterator<Item = (i16, u16)> + '_ {
        let values = match self.nbt().get("ench") {
            Some(Value::List(values)) => values.as_slice(),
            _ => &[],
        };
        values.iter().filter_map(|v| {
            let Value::Compound(c) = v else { return None };
            let Value::Short(id) = c.get("id")? else {
                return None;
            };
            let Value::Short(level) = c.get("lvl")? else {
                return None;
            };
            Some((*id, (*level).max(1) as u16))
        })
    }

    pub fn enchantment(&self, id: i16) -> u16 {
        self.enchantments()
            .find_map(|(key, lvl)| (key == id).then_some(lvl))
            .unwrap_or(0)
    }

    pub fn glint(&self) -> bool {
        matches!(self.nbt().get("ench"), Some(Value::List(_)))
    }

    pub fn with_glint(mut self, show: bool) -> Self {
        if show {
            self.item
                .nbt_data
                .entry("ench".into())
                .or_insert_with(|| Value::List(vec![]));
        } else if self.enchantments().next().is_none() {
            self.item.nbt_data.remove("ench");
        }
        self
    }

    pub fn with_enchantment(
        mut self,
        registry: &Registry,
        kind: Enchantment,
        level: u16,
    ) -> Result<Self> {
        ensure!(kind.accepts(&self), "incompatible enchantment");
        ensure!(
            self.enchantments()
                .filter_map(|(id, _)| Enchantment::by_id(id))
                .all(|other| kind.compatible_with(*other)),
            "conflicting enchantment"
        );
        if self.vanilla_key() == "book" {
            let mut book = Self::new(registry, "enchanted_book", self.count())?;
            book.item.nbt_data = self.item.nbt_data;
            self = book;
        }
        self.with_forced_enchantment(kind.id, level)
    }

    pub fn with_forced_enchantment(mut self, id: i16, level: u16) -> Result<Self> {
        ensure!(
            !self.is_empty() && level > 0 && level <= i16::MAX as u16,
            "invalid enchantment level or empty stack"
        );
        let mut enchantments = BTreeMap::from_iter(self.enchantments());
        enchantments.insert(id, level);
        let values = enchantments
            .into_iter()
            .map(|(key, lvl)| {
                Value::Compound(Compound::from([
                    ("id".into(), Value::Short(key)),
                    ("lvl".into(), Value::Short(lvl as i16)),
                ]))
            })
            .collect();
        self.item
            .nbt_data
            .insert("ench".into(), Value::List(values));
        Ok(self)
    }

    pub fn without_enchantment(mut self, registry: &Registry, id: i16) -> Result<Self> {
        if let Some(Value::List(entries)) = self.item.nbt_data.get_mut("ench") {
            entries.retain(
                |e| !matches!(e,Value::Compound(c) if c.get("id")==Some(&Value::Short(id))),
            );
            if entries.is_empty() {
                self.item.nbt_data.remove("ench");
                if self.vanilla_key() == "enchanted_book" {
                    let mut book = Self::new(registry, "book", self.count())?;
                    book.item.nbt_data = self.item.nbt_data;
                    self = book;
                }
            }
        }
        Ok(self)
    }
}
pub const ENCHANTMENTS: &[Enchantment] = &[
    Enchantment::new(0, "Protection", 4, Rarity::Common),
    Enchantment::new(1, "Fire Protection", 4, Rarity::Uncommon),
    Enchantment::new(2, "Feather Falling", 4, Rarity::Uncommon),
    Enchantment::new(3, "Blast Protection", 4, Rarity::Rare),
    Enchantment::new(4, "Projectile Protection", 4, Rarity::Uncommon),
    Enchantment::new(5, "Thorns", 3, Rarity::VeryRare),
    Enchantment::new(6, "Respiration", 3, Rarity::Rare),
    Enchantment::new(7, "Depth Strider", 3, Rarity::Rare),
    Enchantment::new(8, "Aqua Affinity", 1, Rarity::Rare),
    Enchantment::new(9, "Sharpness", 5, Rarity::Common),
    Enchantment::new(10, "Smite", 5, Rarity::Uncommon),
    Enchantment::new(11, "Bane of Arthropods", 5, Rarity::Uncommon),
    Enchantment::new(12, "Knockback", 2, Rarity::Uncommon),
    Enchantment::new(13, "Fire Aspect", 2, Rarity::Rare),
    Enchantment::new(14, "Looting", 3, Rarity::Rare),
    Enchantment::new(15, "Efficiency", 5, Rarity::Common),
    Enchantment::new(16, "Silk Touch", 1, Rarity::VeryRare),
    Enchantment::new(17, "Unbreaking", 3, Rarity::Uncommon),
    Enchantment::new(18, "Fortune", 3, Rarity::Rare),
    Enchantment::new(19, "Power", 5, Rarity::Common),
    Enchantment::new(20, "Punch", 2, Rarity::Rare),
    Enchantment::new(21, "Flame", 1, Rarity::Rare),
    Enchantment::new(22, "Infinity", 1, Rarity::VeryRare),
    Enchantment::new(23, "Luck of the Sea", 3, Rarity::Rare),
    Enchantment::new(24, "Lure", 3, Rarity::Rare),
    Enchantment::new(26, "Mending", 1, Rarity::Rare),
    Enchantment::new(28, "Curse of Vanishing", 1, Rarity::VeryRare),
    Enchantment::new(33, "Multishot", 1, Rarity::Rare),
    Enchantment::new(34, "Piercing", 4, Rarity::Common),
    Enchantment::new(35, "Quick Charge", 3, Rarity::Uncommon),
    Enchantment::new(36, "Soul Speed", 3, Rarity::VeryRare),
    Enchantment::new(37, "Swift Sneak", 3, Rarity::VeryRare),
];
