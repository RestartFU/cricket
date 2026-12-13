use super::*;
use crate::item::{Inventory, InventoryAction, InventoryHandler, Stack, Workstation};
use constants::*;
use rustytunnel::nbt::Compound;
mod tick;
mod virtual_window;
pub(super) use tick::tick_containers;
use virtual_window::Screen;
pub use virtual_window::VirtualWindow;

#[derive(Default)]
pub(super) struct Windows {
    counter: u8,
    session: u64,
    revision: u64,
    closing: bool,
    waiting: Option<Screen>,
    virtual_window: Option<VirtualWindow>,
    personal: bool,
    block: Option<Window>,
}

struct Window {
    id: u8,
    kind: u8,
    pos: BlockPos,
    dimension: i32,
    runtime_id: u32,
    ender: bool,
    animated: bool,
    storage: Option<Storage>,
}

struct Source {
    position: BlockPos,
    runtime_id: u32,
    items: Option<Value>,
}

struct Storage {
    actor: &'static str,
    sources: Vec<Source>,
    progress: [i32; 3],
    inventory: Inventory,
}

#[derive(Debug)]
struct Restrictions(&'static str);

impl InventoryHandler for Restrictions {
    fn allow(&self, action: InventoryAction, slot: usize, stack: &Stack) -> bool {
        if action != InventoryAction::Place || stack.is_empty() {
            return true;
        }
        match self.0 {
            "Furnace" | "BlastFurnace" | "Smoker" => slot != 2,
            "ShulkerBox" => !stack.name().ends_with("shulker_box"),
            "BrewingStand" if slot == 4 => stack.name() == "minecraft:blaze_powder",
            "BrewingStand" if (1..=3).contains(&slot) => matches!(
                stack.name(),
                "minecraft:glass_bottle"
                    | "minecraft:potion"
                    | "minecraft:splash_potion"
                    | "minecraft:lingering_potion"
            ),
            _ => true,
        }
    }
}

fn storage_kind(name: &str) -> Option<(&'static str, i32, usize, &'static [i32])> {
    Some(match name {
        "chest" | "trapped_chest" => ("Chest", CONTAINER_TYPE_CONTAINER, 27, &[]),
        "barrel" => ("Barrel", CONTAINER_TYPE_CONTAINER, 27, &[CONTAINER_BARREL]),
        "hopper" => ("Hopper", CONTAINER_TYPE_HOPPER, 5, &[]),
        "dispenser" => ("Dispenser", CONTAINER_TYPE_DISPENSER, 9, &[]),
        "dropper" => ("Dropper", CONTAINER_TYPE_DROPPER, 9, &[]),
        "furnace" | "lit_furnace" => (
            "Furnace",
            CONTAINER_TYPE_FURNACE,
            3,
            &[
                CONTAINER_FURNACE_INGREDIENT,
                CONTAINER_FURNACE_FUEL,
                CONTAINER_FURNACE_RESULT,
            ],
        ),
        "blast_furnace" | "lit_blast_furnace" => (
            "BlastFurnace",
            CONTAINER_TYPE_BLAST_FURNACE,
            3,
            &[
                CONTAINER_BLAST_FURNACE_INGREDIENT,
                CONTAINER_FURNACE_FUEL,
                CONTAINER_FURNACE_RESULT,
            ],
        ),
        "smoker" | "lit_smoker" => (
            "Smoker",
            CONTAINER_TYPE_SMOKER,
            3,
            &[
                CONTAINER_SMOKER_INGREDIENT,
                CONTAINER_FURNACE_FUEL,
                CONTAINER_FURNACE_RESULT,
            ],
        ),
        "brewing_stand" => (
            "BrewingStand",
            CONTAINER_TYPE_BREWING_STAND,
            5,
            &[
                CONTAINER_BREWING_STAND_INPUT,
                CONTAINER_BREWING_STAND_RESULT,
                CONTAINER_BREWING_STAND_FUEL,
            ],
        ),
        n if n.ends_with("shulker_box") => (
            "ShulkerBox",
            CONTAINER_TYPE_CONTAINER,
            27,
            &[CONTAINER_SHULKER_BOX],
        ),
        _ => return None,
    })
}

fn paired_position(data: &Compound, pos: BlockPos) -> Option<BlockPos> {
    let Value::Int(x) = data.get("pairx")? else {
        return None;
    };
    let Value::Int(z) = data.get("pairz")? else {
        return None;
    };
    (x.abs_diff(pos[0]).saturating_add(z.abs_diff(pos[2])) == 1).then_some([*x, pos[1], *z])
}

impl Storage {
    fn open(
        level: &mut Level,
        pos: BlockPos,
        actor: &'static str,
        size: usize,
        aliases: &'static [i32],
    ) -> Result<Self> {
        let mut positions = vec![pos];
        if actor == "Chest"
            && let Some(other) = level
                .block_entity(pos)?
                .and_then(|t| paired_position(t, pos))
            && level.block(other)? == level.block(pos)?
            && level
                .block_entity(other)?
                .and_then(|t| paired_position(t, other))
                == Some(pos)
        {
            let runtime_id = level.block(pos)?;
            let facing = level
                .registry
                .state(runtime_id)
                .and_then(|b| b.properties.get("minecraft:cardinal_direction"));
            let first = match facing {
                Some(Value::String(dir)) => match dir.as_str() {
                    "north" => other[0] > pos[0],
                    "south" => other[0] < pos[0],
                    "east" => other[2] > pos[2],
                    "west" => other[2] < pos[2],
                    _ => other < pos,
                },
                _ => other < pos,
            };
            positions.insert(usize::from(!first), other);
        }
        let mut inventory = Inventory::new(size * positions.len());
        inventory.window_aliases = aliases;
        let mut sources = Vec::new();
        for position in positions {
            let runtime_id = level.block(position)?;
            let items = level
                .block_entity(position)?
                .and_then(|t| t.get("Items"))
                .cloned();
            Self::read_items(
                &level.registry,
                &mut inventory,
                sources.len() * size,
                size,
                items.as_ref(),
            )?;
            sources.push(Source {
                position,
                runtime_id,
                items,
            });
        }
        inventory.set_handler(Some(Arc::new(Restrictions(actor))));
        Ok(Self {
            actor,
            sources,
            progress: [0; 3],
            inventory,
        })
    }

    fn read_items(
        registry: &Registry,
        inventory: &mut Inventory,
        start: usize,
        size: usize,
        items: Option<&Value>,
    ) -> Result<()> {
        let Some(Value::List(list)) = items else {
            return Ok(());
        };
        for entry in list {
            let Value::Compound(tag) = entry else {
                continue;
            };
            let Some(Value::Byte(slot)) = tag.get("Slot") else {
                continue;
            };
            let index = usize::from(*slot);
            ensure!(index < size, "invalid block inventory slot");
            inventory.set_item(start + index, Stack::from_disk_nbt(registry, tag.clone())?)?;
        }
        Ok(())
    }

    fn smelter(&self) -> bool {
        matches!(self.actor, "Furnace" | "BlastFurnace" | "Smoker")
    }

    fn update_progress(&mut self, level: &mut Level, id: u8) -> Result<Vec<ContainerSetData>> {
        let fields = if self.smelter() {
            ["CookTime", "BurnTime", "BurnDuration"]
        } else if self.actor == "BrewingStand" {
            ["CookTime", "FuelAmount", "FuelTotal"]
        } else {
            return Ok(Vec::new());
        };
        let data = level.block_entity(self.sources[0].position)?;
        let mut packets = Vec::new();
        for (i, key) in fields.into_iter().enumerate() {
            let value = data.map_or(0, |t| tick::number(t, key));
            if self.progress[i] != value {
                self.progress[i] = value;
                packets.push(ContainerSetData {
                    window_id: id,
                    key: i as i32,
                    value,
                });
            }
        }
        Ok(packets)
    }

    fn collect_experience(&self, level: &mut Level) -> Result<i64> {
        let pos = self.sources[0].position;
        let Some(data) = level.block_entity(pos)? else {
            return Ok(0);
        };
        let xp = tick::number(data, "StoredXPInt");
        if xp <= 0 {
            return Ok(0);
        }
        let mut data = data.clone();
        data.insert("StoredXPInt".into(), Value::Short(0));
        level.set_block_entity(pos, data)?;
        Ok(xp.into())
    }

    fn refresh(&mut self, level: &mut Level, id: u8) -> Result<Vec<InventorySlot>> {
        let mut packets = Vec::new();
        let size = self.inventory.size() / self.sources.len();
        for (part, source) in self.sources.iter_mut().enumerate() {
            let items = level
                .block_entity(source.position)?
                .and_then(|data| data.get("Items"));
            if items == source.items.as_ref() {
                continue;
            }
            let items = items.cloned();
            let mut current = Inventory::new(size);
            Self::read_items(&level.registry, &mut current, 0, size, items.as_ref())?;
            for (index, stack) in current.slots().iter().enumerate() {
                let slot = part * size + index;
                if self.inventory.item(slot)? != stack {
                    self.inventory.set_item(slot, stack.clone())?;
                    packets.push(InventorySlot {
                        window_id: id.into(),
                        slot: slot as u32,
                        new_item: stack.instance(),
                        ..Default::default()
                    });
                }
            }
            source.items = items;
        }
        Ok(packets)
    }

    fn save(&mut self, level: &mut Level) -> Result<()> {
        let size = self.inventory.size() / self.sources.len();
        for (source, part) in self
            .sources
            .iter_mut()
            .zip(self.inventory.slots().chunks(size))
        {
            let mut list = Vec::new();
            for (index, stack) in part.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
                let mut tag = stack.disk_nbt(&level.registry)?;
                tag.insert("Slot".into(), Value::Byte(index.try_into()?));
                list.push(Value::Compound(tag));
            }
            let items = Value::List(list);
            if Some(&items) == source.items.as_ref() {
                continue;
            }
            let mut tag = level
                .block_entity(source.position)?
                .cloned()
                .unwrap_or_default();
            tag.insert("id".into(), Value::String(self.actor.to_owned()));
            tag.insert("Items".into(), items.clone());
            level.set_block_entity(source.position, tag)?;
            source.items = Some(items);
        }
        Ok(())
    }
}

fn bookshelves(level: &mut Level, [x, y, z]: BlockPos) -> Result<u8> {
    let Some(shelf) = level.registry.block_id("minecraft:bookshelf") else {
        return Ok(0);
    };
    let air = level.registry.air();
    let mut count = 0;
    for dx in -1..=1 {
        for dz in -1..=1 {
            for height in y..=y + 1 {
                if (dx == 0 && dz == 0) || level.block([x + dx, height, z + dz])? != air {
                    continue;
                }
                let offsets = [(2 * dx, 2 * dz), (2 * dx, dz), (dx, 2 * dz)];
                let n = if dx == 0 || dz == 0 { 1 } else { 3 };
                for (a, b) in offsets.into_iter().take(n) {
                    if level.block([x + a, height, z + b])? == shelf {
                        count += 1;
                    }
                }
            }
        }
    }
    Ok(count.min(15))
}

impl Player {
    pub fn open_inventory(&mut self) -> Result<()> {
        if self.windows.personal || self.defer_screen(Screen::Inventory)? {
            return Ok(());
        }
        if let Some(window) = &self.windows.block {
            self.finish_window(window.id, true)?;
        }
        self.windows.personal = true;
        self.send(&ContainerOpen {
            window_id: 0,
            container_type: u8::MAX,
            container_position: self.data.position.map(|v| v as i32),
            container_entity_unique_id: -1,
        })
    }

    pub fn open_block_window(&mut self, level: &mut Level, pos: BlockPos) -> Result<bool> {
        if self
            .windows
            .block
            .as_ref()
            .is_some_and(|w| w.pos == pos && w.dimension == level.dimension.id())
        {
            return Ok(true);
        }
        let runtime_id = level.block(pos)?;
        let registry = level.registry.clone();
        let Some(name) = registry
            .state(runtime_id)
            .and_then(|s| s.name.strip_prefix("minecraft:"))
        else {
            return Ok(false);
        };
        let mut storage = None;
        let (kind, station) = match name {
            "crafting_table" => (CONTAINER_TYPE_WORKBENCH, Workstation::CraftingTable),
            "anvil" | "chipped_anvil" | "damaged_anvil" => {
                (CONTAINER_TYPE_ANVIL, Workstation::Anvil)
            }
            "stonecutter_block" | "stonecutter" => {
                (CONTAINER_TYPE_STONECUTTER, Workstation::Stonecutter)
            }
            "loom" => (CONTAINER_TYPE_LOOM, Workstation::Loom),
            "grindstone" => (CONTAINER_TYPE_GRINDSTONE, Workstation::Grindstone),
            "smithing_table" => (CONTAINER_TYPE_SMITHING_TABLE, Workstation::SmithingTable),
            "beacon" => {
                let strength = match level.block_entity(pos)?.and_then(|data| data.get("Levels")) {
                    Some(Value::Int(n)) => (*n).clamp(0, 4) as u8,
                    _ => 0,
                };
                (
                    CONTAINER_TYPE_BEACON,
                    Workstation::Beacon { level: strength },
                )
            }
            "enchanting_table" => {
                let seed = self.data.extra["EnchantmentSeed"]
                    .as_i64()
                    .unwrap_or_else(|| rand::random::<i64>() & i64::MAX);
                self.data.extra["EnchantmentSeed"] = seed.into();
                (
                    CONTAINER_TYPE_ENCHANTMENT,
                    Workstation::EnchantingTable {
                        seed: seed as u64,
                        bookshelves: bookshelves(level, pos)?,
                    },
                )
            }
            "ender_chest" => (CONTAINER_TYPE_CONTAINER, Workstation::Personal),
            "lectern" => (CONTAINER_TYPE_LECTERN, Workstation::Personal),
            _ => {
                let Some((actor, kind, size, aliases)) = storage_kind(name) else {
                    return Ok(false);
                };
                storage = Some(Storage::open(level, pos, actor, size, aliases)?);
                (kind, Workstation::Personal)
            }
        };
        if let Some(chest) = &storage
            && chest.actor == "Chest"
        {
            for source in &chest.sources {
                let [x, y, z] = source.position;
                let above = level.block([x, y + 1, z])?;
                if above != registry.air()
                    && level.blocks.get(above).is_none_or(|block| block.filter > 2)
                {
                    return Ok(true);
                }
            }
        }
        if self.defer_screen(Screen::Block(level.dimension.id(), pos))? {
            return Ok(true);
        }
        if let Some(current) = &self.windows.block {
            self.finish_window(current.id, true)?;
        }
        if self.windows.personal {
            self.finish_window(0, true)?;
        }
        self.windows.counter = self.windows.counter % 99 + 1;
        let id = self.windows.counter;
        self.send(&ContainerOpen {
            window_id: id,
            container_type: kind as u8,
            container_position: pos,
            container_entity_unique_id: -1,
        })?;
        if kind == CONTAINER_TYPE_LECTERN {
            return Ok(true);
        }
        self.data.inventory.workstation = station;
        let ender = name == "ender_chest";
        let animated = matches!(name, "chest" | "trapped_chest" | "ender_chest")
            || name.ends_with("shulker_box");
        if animated {
            self.animate_window(pos, true)?;
        }
        if ender {
            self.send(&self.data.inventory.ender_chest.content(id.into()))?;
        } else if let Some(s) = &storage {
            self.send(&s.inventory.content(id.into()))?;
        }
        self.windows.block = Some(Window {
            id,
            kind: kind as u8,
            pos,
            dimension: level.dimension.id(),
            runtime_id,
            ender,
            animated,
            storage,
        });
        Ok(true)
    }

    fn animate_window(&self, position: BlockPos, open: bool) -> Result<()> {
        self.send(&BlockEvent {
            position,
            event_type: BLOCK_EVENT_CHANGE_CHEST_STATE,
            event_data: i32::from(open),
        })
    }

    pub fn close_window(&mut self, id: u8) -> Result<()> {
        if id == u8::MAX {
            self.windows.personal = false;
            if let Some(window) = &self.windows.block {
                return self.finish_window(window.id, true);
            }
            self.data.inventory.close_crafting();
            return self.sync_inventory();
        }
        self.finish_window(id, false)
    }

    fn finish_window(&mut self, id: u8, server_side: bool) -> Result<()> {
        let mut kind = 0;
        if id == 0 {
            self.windows.personal = false;
        } else if self
            .windows
            .block
            .as_ref()
            .is_some_and(|window| window.id == id)
        {
            let window = self.windows.block.take().expect("active window");
            kind = window.kind;
            if window.animated {
                self.animate_window(window.pos, false)?;
            }
        } else {
            return self.send(&ContainerClose {
                window_id: id,
                container_type: kind,
                server_side,
            });
        }
        self.data.inventory.close_crafting();
        self.send(&ContainerClose {
            window_id: id,
            container_type: kind,
            server_side,
        })?;
        self.sync_inventory()?;
        self.send(&self.data.inventory.ui().content(WINDOW_IDUI as u32))
    }

    pub(super) fn refresh_window(&mut self, level: &mut Level) -> Result<()> {
        let Some(window) = self.windows.block.as_mut() else {
            return Ok(());
        };
        let id = window.id;
        let dist: f64 = self
            .data
            .position
            .iter()
            .zip(window.pos)
            .map(|(a, b)| (a - f64::from(b) - 0.5).powi(2))
            .sum();
        if window.dimension != level.dimension.id() || dist > 64. || self.data.living.dead() {
            return self.finish_window(id, true);
        }
        let current = level.block(window.pos)?;
        if current != window.runtime_id {
            let kind = level
                .registry
                .state(current)
                .and_then(|s| s.name.strip_prefix("minecraft:"))
                .and_then(storage_kind);
            if let Some(storage) = window.storage.as_mut()
                && (storage.smelter() || storage.actor == "BrewingStand")
                && kind.is_some_and(|(actor, _, _, _)| storage.actor == actor)
            {
                window.runtime_id = current;
                storage.sources[0].runtime_id = current;
            } else {
                return self.finish_window(id, true);
            }
        }
        if let Some(storage) = window.storage.as_mut() {
            for source in &storage.sources {
                if level.block(source.position)? != source.runtime_id {
                    return self.finish_window(id, true);
                }
            }
            let packets = storage.refresh(level, id)?;
            let progress = storage.update_progress(level, id)?;
            for packet in packets {
                self.send(&packet)?;
            }
            for packet in progress {
                self.send(&packet)?;
            }
        }
        Ok(())
    }

    pub(super) fn inventory_request(
        &mut self,
        packet: &ItemStackRequest,
        catalog: &Catalog,
        level: &mut Level,
    ) -> Result<()> {
        self.refresh_window(level)?;
        if self.virtual_window().is_some() && !self.windows.closing {
            return self.virtual_request(packet, catalog, level);
        }
        let storage = self.windows.block.as_mut().and_then(|w| w.storage.as_mut());
        let inv = &mut self.data.inventory;
        let old = self.data.living.experience;
        let creative = self.data.game_mode == 1;
        let reply = if let Some(storage) = storage {
            let ids: Vec<_> = storage.inventory.slots().iter().map(Stack::id).collect();
            let reply = inv.request_with_experience(
                packet,
                catalog,
                creative,
                Some(&mut storage.inventory),
                &mut self.data.living.experience,
            );
            if storage.smelter() && ids[2] != storage.inventory.item(2)?.id() {
                self.data
                    .living
                    .experience
                    .add(storage.collect_experience(level)?);
            }
            if storage.inventory.slots().iter().map(Stack::id).ne(ids) {
                storage.save(level)?;
            }
            reply
        } else if self.windows.block.as_ref().is_some_and(|w| w.ender) {
            let mut ender = std::mem::replace(&mut inv.ender_chest, Inventory::new(27));
            let reply = inv.request_with_experience(
                packet,
                catalog,
                creative,
                Some(&mut ender),
                &mut self.data.living.experience,
            );
            inv.ender_chest = ender;
            reply
        } else {
            inv.request_with_experience(
                packet,
                catalog,
                creative,
                None,
                &mut self.data.living.experience,
            )
        };
        self.send(&reply)?;
        if let Some((primary, secondary)) = self.data.inventory.take_beacon_effects()
            && let Some(window) = &self.windows.block
        {
            let pos = window.pos;
            let mut data = level.block_entity(pos)?.cloned().unwrap_or_default();
            data.insert("id".into(), Value::String("Beacon".into()));
            data.insert("Primary".into(), Value::Int(primary));
            data.insert("Secondary".into(), Value::Int(secondary));
            level.set_block_entity(pos, data.clone())?;
            self.send(&BlockActorData {
                position: pos,
                nbt_data: data,
            })?;
        }
        if old != self.data.living.experience {
            self.send(&self.attributes())?;
        }
        if let Workstation::EnchantingTable { seed, .. } = self.data.inventory.workstation {
            self.data.extra["EnchantmentSeed"] = (seed as i64).into();
            self.send(&self.data.inventory.enchanting_options())?;
        }
        Ok(())
    }
}

pub(super) fn place_container(level: &mut Level, pos: BlockPos, held: &Stack) -> Result<()> {
    let Some(name) = held.name().strip_prefix("minecraft:") else {
        return Ok(());
    };
    let Some((actor, _, _, _)) = storage_kind(name) else {
        return Ok(());
    };
    let mut data = Compound::from([
        ("id".into(), Value::String(actor.into())),
        ("Items".into(), Value::List(vec![])),
    ]);
    if !held.custom_name().is_empty() {
        data.insert(
            "CustomName".into(),
            Value::String(held.custom_name().into()),
        );
    }
    if actor == "ShulkerBox" {
        for key in ["Items", "CustomName", "facing"] {
            if let Some(value) = held.nbt().get(key) {
                data.insert(key.into(), value.clone());
            }
        }
    }
    if actor == "Chest" {
        let state = level.block(pos)?;
        let dir = level
            .registry
            .state(state)
            .and_then(|b| b.properties.get("minecraft:cardinal_direction"));
        let axis = match dir {
            Some(Value::String(d)) if d == "east" || d == "west" => 2,
            _ => 0,
        };
        for sign in [-1, 1] {
            let mut other = pos;
            other[axis] += sign;
            if level.block(other)? != state {
                continue;
            }
            let mut paired = level.block_entity(other)?.cloned().unwrap_or_default();
            if paired_position(&paired, other).is_some() {
                continue;
            }
            paired.insert("id".into(), Value::String(actor.into()));
            for (key, index) in [("pairx", 0), ("pairz", 2)] {
                paired.insert(key.into(), Value::Int(pos[index]));
                data.insert(key.into(), Value::Int(other[index]));
            }
            level.set_block_entity(other, paired)?;
            break;
        }
    }
    level.set_block_entity(pos, data)
}

pub(super) fn container_drops(level: &mut Level, pos: BlockPos) -> Result<Vec<Stack>> {
    let id = level.block(pos)?;
    let registry = level.registry.clone();
    let Some(name) = registry
        .state(id)
        .and_then(|s| s.name.strip_prefix("minecraft:"))
    else {
        return Ok(Vec::new());
    };
    let Some((actor, _, size, _)) = storage_kind(name) else {
        return Ok(Vec::new());
    };
    let mut data = level.block_entity(pos)?.cloned().unwrap_or_default();
    if actor == "ShulkerBox" {
        data.retain(|key, _| matches!(key.as_str(), "id" | "Items" | "CustomName" | "facing"));
        let mut stack = Stack::new(&registry, name, 1)?;
        if let Some(Value::String(custom)) = data.get("CustomName") {
            stack = stack.with_custom_name(custom);
        }
        let mut nbt = stack.nbt().clone();
        nbt.extend(data);
        return Ok(vec![stack.with_nbt(nbt)]);
    }
    if actor == "Chest"
        && let Some(other) = paired_position(&data, pos)
        && let Some(mut paired) = level.block_entity(other)?.cloned()
        && paired_position(&paired, other) == Some(pos)
    {
        paired.remove("pairx");
        paired.remove("pairz");
        level.set_block_entity(other, paired)?;
    }
    let mut inventory = Inventory::new(size);
    Storage::read_items(&registry, &mut inventory, 0, size, data.get("Items"))?;
    Ok(inventory.clear())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn level() -> Result<Level> {
        let registry = Arc::new(Registry::vanilla()?);
        let blocks = Arc::new(Blocks::vanilla(&registry)?);
        let dim = Dimension::Overworld;
        let mut level = Level::new(
            dim,
            registry.clone(),
            blocks,
            Box::new(flat(dim, &registry)?),
            None,
        );
        level.relight_changes = false;
        Ok(level)
    }

    #[test]
    fn linked_chests_persist_both_halves_and_refresh_other_viewers() -> Result<()> {
        let mut world = level()?;
        let left = [15, 70, 15];
        let right = [16, 70, 15];
        let id = world
            .registry
            .block_id("minecraft:chest")
            .context("chest")?;
        for (pos, pair) in [(left, right), (right, left)] {
            world.set_block(pos, id)?;
            world.set_block_entity(
                pos,
                Compound::from([
                    ("pairx".into(), Value::Int(pair[0])),
                    ("pairz".into(), Value::Int(pair[2])),
                    ("CustomName".into(), Value::String("Supplies".into())),
                ]),
            )?;
        }
        let mut first = Storage::open(&mut world, left, "Chest", 27, &[])?;
        let mut second = Storage::open(&mut world, right, "Chest", 27, &[])?;
        assert_eq!(first.inventory.size(), 54);
        let diamond = Stack::new(&world.registry, "diamond", 3)?;
        let sword = Stack::new(&world.registry, "iron_sword", 1)?.with_damage(22);
        first.inventory.set_item(4, diamond.clone())?;
        first.inventory.set_item(41, sword.clone())?;
        first.save(&mut world)?;
        let updates = second.refresh(&mut world, 17)?;
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].window_id, 17);
        assert!(second.inventory.contains(&diamond));
        assert!(second.inventory.contains(&sword));
        assert!(second.refresh(&mut world, 17)?.is_empty());
        let reread = Storage::open(&mut world, left, "Chest", 27, &[])?;
        assert_eq!(reread.inventory.item(4)?, &diamond);
        assert_eq!(reread.inventory.item(41)?, &sword);
        assert_eq!(
            world
                .block_entity(right)?
                .and_then(|tag| tag.get("CustomName")),
            Some(&Value::String("Supplies".into()))
        );
        Ok(())
    }

    #[test]
    fn bookshelves_must_have_an_air_gap() -> Result<()> {
        let mut world = level()?;
        let shelf = world
            .registry
            .block_id("minecraft:bookshelf")
            .context("shelf")?;
        let center = [1, 70, 1];
        world.set_block([3, 70, 1], shelf)?;
        world.set_block([3, 71, 1], shelf)?;
        assert_eq!(bookshelves(&mut world, center)?, 2);
        world.set_block([2, 70, 1], shelf)?;
        assert_eq!(bookshelves(&mut world, center)?, 1);
        Ok(())
    }
}
