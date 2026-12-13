use super::{
    Catalog, Stack, Workstation,
    request::{Slot, Transaction},
};
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::{ItemDescriptor, ItemDescriptorCount, ItemStack, constants::*},
};

impl Catalog {
    pub(super) fn ingredients_match(
        &self,
        stack: &Stack,
        ingredient: &ItemDescriptorCount,
    ) -> bool {
        if ingredient.count == 0 {
            return stack.is_empty();
        }
        if stack.is_empty() {
            return false;
        }
        match &ingredient.descriptor {
            ItemDescriptor::ItemTagItemDescriptor(desc) => self
                .tags
                .get(&desc.tag)
                .is_some_and(|items| items.iter().any(|name| name == stack.name())),
            ItemDescriptor::DefaultItemDescriptor(desc) => {
                stack.name() == desc.name
                    && (desc.metadata_value == i32::from(i16::MAX)
                        || stack.metadata() == desc.metadata_value as u32)
            }
            _ => false,
        }
    }

    fn recipe(&self, id: u32) -> Option<(&[ItemDescriptorCount], &[ItemStack])> {
        if let Some(r) = self
            .crafting
            .shaped_recipes
            .iter()
            .find(|r| r.recipe_network_id == id && r.block == "crafting_table")
        {
            return Some((&r.input, &r.output));
        }
        self.crafting
            .shapeless_recipes
            .iter()
            .find(|r| r.recipe_network_id == id && r.block == "crafting_table")
            .map(|r| (r.input.as_slice(), r.output.as_slice()))
    }

    pub fn brew(&self, input: &Stack, reagent: &Stack) -> Option<Stack> {
        let i = &input.item().item_type;
        let r = &reagent.item().item_type;
        let mut item = input.item().clone();
        if let Some(out) = self.crafting.potion_recipes.iter().find(|p| {
            p.input_potion_id == i.network_id
                && p.input_potion_metadata as u32 == i.metadata_value
                && p.reagent_item_id == r.network_id
                && p.reagent_item_metadata as u32 == r.metadata_value
        }) {
            item.item_type.network_id = out.output_potion_id;
            item.item_type.metadata_value = out.output_potion_metadata as u32;
        } else {
            let out = self
                .crafting
                .potion_container_change_recipes
                .iter()
                .find(|p| p.input_item_id == i.network_id && p.reagent_item_id == r.network_id)?;
            item.item_type.network_id = out.output_item_id;
        }
        self.stack(&item).ok()
    }
}

impl Transaction<'_> {
    pub(super) fn craft(
        &mut self,
        catalog: &Catalog,
        id: u32,
        times: u8,
        auto: bool,
    ) -> Result<()> {
        ensure!(times > 0, "cannot craft zero times");
        match self.player.workstation {
            Workstation::Stonecutter => return self.stonecut(catalog, id, times),
            Workstation::SmithingTable => return self.smith(catalog, id),
            _ => {}
        }
        let Some((input, output)) = catalog.recipe(id) else {
            return self.decorated_pot(catalog, times.into());
        };
        ensure!(
            input.iter().any(|i| i.count > 0),
            "recipe has no ingredients"
        );
        let mut consumed = [false; 51];
        for expected in input {
            let mut required = u16::try_from(expected.count)?
                .checked_mul(times.into())
                .context("ingredient count overflow")?;
            let grid = self
                .player
                .grid()
                .map(|i| Slot::new(CONTAINER_CRAFTING_INPUT, i));
            let inventory = (0..36).map(|i| Slot::new(CONTAINER_COMBINED_HOT_BAR_AND_INVENTORY, i));
            if auto && required == 0 {
                continue;
            }
            let mut matched = false;
            for slot in grid.chain(inventory.take(if auto { 36 } else { 0 })) {
                let index = usize::from(slot.index);
                if !auto && consumed[index] {
                    continue;
                }
                let mut stack = self.read(slot)?.clone();
                if !catalog.ingredients_match(&stack, expected)
                    || (!auto && stack.count() < required)
                {
                    continue;
                }
                matched = true;
                consumed[index] = true;
                required -= stack.decrement(required);
                self.set(slot, stack)?;
                if required == 0 {
                    break;
                }
            }
            ensure!(matched && required == 0, "missing recipe ingredients");
        }
        self.craft_outputs(catalog, output, times)
    }

    pub(super) fn craft_outputs(
        &mut self,
        catalog: &Catalog,
        output: &[ItemStack],
        times: u8,
    ) -> Result<()> {
        let mut results = Vec::new();
        for item in output {
            let stack = catalog.stack(item)?;
            let mut remaining = stack
                .count()
                .checked_mul(times.into())
                .context("crafting count overflow")?;
            while remaining > 0 {
                let n = remaining.min(stack.max_count());
                results.push(stack.with_count(n));
                remaining -= n;
            }
        }
        self.produce(results)
    }

    fn decorated_pot(&mut self, catalog: &Catalog, mut count: u16) -> Result<()> {
        ensure!(
            self.player.workstation == Workstation::CraftingTable,
            "recipe not found"
        );
        let mut decorations = Vec::new();
        for (i, slot) in self.player.grid().enumerate() {
            let stack = self.read(Slot::new(CONTAINER_CRAFTING_INPUT, slot))?;
            if i % 2 == 0 {
                ensure!(stack.is_empty(), "invalid pot pattern");
                continue;
            }
            ensure!(
                stack.name() == "minecraft:brick" || stack.name().ends_with("_pottery_sherd"),
                "invalid pot decoration"
            );
            decorations.push(Value::String(stack.name().into()));
            count = count.min(stack.count());
        }
        for slot in [33, 35, 37, 39] {
            let address = Slot::new(CONTAINER_CRAFTING_INPUT, slot);
            let mut stack = self.read(address)?.clone();
            stack.decrement(count);
            self.set(address, stack)?;
        }
        decorations.swap(2, 3);
        let nbt = Compound::from([
            ("id".into(), Value::String("DecoratedPot".into())),
            ("sherds".into(), Value::List(decorations)),
        ]);
        let pot = catalog
            .pot
            .as_ref()
            .context("decorated pot unavailable")?
            .with_count(count)
            .with_nbt(nbt);
        self.produce(vec![pot])
    }
}
