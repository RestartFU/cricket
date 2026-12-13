use super::*;
use crate::{
    item::Smelter,
    world::{Face, block_pos, chunk_pos, in_simulation_range},
};

pub(in crate::server) fn tick_containers(
    level: &mut Level,
    catalog: &Catalog,
    positions: &[[f64; 3]],
) -> Result<()> {
    if positions.is_empty() || level.tick_range == 0 {
        return Ok(());
    }
    let loaders: Vec<_> = positions.iter().map(|&p| chunk_pos(block_pos(p))).collect();
    let mut selected = level.block_entity_positions();
    selected.retain(|&p| in_simulation_range(chunk_pos(p), &loaders, level.tick_range));
    selected.sort_unstable();
    for pos in selected {
        let id = level.block(pos)?;
        let Some(state) = level.registry.state(id) else {
            continue;
        };
        match state.name.as_str() {
            "minecraft:furnace" | "minecraft:lit_furnace" => furnace(level, pos, Smelter::Furnace)?,
            "minecraft:blast_furnace" | "minecraft:lit_blast_furnace" => {
                furnace(level, pos, Smelter::BlastFurnace)?
            }
            "minecraft:smoker" | "minecraft:lit_smoker" => furnace(level, pos, Smelter::Smoker)?,
            "minecraft:brewing_stand" => brewing(level, pos, catalog)?,
            "minecraft:hopper" => hopper(level, pos, catalog)?,
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn number(data: &Compound, key: &str) -> i32 {
    match data.get(key) {
        Some(Value::Int(n)) => *n,
        Some(Value::Short(n)) => i32::from(*n),
        Some(Value::Byte(n)) => i32::from(*n),
        Some(Value::Bool(v)) => i32::from(*v),
        _ => 0,
    }
}

fn open(level: &mut Level, pos: BlockPos) -> Result<Option<Storage>> {
    if !level.dimension.contains_y(pos[1]) {
        return Ok(None);
    }
    let id = level.block(pos)?;
    let Some((actor, _, size, aliases)) = level
        .registry
        .state(id)
        .and_then(|s| s.name.strip_prefix("minecraft:"))
        .and_then(storage_kind)
    else {
        return Ok(None);
    };
    Storage::open(level, pos, actor, size, aliases).map(Some)
}

fn store(level: &mut Level, pos: BlockPos, data: Compound, target: u32) -> Result<()> {
    if level.block(pos)? != target {
        level.set_block(pos, target)?;
    } else if level.block_entity(pos)? == Some(&data) {
        return Ok(());
    }
    level.set_block_entity(pos, data)
}

fn furnace(level: &mut Level, pos: BlockPos, kind: Smelter) -> Result<()> {
    let mut data = level.block_entity(pos)?.cloned().unwrap_or_default();
    let mut burn = number(&data, "BurnTime").max(0);
    let mut duration = number(&data, "BurnDuration").max(0);
    let mut cook = number(&data, "CookTime").max(0);
    let mut xp = number(&data, "StoredXPInt").max(0);
    let old = level.block(pos)?;
    let registry = level.registry.clone();
    let state = registry.state(old).context("invalid furnace")?;
    let mut lit = state.name.starts_with("minecraft:lit_");
    if !lit
        && burn == 0
        && duration == 0
        && cook == 0
        && !matches!(data.get("Items"), Some(Value::List(v)) if v.len() >= 2)
    {
        return Ok(());
    }
    let mut storage = open(level, pos)?.context("missing furnace")?;
    let inventory = &mut storage.inventory;
    let product = inventory.item(2)?;
    let recipe = inventory.item(0)?.smelt_info(&registry)?.filter(|r| {
        kind.supports(r)
            && r.product.comparable(product)
            && product.count().saturating_add(r.product.count()) <= r.product.max_count()
    });
    let mut modified = false;
    if burn == 0
        && recipe.is_some()
        && let Some(fuel) = inventory.item(1)?.fuel_info(&registry)?
    {
        burn = fuel.ticks;
        duration = burn;
        lit = true;
        inventory.set_item(1, fuel.residue)?;
        modified = true;
    }
    if burn > 0 {
        burn -= 1;
        if let Some(recipe) = recipe {
            cook += 1;
            if cook >= kind.cook_ticks() {
                cook -= kind.cook_ticks();
                inventory.take(0, 1)?;
                let count = inventory.item(2)?.count() + recipe.product.count();
                inventory.set_item(2, recipe.product.with_count(count))?;
                let expected = recipe.experience * f64::from(recipe.product.count());
                xp = xp.saturating_add(
                    expected.floor() as i32 + i32::from(rand::random::<f64>() < expected.fract()),
                );
                modified = true;
            }
        } else if burn == 0 {
            duration = 0;
        } else {
            cook = 0;
        }
    } else {
        duration = 0;
        lit = false;
    }
    if !lit {
        cook = (cook - if kind == Smelter::Furnace { 2 } else { 4 }).max(0);
    }
    let name = match (kind, lit) {
        (Smelter::Furnace, false) => "minecraft:furnace",
        (Smelter::Furnace, true) => "minecraft:lit_furnace",
        (Smelter::BlastFurnace, false) => "minecraft:blast_furnace",
        (Smelter::BlastFurnace, true) => "minecraft:lit_blast_furnace",
        (Smelter::Smoker, false) => "minecraft:smoker",
        (Smelter::Smoker, true) => "minecraft:lit_smoker",
    };
    let target = registry
        .block_id_with_properties(name, &state.properties)
        .unwrap_or(old);
    for (key, n) in [
        ("BurnTime", burn),
        ("BurnDuration", duration),
        ("CookTime", cook),
    ] {
        data.insert(key.into(), Value::Short(n as i16));
    }
    data.insert("StoredXPInt".into(), Value::Short(xp as i16));
    store(level, pos, data, target)?;
    if modified {
        storage.save(level)?;
    }
    Ok(())
}

fn brewing(level: &mut Level, pos: BlockPos, catalog: &Catalog) -> Result<()> {
    let mut data = level.block_entity(pos)?.cloned().unwrap_or_default();
    let mut time = number(&data, "CookTime").max(0);
    let mut fuel = number(&data, "FuelAmount").max(0);
    let mut max = number(&data, "FuelTotal").max(0);
    let mut storage = open(level, pos)?.context("missing brewer")?;
    let inventory = &mut storage.inventory;
    let mut modified = false;
    if fuel == 0 && inventory.item(4)?.name() == "minecraft:blaze_powder" {
        inventory.take(4, 1)?;
        fuel = 20;
        max = 20;
        modified = true;
    }
    let mut potions = Vec::new();
    let mut properties = Compound::new();
    for (slot, key) in [
        (1, "brewing_stand_slot_a_bit"),
        (2, "brewing_stand_slot_b_bit"),
        (3, "brewing_stand_slot_c_bit"),
    ] {
        let input = inventory.item(slot)?;
        properties.insert(key.into(), Value::Byte(u8::from(!input.is_empty())));
        if fuel > 0
            && let Some(result) = catalog.brew(input, inventory.item(0)?)
        {
            potions.push((slot, result));
        }
    }
    if potions.is_empty() {
        time = 0;
        if fuel == 0 {
            max = 0;
        }
    } else {
        if time == 0 {
            time = 400;
        }
        time -= 1;
        if time == 0 {
            for (slot, potion) in potions {
                inventory.set_item(slot, potion)?;
            }
            inventory.take(0, 1)?;
            fuel -= 1;
            modified = true;
        }
    }
    for (key, n) in [("CookTime", time), ("FuelAmount", fuel), ("FuelTotal", max)] {
        data.insert(key.into(), Value::Short(n as i16));
    }
    let target = level
        .registry
        .block_id_with_properties("minecraft:brewing_stand", &properties)
        .context("missing brewing stand")?;
    store(level, pos, data, target)?;
    if modified {
        storage.save(level)?;
    }
    Ok(())
}

fn add_one(inventory: &mut Inventory, slot: usize, one: Stack) -> Result<bool> {
    let mut current = inventory.item(slot)?.clone();
    let mut piece = one;
    if current.add_stack(&mut piece) == 0 {
        return Ok(false);
    }
    inventory.set_item(slot, current)?;
    Ok(true)
}

fn push(
    source: &mut Inventory,
    target: &mut Storage,
    down: bool,
    catalog: &Catalog,
) -> Result<bool> {
    for i in 0..source.size() {
        let one = source.item(i)?.with_count(1);
        if one.is_empty() {
            continue;
        }
        let inv = &mut target.inventory;
        let success = match target.actor {
            "Furnace" | "BlastFurnace" | "Smoker" => {
                if !down && one.fuel_ticks() == 0 {
                    continue;
                }
                add_one(inv, usize::from(!down), one)?
            }
            "BrewingStand" => {
                let slot = if down {
                    let id = one.item().item_type.network_id;
                    if !catalog
                        .crafting
                        .potion_recipes
                        .iter()
                        .any(|r| r.reagent_item_id == id)
                        && !catalog
                            .crafting
                            .potion_container_change_recipes
                            .iter()
                            .any(|r| r.reagent_item_id == id)
                    {
                        continue;
                    }
                    0
                } else if one.name() == "minecraft:blaze_powder" {
                    4
                } else {
                    if !matches!(
                        one.name(),
                        "minecraft:glass_bottle"
                            | "minecraft:potion"
                            | "minecraft:splash_potion"
                            | "minecraft:lingering_potion"
                    ) {
                        continue;
                    }
                    let Some(slot) = (1..=3).find(|&slot| inv.slots()[slot].is_empty()) else {
                        continue;
                    };
                    slot
                };
                add_one(inv, slot, one)?
            }
            "ShulkerBox" if one.name().ends_with("shulker_box") => false,
            _ => inv.add(one) == 1,
        };
        if success {
            source.take(i, 1)?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn pull(source: &mut Storage, target: &mut Inventory) -> Result<bool> {
    for i in 0..source.inventory.size() {
        let stack = source.inventory.item(i)?;
        if stack.is_empty() {
            continue;
        }
        let eligible = match source.actor {
            "Furnace" | "BlastFurnace" | "Smoker" => i == 2 || i == 1 && stack.fuel_ticks() == 0,
            "BrewingStand" => (1..=3).contains(&i),
            _ => true,
        };
        if eligible && target.add(stack.with_count(1)) == 1 {
            source.inventory.take(i, 1)?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn set_cooldown(level: &mut Level, pos: BlockPos, ticks: i32) -> Result<()> {
    let mut tag = level.block_entity(pos)?.cloned().unwrap_or_default();
    tag.insert("id".into(), Value::String("Hopper".into()));
    tag.insert("TransferCooldown".into(), Value::Int(ticks));
    level.set_block_entity(pos, tag)
}

fn hopper(level: &mut Level, pos: BlockPos, catalog: &Catalog) -> Result<()> {
    let cooldown = level
        .block_entity(pos)?
        .map_or(0, |data| number(data, "TransferCooldown"))
        .max(0);
    let id = level.block(pos)?;
    let state = level.registry.state(id).context("missing hopper")?;
    let powered = number(&state.properties, "toggle_bit") != 0;
    if cooldown > 1 || powered {
        if cooldown > 0 {
            set_cooldown(level, pos, cooldown - 1)?;
        }
        return Ok(());
    }
    let face = Face::ALL
        .get(number(&state.properties, "facing_direction") as usize)
        .copied()
        .unwrap_or(Face::Down);
    let offset = face.offset();
    let dest = std::array::from_fn(|i| pos[i] + offset[i]);
    let above = [pos[0], pos[1] + 1, pos[2]];
    let mut current = open(level, pos)?.context("missing hopper")?;
    let mut changed = false;
    if !current.inventory.is_empty()
        && let Some(mut target) = open(level, dest)?
        && push(
            &mut current.inventory,
            &mut target,
            face == Face::Down,
            catalog,
        )?
    {
        target.save(level)?;
        if target.actor == "Hopper" {
            set_cooldown(level, dest, 8)?;
        }
        changed = true;
    }
    if let Some(mut source) = open(level, above)?
        && pull(&mut source, &mut current.inventory)?
    {
        source.save(level)?;
        if source.actor == "Hopper" {
            set_cooldown(level, above, 8)?;
        }
        changed = true;
    }
    if changed {
        current.save(level)?;
        set_cooldown(level, pos, 8)?;
    } else if cooldown > 0 {
        set_cooldown(level, pos, 0)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::level;
    use super::*;

    fn place(level: &mut Level, pos: BlockPos, name: &str) -> Result<Storage> {
        let id = level.registry.block_id(name).context("missing container")?;
        let stack = Stack::new(&level.registry, name, 1)?;
        level.set_block(pos, id)?;
        place_container(level, pos, &stack)?;
        open(level, pos)?.context("container did not open")
    }

    #[test]
    fn furnaces_honour_fuel_residue_speed_and_accepted_inputs() -> Result<()> {
        let mut world = level()?;
        let pos = [5, 70, 2];
        let mut furnace_view = place(&mut world, pos, "minecraft:blast_furnace")?;
        furnace_view
            .inventory
            .set_item(0, Stack::new(&world.registry, "potato", 1)?)?;
        furnace_view
            .inventory
            .set_item(1, Stack::new(&world.registry, "lava_bucket", 1)?)?;
        furnace_view.save(&mut world)?;
        furnace(&mut world, pos, Smelter::BlastFurnace)?;
        assert_eq!(
            open(&mut world, pos)?.unwrap().inventory.item(1)?.name(),
            "minecraft:lava_bucket"
        );
        furnace_view
            .inventory
            .set_item(0, Stack::new(&world.registry, "raw_iron", 2)?)?;
        furnace_view.save(&mut world)?;
        for _ in 0..99 {
            furnace(&mut world, pos, Smelter::BlastFurnace)?;
        }
        assert!(
            open(&mut world, pos)?
                .unwrap()
                .inventory
                .item(2)?
                .is_empty()
        );
        furnace(&mut world, pos, Smelter::BlastFurnace)?;
        let updates = furnace_view.refresh(&mut world, 3)?;
        assert_eq!(updates.len(), 3);
        assert_eq!(
            furnace_view.inventory.item(2)?.name(),
            "minecraft:iron_ingot"
        );
        assert_eq!(furnace_view.inventory.item(1)?.name(), "minecraft:bucket");
        assert_eq!(furnace_view.inventory.item(0)?.count(), 1);
        let hud = furnace_view.update_progress(&mut world, 3)?;
        assert!(
            hud.iter()
                .any(|p| p.key == CONTAINER_DATA_FURNACE_LIT_TIME && p.value == 19900)
        );
        assert!(furnace_view.update_progress(&mut world, 3)?.is_empty());
        Ok(())
    }

    #[test]
    fn brewing_finishes_all_affected_bottles_on_tick_400() -> Result<()> {
        let mut world = level()?;
        let catalog = Catalog::load(&world.registry)?;
        let pos = [0, 70, 0];
        let mut contents = place(&mut world, pos, "minecraft:brewing_stand")?;
        for (slot, item) in [
            (0, "nether_wart"),
            (1, "potion"),
            (3, "splash_potion"),
            (4, "blaze_powder"),
        ] {
            contents
                .inventory
                .set_item(slot, Stack::new(&world.registry, item, 1)?)?;
        }
        contents.save(&mut world)?;
        for _ in 0..399 {
            brewing(&mut world, pos, &catalog)?;
        }
        assert_eq!(number(world.block_entity(pos)?.unwrap(), "CookTime"), 1);
        brewing(&mut world, pos, &catalog)?;
        let inv = open(&mut world, pos)?.unwrap().inventory;
        assert!(inv.item(0)?.is_empty() && inv.item(4)?.is_empty());
        assert_eq!(inv.item(1)?.metadata(), 4);
        assert_eq!(inv.item(3)?.metadata(), 4);
        assert_eq!(number(world.block_entity(pos)?.unwrap(), "FuelAmount"), 19);
        Ok(())
    }

    #[test]
    fn hopper_pushes_and_pulls_once_per_cooldown_in_active_chunks() -> Result<()> {
        let mut world = level()?;
        let catalog = Catalog::load(&world.registry)?;
        let top = [1, 71, 1];
        let center = [1, 70, 1];
        let bottom = [1, 69, 1];
        let mut chest = place(&mut world, top, "minecraft:chest")?;
        chest
            .inventory
            .set_item(0, Stack::new(&world.registry, "diamond", 3)?)?;
        chest.save(&mut world)?;
        place(&mut world, center, "minecraft:hopper")?;
        let hopper_id = world
            .registry
            .block_id_with_properties(
                "minecraft:hopper",
                &Compound::from([
                    ("facing_direction".into(), Value::Int(0)),
                    ("toggle_bit".into(), Value::Byte(0)),
                ]),
            )
            .unwrap();
        let hopper_item = Stack::new(&world.registry, "hopper", 1)?;
        world.set_block(center, hopper_id)?;
        place_container(&mut world, center, &hopper_item)?;
        place(&mut world, bottom, "minecraft:barrel")?;
        tick_containers(&mut world, &catalog, &[[5000., 70., 5000.]])?;
        assert_eq!(
            open(&mut world, top)?.unwrap().inventory.item(0)?.count(),
            3
        );
        for _ in 0..8 {
            tick_containers(&mut world, &catalog, &[[0., 70., 0.]])?;
        }
        assert!(open(&mut world, bottom)?.unwrap().inventory.is_empty());
        tick_containers(&mut world, &catalog, &[[0., 70., 0.]])?;
        for pos in [top, center, bottom] {
            let inv = open(&mut world, pos)?.unwrap().inventory;
            assert_eq!(inv.item(0)?.name(), "minecraft:diamond");
            assert_eq!(inv.item(0)?.count(), 1);
        }
        Ok(())
    }

    #[test]
    fn shulker_contents_travel_with_the_dropped_item() -> Result<()> {
        let mut world = level()?;
        let pos = [1, 70, 1];
        let mut storage = place(&mut world, pos, "minecraft:red_shulker_box")?;
        let gem = Stack::new(&world.registry, "diamond", 32)?;
        storage.inventory.set_item(23, gem.clone())?;
        storage.save(&mut world)?;
        let drops = container_drops(&mut world, pos)?;
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].name(), "minecraft:red_shulker_box");
        let new_pos = [4, 70, 4];
        world.set_block(new_pos, drops[0].item().block_runtime_id as u32)?;
        place_container(&mut world, new_pos, &drops[0])?;
        assert_eq!(
            open(&mut world, new_pos)?.unwrap().inventory.item(23)?,
            &gem
        );
        Ok(())
    }
}
