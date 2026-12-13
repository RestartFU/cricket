mod collision;
mod drops;
mod pick;
use crate::registry::Registry;
use anyhow::{Context, Result};
pub use drops::Drops;
use flate2::read::GzDecoder;
use serde::Deserialize;
use std::{collections::HashMap, time::Duration};

#[derive(Deserialize, Copy, Clone, Debug)]
#[serde(from = "Row")]
pub struct Properties {
    pub network_hash: u32,
    pub hardness: f64,
    pub blast_resistance: f64,
    harvest: u64,
    effective: u64,
    pub emission: u8,
    pub filter: u8,
    pub random_tick: bool,
    pub liquid: bool,
    pub displaces_liquid: bool,
    pub block_entity: bool,
}

type Row = (u32, f64, f64, u64, u64, u8, u8, bool, bool, bool, bool);
impl From<Row> for Properties {
    fn from(
        (
            network_hash,
            hardness,
            blast_resistance,
            harvest,
            effective,
            emission,
            filter,
            random_tick,
            liquid,
            displaces_liquid,
            block_entity,
        ): Row,
    ) -> Self {
        Self {
            network_hash,
            hardness,
            blast_resistance,
            harvest,
            effective,
            emission,
            filter,
            random_tick,
            liquid,
            displaces_liquid,
            block_entity,
        }
    }
}

pub struct Blocks(Vec<Option<Properties>>);
impl Blocks {
    pub fn vanilla(registry: &Registry) -> Result<Self> {
        let reader = GzDecoder::new(&include_bytes!("../data/traits.json.gz")[..]);
        let traits: Vec<Properties> = serde_json::from_reader(reader)?;
        let mut properties = vec![None; registry.states().len()];
        for entry in traits {
            let id = registry
                .from_network_hash(entry.network_hash)
                .context("block properties do not match palette")?;
            properties[id as usize] = Some(entry);
        }
        Ok(Self(properties))
    }
    pub fn get(&self, id: u32) -> Option<&Properties> {
        self.0.get(id as usize)?.as_ref()
    }
    pub fn register(&mut self, id: u32, value: Properties) -> Result<()> {
        *self.0.get_mut(id as usize).context("unknown block")? = Some(value);
        Ok(())
    }
    pub fn names<'a>(&self, registry: &'a Registry) -> HashMap<&'a str, u32> {
        registry
            .states()
            .iter()
            .enumerate()
            .rev()
            .map(|(i, state)| (state.name.as_str(), i as u32))
            .collect()
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct BreakContext {
    pub efficiency: u8,
    pub haste: u8,
    pub conduit_power: u8,
    pub fatigue: u8,
    pub underwater: bool,
    pub aqua_affinity: bool,
    pub airborne: bool,
    pub flying: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tool(u8);
impl Tool {
    pub fn named(name: &str) -> Self {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        if name == "shears" {
            return Self(36);
        }
        let Some((tier, kind)) = name.split_once('_') else {
            return Self(0);
        };
        let Some(tier) = [
            "wooden",
            "golden",
            "stone",
            "copper",
            "iron",
            "diamond",
            "netherite",
        ]
        .iter()
        .position(|s| *s == tier) else {
            return Self(0);
        };
        let Some(kind) = ["pickaxe", "axe", "shovel", "hoe", "sword"]
            .iter()
            .position(|s| *s == kind)
        else {
            return Self(0);
        };
        Self((tier * 5 + kind + 1) as u8)
    }
    fn speed(self, block: &str) -> f64 {
        match self.0 {
            0 => 1.,
            36 if block.ends_with("_leaves") || block == "minecraft:web" => 15.,
            36 if block.ends_with("_wool") => 5.,
            36 => 1.5,
            n if n % 5 == 0 => {
                if block == "minecraft:web" {
                    15.
                } else {
                    1.5
                }
            }
            n => [2., 12., 4., 5., 6., 8., 9.][usize::from(n - 1) / 5],
        }
    }
}

impl Properties {
    pub fn harvestable(&self, tool: Tool) -> bool {
        self.harvest & (1 << tool.0) != 0
    }
    pub fn effective(&self, tool: Tool) -> bool {
        self.effective & (1 << tool.0) != 0
    }
    pub fn break_duration(&self, name: &str, tool: Tool, ctx: BreakContext) -> Duration {
        if self.hardness < 0. {
            return Duration::from_nanos(i64::MAX as u64);
        }
        if self.hardness == 0. {
            return Duration::ZERO;
        }
        let harvest = self.harvestable(tool);
        let mut speed = 1.;
        if harvest && self.effective(tool) {
            speed = tool.speed(name);
            if ctx.efficiency > 0 {
                speed += f64::from(ctx.efficiency).powi(2) + 1.;
            }
        }
        let positive = ctx.haste.max(ctx.conduit_power);
        speed *= 0.2 * f64::from(positive) + 1.;
        speed *= 0.3f64.powi(ctx.fatigue.into());
        if ctx.underwater && !ctx.aqua_affinity {
            speed /= 5.;
        }
        if ctx.airborne && !ctx.flying {
            speed /= 5.;
        }
        let mut damage = speed / self.hardness / if harvest { 30. } else { 100. };
        damage *= 1.2f64.powi(positive.into());
        damage *= 0.7f64.powi(ctx.fatigue.into());
        if damage >= 1. {
            return Duration::ZERO;
        }
        Duration::from_millis(((1. / damage).ceil() as u64).saturating_mul(50))
    }
}
