use super::{
    Catalog, Enchantment, Rarity, Stack, Workstation,
    request::{Slot, Transaction},
};
use anyhow::{Context, Result, ensure};
use rustytunnel::{nbt::Value, protocol::constants::*};

impl Rarity {
    pub const fn cost(self) -> i32 {
        match self {
            Self::Common => 1,
            Self::Uncommon => 2,
            Self::Rare => 4,
            Self::VeryRare => 8,
        }
    }

    pub const fn weight(self) -> i32 {
        match self {
            Self::Common => 10,
            Self::Uncommon => 5,
            Self::Rare => 2,
            Self::VeryRare => 1,
        }
    }
}

impl Stack {
    pub fn with_durability(self, durability: i32) -> Self {
        match self.max_durability() {
            None => self,
            Some(_) if durability <= 0 => Self::default(),
            Some(max) => self.with_damage((max - durability).max(0)),
        }
    }

    pub fn repairable_by(&self, material: &Self) -> bool {
        if self.max_durability().is_none() || material.is_empty() {
            return false;
        }
        let m = material.vanilla_key();
        let key = self.vanilla_key();
        match key.split('_').next().unwrap_or_default() {
            "elytra" => m == "phantom_membrane",
            "turtle" => m == "turtle_scute",
            "wooden" => m.ends_with("_planks"),
            "stone" => m == "cobblestone",
            "leather" => m == "leather",
            "chainmail" | "iron" => m == "iron_ingot",
            "copper" => m == "copper_ingot",
            "golden" => m == "gold_ingot",
            "diamond" => m == "diamond",
            "netherite" => m == "netherite_ingot",
            _ => false,
        }
    }

    fn combine_durability(&self, other: &Self, percent: i32) -> Result<Self> {
        ensure!(
            self.item().item_type == other.item().item_type,
            "incompatible items"
        );
        let max = self.max_durability().context("item cannot be repaired")?;
        let sum =
            self.durability().unwrap_or(0) + other.durability().unwrap_or(0) + max * percent / 100;
        Ok(self.clone().with_durability(sum))
    }

    pub fn anvil_result(&self, material: &Stack, name: Option<&str>) -> Result<AnvilResult> {
        ensure!(!self.is_empty(), "anvil requires input");
        let mut item = self.clone();
        let mut action_cost = 0;
        let mut consumed = 0;
        if self.repairable_by(material) {
            let per_item = self.max_durability().context("not repairable")? / 4;
            ensure!(self.damage() > 0, "item does not need repair");
            while item.damage() > 0 && consumed < material.count() {
                let damage = item.damage() - per_item;
                item = item.with_damage(damage);
                consumed += 1;
            }
            action_cost = i32::from(consumed);
        } else if !material.is_empty() {
            consumed = material.count();
            let book = material.vanilla_key() == "enchanted_book"
                && material.enchantments().next().is_some();
            if !book {
                item = self.combine_durability(material, 12)?;
                if item.damage() < self.damage() {
                    action_cost += 2;
                }
            }
            let mut compatible = false;
            for (id, level) in material.enchantments() {
                let enchantment = *Enchantment::by_id(id).context("unknown enchantment")?;
                let conflicts = self
                    .enchantments()
                    .filter_map(|(k, _)| Enchantment::by_id(k))
                    .filter(|other| !enchantment.compatible_with(**other))
                    .count();
                action_cost += i32::try_from(conflicts)?;
                if conflicts > 0 || !enchantment.accepts(self) {
                    continue;
                }
                compatible = true;
                let old_level = self.enchantment(id);
                if old_level > level || (old_level == level && level >= enchantment.max_level) {
                    continue;
                }
                let level = level + u16::from(old_level == level);
                let mut multiplier = enchantment.rarity.cost();
                if book {
                    multiplier = (multiplier / 2).max(1);
                }
                action_cost += multiplier * i32::from(level - old_level);
                if self.count() > 1 {
                    action_cost = 40;
                }
                item = item.with_forced_enchantment(id, level)?;
            }
            ensure!(
                self.max_durability().is_some() || compatible,
                "no compatible enchantments"
            );
        }
        let rename_only = action_cost == 0 && name.is_some();
        if let Some(name) = name {
            item = item.with_custom_name(name);
            action_cost += 1;
        }
        let mut cost = self
            .anvil_cost()
            .saturating_add(material.anvil_cost())
            .saturating_add(action_cost);
        ensure!(cost > 0, "empty anvil operation");
        let mut penalty = self.anvil_cost().max(material.anvil_cost());
        if rename_only {
            cost = cost.min(39);
        } else {
            penalty = penalty.saturating_mul(2).saturating_add(1);
        }
        Ok(AnvilResult {
            item: item.with_anvil_cost(penalty),
            cost,
            consumed,
        })
    }
}

#[derive(Clone, Debug)]
pub struct AnvilResult {
    pub item: Stack,
    pub cost: i32,
    pub consumed: u16,
}

impl Transaction<'_> {
    pub(super) fn anvil(&mut self, name: Option<&str>, creative: bool) -> Result<()> {
        ensure!(
            self.player.workstation == Workstation::Anvil,
            "anvil is not open"
        );
        let input = Slot::new(CONTAINER_ANVIL_INPUT, 1);
        let material = Slot::new(CONTAINER_ANVIL_MATERIAL, 2);
        let mut stack = self.read(material)?.clone();
        let result = self.read(input)?.anvil_result(&stack, name)?;
        if !creative {
            let level = self.experience.level();
            ensure!(
                result.cost < 40 && result.cost <= level,
                "insufficient levels"
            );
            self.experience.set_level(level - result.cost);
        }
        stack.decrement(result.consumed);
        self.set(input, Stack::default())?;
        self.set(material, stack)?;
        self.produce(vec![result.item])
    }

    pub(super) fn grindstone(&mut self, catalog: &Catalog) -> Result<()> {
        ensure!(
            self.player.workstation == Workstation::Grindstone,
            "grindstone is not open"
        );
        let first = Slot::new(CONTAINER_GRINDSTONE_INPUT, 16);
        let second = Slot::new(CONTAINER_GRINDSTONE_ADDITIONAL, 17);
        let a = self.read(first)?;
        let b = self.read(second)?;
        ensure!(
            a.count() <= 1 && b.count() <= 1 && !(a.is_empty() && b.is_empty()),
            "invalid grindstone input"
        );
        let mut result = if a.is_empty() {
            b.clone()
        } else if b.is_empty() {
            a.clone()
        } else {
            let mut item = a.combine_durability(b, 5)?;
            for (id, level) in b.enchantments() {
                item = item.with_forced_enchantment(id, level)?;
            }
            item
        };
        let mut xp = 0i32;
        if let Some(Value::List(ench)) = result.item.nbt_data.get_mut("ench") {
            ench.retain(|entry| {
                let Value::Compound(data) = entry else {
                    return false;
                };
                let Some(Value::Short(id)) = data.get("id") else {
                    return false;
                };
                if *id == 28 {
                    return true;
                }
                if let Some(Value::Short(level)) = data.get("lvl")
                    && let Some((min, _)) =
                        Enchantment::by_id(*id).and_then(|e| e.cost(*level as u16))
                {
                    xp = xp.saturating_add(min);
                }
                false
            });
            if ench.is_empty() {
                result.item.nbt_data.remove("ench");
                if result.vanilla_key() == "enchanted_book" {
                    result = catalog
                        .book
                        .as_ref()
                        .context("book unavailable")?
                        .with_count(1)
                        .with_nbt(result.item.nbt_data);
                }
            }
        }
        if xp > 0 {
            let min = (i64::from(xp) + 1) / 2;
            self.experience.add(min + rand::random_range(0..min));
        }
        self.set(first, Stack::default())?;
        self.set(second, Stack::default())?;
        self.produce(vec![result.with_anvil_cost(0)])
    }
}
