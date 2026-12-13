use super::{
    Catalog, ENCHANTMENTS, Enchantment, PlayerInventory, Stack, Workstation,
    request::{Slot, Transaction},
};
use crate::registry::Registry;
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::Value,
    protocol::{
        EnchantmentInstance, EnchantmentOption, ItemEnchantments, PlayerEnchantOptions,
        constants::*,
    },
};

const PROVIDED: &str = "dragonfly:provided_enchanting_lapis";

struct Pcg(u128);

impl Pcg {
    fn new(seed: u64) -> Self {
        Self(u128::from(seed) * ((1u128 << 64) + 1))
    }

    fn next(&mut self) -> u64 {
        const MULTIPLIER: u128 = (2549297995355413924u128 << 64) | 4865540595714422341;
        const INCREMENT: u128 = (6364136223846793005u128 << 64) | 1442695040888963407;
        self.0 = self.0.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
        let hi = (self.0 >> 64) as u64;
        let mix = (hi ^ (hi >> 32)).wrapping_mul(0xda942042e4dd58b5);
        (mix ^ (mix >> 48)).wrapping_mul(self.0 as u64 | 1)
    }

    fn float(&mut self) -> f64 {
        const RANGE: u64 = 1 << 53;
        (self.next() & (RANGE - 1)) as f64 / RANGE as f64
    }

    fn below(&mut self, n: i32) -> i32 {
        let n = n as u64;
        if n.is_power_of_two() {
            return (self.next() & (n - 1)) as i32;
        }
        loop {
            let product = u128::from(self.next()) * u128::from(n);
            if product as u64 >= n.wrapping_neg() % n {
                return (product >> 64) as i32;
            }
        }
    }

    fn choose(&mut self, candidates: &mut Vec<(Enchantment, u16)>) -> (Enchantment, u16) {
        let mut value = self.below(
            candidates
                .iter()
                .map(|(enchant, _)| enchant.rarity.weight())
                .sum(),
        );
        let index = candidates
            .iter()
            .position(|(enchant, _)| {
                value -= enchant.rarity.weight();
                value < 0
            })
            .expect("nonempty weighted enchantments");
        candidates.remove(index)
    }

    fn select(
        &mut self,
        item: &Stack,
        value: i32,
        requirement: i32,
        mobs: bool,
    ) -> Vec<EnchantmentInstance> {
        let bonus = (self.float() + self.float() - 1.) * 0.15;
        let cost = requirement + 1 + self.below(value / 4 + 1) + self.below(value / 4 + 1);
        let mut cost = (f64::from(cost) + f64::from(cost) * bonus).round().max(1.) as i32;
        let mut available: Vec<_> = ENCHANTMENTS
            .iter()
            .copied()
            .filter(|e| !e.treasure(mobs) && e.accepts(item))
            .filter_map(|e| {
                let level = (1..=e.max_level).rev().find(|&n| {
                    e.cost(n)
                        .is_some_and(|(min, max)| (min..=max).contains(&cost))
                })?;
                Some((e, level))
            })
            .collect();
        let mut selected = Vec::new();
        while !available.is_empty() {
            let (enchantment, level) = self.choose(&mut available);
            selected.push(EnchantmentInstance {
                kind: enchantment.id as u8,
                level: level as u8,
            });
            if self.below(50) > cost {
                break;
            }
            available.retain(|(e, _)| enchantment.compatible_with(*e));
            cost /= 2;
        }
        selected
    }
}

impl Stack {
    pub fn enchantment_value(&self) -> Option<u8> {
        match self.vanilla_key() {
            "bow" | "crossbow" | "fishing_rod" | "book" => Some(1),
            _ => self
                .tool()
                .map(|p| p.enchantment_value)
                .or_else(|| self.armour().map(|p| p.enchantment_value)),
        }
    }

    pub fn provided_lapis(&self) -> bool {
        self.value(PROVIDED).is_some()
    }

    pub fn enchanting_options(
        &self,
        seed: u64,
        bookshelves: u8,
        mobs: bool,
    ) -> PlayerEnchantOptions {
        let Some(value) = self.enchantment_value() else {
            return PlayerEnchantOptions::default();
        };
        if self.enchantments().next().is_some() {
            return PlayerEnchantOptions::default();
        }
        let shelves = i32::from(bookshelves.min(15));
        let mut rng = Pcg::new(seed);
        let base = rng.below(8) + 1 + shelves / 2 + rng.below(shelves + 1);
        let mut options = Vec::new();
        for (slot, cost) in [(base / 3).max(1), base * 2 / 3 + 1, base.max(shelves * 2)]
            .into_iter()
            .enumerate()
        {
            let selected = rng.select(self, value.into(), cost, mobs);
            if selected.is_empty() {
                continue;
            }
            let name = Enchantment::by_id(selected[0].kind.into())
                .expect("registered enchantment")
                .name;
            options.push(EnchantmentOption {
                cost: cost as u8,
                recipe_network_id: slot as u32,
                name: name.to_owned(),
                enchantments: ItemEnchantments {
                    slot: slot as i32,
                    enchantments: [vec![], selected, vec![]],
                },
            });
        }
        PlayerEnchantOptions { options }
    }
}

impl PlayerInventory {
    pub fn open_enchanting(
        &mut self,
        registry: &Registry,
        seed: u64,
        bookshelves: u8,
        provided: bool,
    ) -> Result<()> {
        self.close_crafting();
        self.workstation = Workstation::EnchantingTable { seed, bookshelves };
        if provided {
            self.ui.set_item(
                15,
                Stack::new(registry, "lapis_lazuli", 3)?.with_value(PROVIDED, Some(Value::Byte(1))),
            )?;
        }
        Ok(())
    }

    pub fn enchanting_options(&self) -> PlayerEnchantOptions {
        if let Workstation::EnchantingTable { seed, bookshelves } = self.workstation {
            self.ui.slots()[14].enchanting_options(seed, bookshelves, false)
        } else {
            PlayerEnchantOptions::default()
        }
    }
}

impl Transaction<'_> {
    pub(super) fn enchant(
        &mut self,
        catalog: &Catalog,
        recipe_id: u32,
        creative: bool,
        seed: u64,
        bookshelves: u8,
    ) -> Result<()> {
        let input_slot = Slot::new(CONTAINER_ENCHANTING_INPUT, 14);
        let mut item = self.read(input_slot)?.clone();
        ensure!(item.count() == 1, "enchanting requires a single item");
        let offer = item
            .enchanting_options(seed, bookshelves, false)
            .options
            .into_iter()
            .find(|o| o.recipe_network_id == recipe_id)
            .context("missing enchantment offer")?;
        if !creative {
            let level = self.experience.level();
            let cost = recipe_id as u16 + 1;
            ensure!(
                level >= i32::from(cost) && level >= i32::from(offer.cost),
                "not enough levels"
            );
            let slot = Slot::new(CONTAINER_ENCHANTING_MATERIAL, 15);
            let mut lapis = self.read(slot)?.clone();
            ensure!(
                lapis.vanilla_key() == "lapis_lazuli" && lapis.count() >= cost,
                "not enough lapis"
            );
            if !lapis.provided_lapis() {
                lapis.decrement(cost);
            }
            self.set(slot, lapis)?;
            self.experience.set_level(level - i32::from(cost));
        }
        if item.vanilla_key() == "book" {
            item = catalog
                .enchanted_book
                .as_ref()
                .context("missing enchanted book")?
                .with_count(1)
                .with_nbt(item.nbt().clone());
        }
        for e in &offer.enchantments.enchantments[1] {
            item = item.with_forced_enchantment(e.kind.into(), e.level.into())?;
        }
        self.set(input_slot, Stack::default())?;
        self.produce(vec![item])
    }

    pub(super) fn beacon(&mut self, primary: i32, secondary: i32) -> Result<()> {
        let Workstation::Beacon { level } = self.player.workstation else {
            anyhow::bail!("beacon is not open")
        };
        let slot = Slot::new(CONTAINER_BEACON_PAYMENT, 27);
        let payment = self.read(slot)?;
        ensure!(
            matches!(
                payment.vanilla_key(),
                "diamond" | "emerald" | "gold_ingot" | "iron_ingot" | "netherite_ingot"
            ),
            "invalid beacon payment"
        );
        let allowed = |effect| match effect {
            0 => true,
            1 | 3 => level >= 1,
            8 | 11 => level >= 2,
            5 => level >= 3,
            10 => level >= 4,
            _ => false,
        };
        ensure!(
            allowed(primary) && (secondary == 0 || level >= 4 && allowed(secondary)),
            "invalid beacon effects"
        );
        self.set(slot, Stack::default())?;
        self.beacon_effects = Some((primary, secondary));
        Ok(())
    }
}
