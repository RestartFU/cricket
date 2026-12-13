use super::{Enchantment, Stack, stack::capacity};
use crate::registry::Registry;
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::{Compound, Encoding, Tag, Value},
    protocol::{
        CraftingData, CreativeContent, CreativeGroup, CreativeItem, DefaultItemDescriptor,
        ItemDescriptor, ItemDescriptorCount, ItemStack, ItemTagItemDescriptor, ItemType,
        MultiRecipe, PotionContainerChangeRecipe, PotionRecipe, ShapedRecipe, ShapelessRecipe,
        SmithingTransformRecipe, SmithingTrimRecipe, UserDataShapelessRecipe,
    },
};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Default)]
pub struct Catalog {
    pub creative: CreativeContent,
    pub crafting: CraftingData,
    pub trim: rustytunnel::protocol::TrimData,
    pub tags: HashMap<String, Vec<String>>,
    names: HashMap<i32, (String, Option<u8>)>,
    pub(super) pot: Option<Stack>,
    pub(super) book: Option<Stack>,
    pub(super) enchanted_book: Option<Stack>,
}

fn load(mut bytes: &[u8]) -> Result<Value> {
    let value = Tag::read(&mut bytes, Encoding::NetworkLittleEndian)?.value;
    ensure!(bytes.is_empty(), "trailing item catalogue data");
    Ok(value)
}

fn compound(v: &Value) -> Option<&Compound> {
    if let Value::Compound(c) = v {
        Some(c)
    } else {
        None
    }
}

fn list(v: &Value) -> &[Value] {
    if let Value::List(items) = v {
        items
    } else {
        &[]
    }
}

fn entries<'a>(c: &'a Compound, key: &str) -> impl Iterator<Item = &'a Compound> {
    c.get(key).into_iter().flat_map(list).filter_map(compound)
}

fn text<'a>(c: &'a Compound, key: &str) -> &'a str {
    match c.get(key) {
        Some(Value::String(v)) => v,
        _ => "",
    }
}

fn int(c: &Compound, key: &str) -> i32 {
    match c.get(key) {
        Some(Value::Int(v)) => *v,
        Some(Value::Short(v)) => i32::from(*v),
        Some(Value::Byte(v)) => i32::from(*v),
        _ => 0,
    }
}

fn item_name(data: &Compound) -> &str {
    let name = text(data, "name");
    if let Some((base, suffix)) = name.rsplit_once(':')
        && base.contains(':')
        && suffix == int(data, "meta").to_string()
    {
        return base;
    }
    name
}

fn metadata(data: &Compound) -> Option<i32> {
    let name = item_name(data);
    let meta = int(data, "meta") as i16;
    if capacity(name, meta).is_some() {
        return Some(meta.into());
    }
    capacity(name, 0).map(|_| 0)
}

fn creative_stack(registry: &Registry, data: &Compound) -> Option<ItemStack> {
    capacity(item_name(data), int(data, "meta") as i16)?;
    item(registry, data, 1)
}

fn item(registry: &Registry, data: &Compound, count: u16) -> Option<ItemStack> {
    let name = item_name(data);
    let network_id = registry.item_id(name)?;
    if count == 0 || name == "minecraft:air" {
        return Some(ItemStack::default());
    }
    let block = data.get("block").and_then(compound);
    let state = block
        .and_then(|b| b.get("states"))
        .or_else(|| data.get("block_properties"))
        .and_then(compound);
    let block_name = block
        .map(|b| text(b, "name"))
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let block_runtime_id = state
        .and_then(|props| registry.block_id_with_properties(block_name, props))
        .or_else(|| registry.block_id(name))
        .unwrap_or_default() as i32;
    let mut nbt_data = data
        .get("nbt")
        .or_else(|| data.get("data"))
        .and_then(compound)
        .cloned()
        .unwrap_or_default();
    if entries(&nbt_data, "ench").any(|e| Enchantment::by_id(int(e, "id") as i16).is_none()) {
        return None;
    }
    nbt_data.remove("Damage");
    Some(ItemStack {
        item_type: ItemType {
            network_id,
            metadata_value: metadata(data)? as u32,
        },
        block_runtime_id,
        count,
        nbt_data,
        ..Default::default()
    })
}

fn creative_content(registry: &Registry) -> Result<CreativeContent> {
    let src = load(include_bytes!("../../data/creative_items.nbt"))?;
    let data = compound(&src).context("invalid creative inventory")?;
    let mut packet = CreativeContent::default();
    for (index, group) in entries(data, "groups").enumerate() {
        let name = text(group, "name");
        let icon = group
            .get("icon")
            .and_then(compound)
            .and_then(|i| creative_stack(registry, i))
            .unwrap_or_default();
        packet.groups.push(CreativeGroup {
            category: int(group, "category").try_into()?,
            name: if name.is_empty() {
                format!("anon{index}")
            } else {
                name.to_owned()
            },
            icon,
        });
    }
    for data in entries(data, "items") {
        let Some(stack) = creative_stack(registry, data) else {
            continue;
        };
        let index = usize::try_from(int(data, "group_index"))?;
        let group = packet
            .groups
            .get(index)
            .context("invalid creative item group")?;
        let group_index = packet
            .groups
            .iter()
            .position(|g| g.name == group.name)
            .context("unknown creative group")?;
        packet.items.push(CreativeItem {
            creative_item_network_id: (packet.items.len() + 1).try_into()?,
            item: stack,
            group_index: group_index.try_into()?,
        });
    }
    for (identifier, definition) in &registry.resources.registered {
        let item = Stack::new(registry, identifier, 1)?.item;
        let category = definition.category as u8;
        let group = &definition.group;
        let group_index = packet
            .groups
            .iter()
            .position(|g| !group.is_empty() && g.name == *group)
            .unwrap_or_else(|| {
                let index = packet.groups.len();
                packet.groups.push(CreativeGroup {
                    category,
                    name: if group.is_empty() {
                        format!("anon{index}")
                    } else {
                        group.clone()
                    },
                    icon: if group.is_empty() {
                        ItemStack::default()
                    } else {
                        item.clone()
                    },
                });
                index
            });
        packet.items.push(CreativeItem {
            creative_item_network_id: (packet.items.len() + 1).try_into()?,
            item,
            group_index: group_index.try_into()?,
        });
    }
    Ok(packet)
}

fn ingredient(registry: &Registry, entry: &Compound) -> Option<ItemDescriptorCount> {
    let count = int(entry, "count");
    let tag = text(entry, "tag");
    let name = item_name(entry);
    let descriptor = if !tag.is_empty() {
        ItemDescriptor::ItemTagItemDescriptor(Box::new(ItemTagItemDescriptor {
            tag: tag.to_owned(),
        }))
    } else if count == 0 || name == "minecraft:air" {
        return Some(ItemDescriptorCount::default());
    } else {
        registry.item_id(name)?;
        ItemDescriptor::DefaultItemDescriptor(Box::new(DefaultItemDescriptor {
            name: name.to_owned(),
            metadata_value: {
                let resolved = metadata(entry)?;
                if int(entry, "meta") == i32::from(i16::MAX) {
                    i32::from(i16::MAX)
                } else {
                    resolved
                }
            },
        }))
    };
    Some(ItemDescriptorCount { descriptor, count })
}

fn basic_recipe(
    registry: &Registry,
    v: &Compound,
    recipe_network_id: u32,
) -> Option<ShapelessRecipe> {
    let input = entries(v, "input")
        .map(|i| ingredient(registry, i))
        .collect::<Option<Vec<_>>>()?;
    let output = entries(v, "output")
        .map(|i| item(registry, i, int(i, "count").try_into().ok()?))
        .collect::<Option<Vec<_>>>()?;
    Some(ShapelessRecipe {
        recipe_id: Uuid::new_v4().to_string(),
        input,
        output,
        priority: int(v, "priority"),
        block: text(v, "block").to_owned(),
        recipe_network_id,
        ..Default::default()
    })
}

fn crafting_data(registry: &Registry) -> Result<CraftingData> {
    let data = load(include_bytes!("../../data/crafting_data.nbt"))?;
    let root = compound(&data).context("invalid recipe catalogue")?;
    let mut packet = CraftingData {
        clear_recipes: true,
        ..Default::default()
    };
    let mut id = 1;
    for v in root.get("multi").into_iter().flat_map(list) {
        if let Value::String(s) = v
            && let Ok(uuid) = Uuid::parse_str(s)
        {
            packet.multi_recipes.push(MultiRecipe {
                uuid,
                recipe_network_id: id,
            });
            id += 1;
        }
    }
    for kind in ["shulker_box", "shapeless", "shaped"] {
        for data in entries(root, kind) {
            let Some(recipe) = basic_recipe(registry, data, id) else {
                continue;
            };
            match kind {
                "shulker_box" => packet
                    .user_data_shapeless_recipes
                    .push(UserDataShapelessRecipe {
                        shapeless_recipe: recipe,
                    }),
                "shapeless" => packet.shapeless_recipes.push(recipe),
                _ => packet.shaped_recipes.push(ShapedRecipe {
                    recipe_id: recipe.recipe_id,
                    priority: recipe.priority,
                    width: int(data, "width"),
                    height: int(data, "height"),
                    input: recipe.input,
                    output: recipe.output,
                    block: recipe.block,
                    assume_symmetry: true,
                    recipe_network_id: id,
                    ..Default::default()
                }),
            }
            id += 1;
        }
    }
    for (trim, bytes) in [
        (
            false,
            include_bytes!("../../data/smithing_data.nbt").as_slice(),
        ),
        (
            true,
            include_bytes!("../../data/smithing_trim_data.nbt").as_slice(),
        ),
    ] {
        for entry in list(&load(bytes)?).iter().filter_map(compound) {
            let Some(r) = basic_recipe(registry, entry, id) else {
                continue;
            };
            let [base, addition, template]: [_; 3] = r
                .input
                .try_into()
                .map_err(|_| anyhow::anyhow!("invalid smithing ingredients"))?;
            if trim {
                packet.smithing_trim_recipes.push(SmithingTrimRecipe {
                    recipe_id: r.recipe_id,
                    block: r.block,
                    recipe_network_id: id,
                    base,
                    addition,
                    template,
                });
            } else {
                let result = r
                    .output
                    .into_iter()
                    .next()
                    .context("missing smithing output")?;
                packet
                    .smithing_transform_recipes
                    .push(SmithingTransformRecipe {
                        recipe_id: r.recipe_id,
                        block: r.block,
                        recipe_network_id: id,
                        base,
                        addition,
                        template,
                        result,
                    });
            }
            id += 1;
        }
    }
    let potion_data = load(include_bytes!("../../data/potion_data.nbt"))?;
    let potions = compound(&potion_data).context("invalid brewing catalogue")?;
    packet.potion_recipes = entries(potions, "potions")
        .filter_map(|r| {
            let input = compound(r.get("input")?)?;
            let reagent = compound(r.get("reagent")?)?;
            let output = compound(r.get("output")?)?;
            Some(PotionRecipe {
                input_potion_id: registry.item_id(item_name(input))?,
                input_potion_metadata: metadata(input)?,
                reagent_item_id: registry.item_id(item_name(reagent))?,
                reagent_item_metadata: metadata(reagent)?,
                output_potion_id: registry.item_id(item_name(output))?,
                output_potion_metadata: metadata(output)?,
            })
        })
        .collect();
    packet.potion_container_change_recipes = entries(potions, "container_changes")
        .filter_map(|r| {
            capacity(text(r, "input"), 0)?;
            capacity(text(r, "output"), 0)?;
            metadata(compound(r.get("reagent")?)?)?;
            Some(PotionContainerChangeRecipe {
                input_item_id: registry.item_id(text(r, "input"))?,
                reagent_item_id: registry.item_id(item_name(compound(r.get("reagent")?)?))?,
                output_item_id: registry.item_id(text(r, "output"))?,
            })
        })
        .collect();
    Ok(packet)
}

impl Catalog {
    pub fn load(registry: &Registry) -> Result<Self> {
        let creative = creative_content(registry)?;
        let crafting = crafting_data(registry)?;
        let tags = serde_json::from_slice(include_bytes!("../../data/item_tags.json"))?;
        let names = registry
            .items()
            .iter()
            .map(|v| {
                let limit = registry
                    .resources
                    .registered
                    .get(&v.name)
                    .map(|item| item.max_count);
                (i32::from(v.runtime_id), (v.name.clone(), limit))
            })
            .collect();
        Ok(Self {
            creative,
            crafting,
            trim: super::stations::trims(),
            tags,
            names,
            enchanted_book: Stack::new(registry, "minecraft:enchanted_book", 1).ok(),
            book: Stack::new(registry, "minecraft:book", 1).ok(),
            pot: Stack::new(registry, "minecraft:decorated_pot", 1).ok(),
        })
    }

    pub(super) fn stack(&self, item: &ItemStack) -> Result<Stack> {
        let (name, limit) = self
            .names
            .get(&item.item_type.network_id)
            .context("unregistered item")?;
        Ok(Stack::from_parts(name.clone(), *limit, item.clone()))
    }

    pub fn creative_item(&self, id: u32) -> Result<Stack> {
        let entry = id
            .checked_sub(1)
            .and_then(|i| self.creative.items.get(i as usize))
            .filter(|i| i.creative_item_network_id == id)
            .context("invalid creative item ID")?;
        self.stack(&entry.item)
    }
}
