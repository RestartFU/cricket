use super::Stack;
use crate::registry::Registry;
use anyhow::Result;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Smelter {
    Furnace,
    BlastFurnace,
    Smoker,
}

#[derive(Clone, Debug)]
pub struct SmeltInfo {
    pub product: Stack,
    pub experience: f64,
    pub food: bool,
    pub ores: bool,
}

#[derive(Clone, Debug)]
pub struct FuelInfo {
    pub ticks: i32,
    pub residue: Stack,
}

type Recipe = (&'static str, i16, &'static str, i16, u16, f64, bool, bool);
type Fuel = (&'static str, i16, i32, &'static str, i16);
static RECIPES: LazyLock<Vec<Recipe>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/smelting.json"))
        .expect("invalid smelting recipes")
});
static FUELS: LazyLock<Vec<Fuel>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/fuels.json")).expect("invalid fuel registry")
});

impl Stack {
    fn fuel(&self) -> Option<&'static Fuel> {
        let i = FUELS
            .binary_search_by(|&(name, meta, ..)| {
                (name, meta).cmp(&(self.name(), self.metadata() as i16))
            })
            .ok()?;
        Some(&FUELS[i])
    }

    pub fn fuel_ticks(&self) -> i32 {
        self.fuel().map_or(0, |f| f.2)
    }

    pub fn fuel_info(&self, registry: &Registry) -> Result<Option<FuelInfo>> {
        let Some(&(_, _, ticks, name, meta)) = self.fuel() else {
            return Ok(None);
        };
        let residue = if name.is_empty() {
            self.grow(-1)
        } else {
            Self::new(registry, name, 1)?.with_metadata(meta as u32)
        };
        Ok(Some(FuelInfo { ticks, residue }))
    }

    pub fn smelt_info(&self, registry: &Registry) -> Result<Option<SmeltInfo>> {
        let Ok(i) = RECIPES.binary_search_by(|&(name, meta, ..)| {
            (name, meta).cmp(&(self.name(), self.metadata() as i16))
        }) else {
            return Ok(None);
        };
        let (_, _, name, meta, count, experience, food, ores) = RECIPES[i];
        Ok(Some(SmeltInfo {
            product: Self::new(registry, name, count)?.with_metadata(meta as u32),
            experience,
            food,
            ores,
        }))
    }
}

impl Smelter {
    pub const fn cook_ticks(self) -> i32 {
        if matches!(self, Self::Furnace) {
            200
        } else {
            100
        }
    }

    pub const fn supports(self, product: &SmeltInfo) -> bool {
        match self {
            Self::Furnace => true,
            Self::BlastFurnace => product.ores,
            Self::Smoker => product.food,
        }
    }
}
