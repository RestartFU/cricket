use super::{
    Catalog, Stack,
    request::{Slot, Transaction},
};
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::{TrimData, TrimMaterial, TrimPattern, constants::*},
    text,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Workstation {
    #[default]
    Personal,
    CraftingTable,
    Stonecutter,
    SmithingTable,
    Grindstone,
    Anvil,
    Loom,
    Beacon {
        level: u8,
    },
    EnchantingTable {
        seed: u64,
        bookshelves: u8,
    },
}

impl Workstation {
    pub(super) fn accepts(self, container: i32, index: u8) -> bool {
        match self {
            Self::Personal => (container == CONTAINER_CRAFTING_INPUT) && (28..32).contains(&index),
            Self::CraftingTable => {
                (container == CONTAINER_CRAFTING_INPUT) && (32..41).contains(&index)
            }
            Self::Beacon { .. } => container == CONTAINER_BEACON_PAYMENT && index == 27,
            Self::EnchantingTable { .. } => matches!(
                (container, index),
                (CONTAINER_ENCHANTING_INPUT, 14) | (CONTAINER_ENCHANTING_MATERIAL, 15)
            ),
            Self::Grindstone => matches!(
                (container, index),
                (CONTAINER_GRINDSTONE_INPUT, 16) | (CONTAINER_GRINDSTONE_ADDITIONAL, 17)
            ),
            Self::Anvil => matches!(
                (container, index),
                (CONTAINER_ANVIL_INPUT, 1) | (CONTAINER_ANVIL_MATERIAL, 2)
            ),
            Self::Loom => matches!(
                (container, index),
                (CONTAINER_LOOM_INPUT, 9)
                    | (CONTAINER_LOOM_DYE, 10)
                    | (CONTAINER_LOOM_MATERIAL, 11)
            ),
            Self::Stonecutter => container == CONTAINER_STONECUTTER_INPUT && index == 3,
            Self::SmithingTable => matches!(
                (container, index),
                (CONTAINER_SMITHING_TABLE_INPUT, 51)
                    | (CONTAINER_SMITHING_TABLE_MATERIAL, 52)
                    | (CONTAINER_SMITHING_TABLE_TEMPLATE, 53)
            ),
        }
    }
}

pub(super) fn trims() -> TrimData {
    let patterns = [
        "sentry",
        "vex",
        "wild",
        "coast",
        "dune",
        "wayfinder",
        "raiser",
        "shaper",
        "host",
        "ward",
        "silence",
        "tide",
        "snout",
        "rib",
        "eye",
        "spire",
        "flow",
        "bolt",
    ]
    .into_iter()
    .map(|id| TrimPattern {
        item_name: format!("minecraft:{id}_armor_trim_smithing_template"),
        pattern_id: id.into(),
    })
    .collect();
    let materials = [
        ("amethyst", "amethyst_shard", text::AMETHYST),
        ("copper", "copper_ingot", text::COPPER),
        ("diamond", "diamond", text::DIAMOND),
        ("emerald", "emerald", text::EMERALD),
        ("gold", "gold_ingot", text::GOLD),
        ("iron", "iron_ingot", text::IRON),
        ("lapis", "lapis_lazuli", text::LAPIS),
        ("netherite", "netherite_ingot", text::NETHERITE),
        ("quartz", "quartz", text::QUARTZ),
        ("resin", "resin_brick", text::RESIN),
        ("redstone", "redstone", text::REDSTONE),
    ]
    .into_iter()
    .map(|(id, name, colour)| TrimMaterial {
        item_name: format!("minecraft:{name}"),
        material_id: id.into(),
        colour: colour.into(),
    })
    .collect();
    TrimData {
        patterns,
        materials,
    }
}

impl Transaction<'_> {
    pub(super) fn stonecut(&mut self, catalog: &Catalog, id: u32, count: u8) -> Result<()> {
        let recipe = catalog
            .crafting
            .shapeless_recipes
            .iter()
            .find(|r| r.recipe_network_id == id && r.block == "stonecutter")
            .context("invalid stonecutter recipe")?;
        let slot = Slot::new(CONTAINER_STONECUTTER_INPUT, 3);
        let mut stack = self.read(slot)?.clone();
        let input = recipe.input.first().context("missing stonecutter input")?;
        ensure!(
            catalog.ingredients_match(&stack, input) && stack.count() >= u16::from(count),
            "invalid stonecutter input"
        );
        stack.decrement(count.into());
        self.set(slot, stack)?;
        self.craft_outputs(catalog, &recipe.output, count)
    }

    pub(super) fn smith(&mut self, catalog: &Catalog, id: u32) -> Result<()> {
        let (expected, result) = if let Some(r) = catalog
            .crafting
            .smithing_transform_recipes
            .iter()
            .find(|r| r.recipe_network_id == id && r.block == "smithing_table")
        {
            ([&r.base, &r.addition, &r.template], Some(&r.result))
        } else {
            let r = catalog
                .crafting
                .smithing_trim_recipes
                .iter()
                .find(|r| r.recipe_network_id == id && r.block == "smithing_table")
                .context("unknown smithing recipe")?;
            ([&r.base, &r.addition, &r.template], None)
        };
        let slots = [
            Slot::new(CONTAINER_SMITHING_TABLE_INPUT, 51),
            Slot::new(CONTAINER_SMITHING_TABLE_MATERIAL, 52),
            Slot::new(CONTAINER_SMITHING_TABLE_TEMPLATE, 53),
        ];
        let mut inputs: [Stack; 3] = Default::default();
        for ((input, slot), ingredient) in inputs.iter_mut().zip(slots).zip(expected) {
            let mut stack = self.read(slot)?.clone();
            ensure!(
                !stack.is_empty() && catalog.ingredients_match(&stack, ingredient),
                "invalid smithing input"
            );
            *input = stack.with_count(1);
            stack.decrement(1);
            self.set(slot, stack)?;
        }
        let [mut base, addition, template] = inputs;
        if let Some(output) = result {
            let upgraded = catalog
                .stack(output)?
                .with_count(1)
                .with_nbt(base.nbt().clone());
            self.produce(vec![upgraded])
        } else {
            ensure!(base.armour().is_some(), "invalid trim base");
            let material = catalog
                .trim
                .materials
                .iter()
                .find(|m| m.item_name == addition.name())
                .context("invalid trim material")?;
            let pattern = catalog
                .trim
                .patterns
                .iter()
                .find(|p| p.item_name == template.name())
                .context("invalid trim pattern")?;
            base.item.nbt_data.insert(
                "Trim".into(),
                Value::Compound(Compound::from([
                    (
                        "Material".into(),
                        Value::String(material.material_id.clone()),
                    ),
                    ("Pattern".into(), Value::String(pattern.pattern_id.clone())),
                ])),
            );
            self.produce(vec![base])
        }
    }
}
