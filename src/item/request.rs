use super::inventory::Prediction;
use super::{Catalog, Inventory, InventoryAction, PlayerInventory, Stack, Workstation};
use crate::entity::Experience;
use anyhow::{Context, Result, bail, ensure};
use rustytunnel::protocol::{
    FullContainerName, ItemStackRequest, ItemStackRequestData, ItemStackResponse,
    ItemStackResponseData, StackRequestAction::*, StackRequestSlotInfo, StackResponseContainerInfo,
    StackResponseSlotInfo, TransferStackRequestAction, constants::*,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Slot {
    container: u8,
    pub(super) index: u8,
}

impl Slot {
    pub(super) fn new(container: i32, index: u8) -> Self {
        Self {
            container: container as u8,
            index,
        }
    }

    fn parse(slot: &StackRequestSlotInfo) -> Result<Self> {
        ensure!(
            slot.container.dynamic_container_id.is_none(),
            "unexpected dynamic container"
        );
        Ok(Self {
            container: slot.container.container_id,
            index: slot.slot,
        })
    }

    fn key(self) -> (u8, u8) {
        match i32::from(self.container) {
            CONTAINER_HOT_BAR | CONTAINER_INVENTORY => {
                (CONTAINER_COMBINED_HOT_BAR_AND_INVENTORY as u8, self.index)
            }
            CONTAINER_OFFHAND => (self.container, 0),
            CONTAINER_BARREL
            | CONTAINER_SHULKER_BOX
            | CONTAINER_FURNACE_INGREDIENT
            | CONTAINER_FURNACE_RESULT
            | CONTAINER_FURNACE_FUEL
            | CONTAINER_BLAST_FURNACE_INGREDIENT
            | CONTAINER_SMOKER_INGREDIENT
            | CONTAINER_BREWING_STAND_INPUT
            | CONTAINER_BREWING_STAND_RESULT
            | CONTAINER_BREWING_STAND_FUEL => (CONTAINER_LEVEL_ENTITY as u8, self.index),
            _ => (self.container, self.index),
        }
    }

    fn accepts(self, stack: &Stack) -> bool {
        let name = stack.name();
        if stack.is_empty() {
            return true;
        }
        match i32::from(self.container) {
            CONTAINER_ARMOR => match self.index {
                0 => {
                    name.ends_with("_helmet")
                        || name.ends_with("_skull")
                        || name.ends_with("_head")
                        || name == "minecraft:carved_pumpkin"
                }
                1 => name.ends_with("_chestplate") || name == "minecraft:elytra",
                2 => name.ends_with("_leggings"),
                3 => name.ends_with("_boots"),
                _ => false,
            },
            CONTAINER_OFFHAND => matches!(
                name,
                "minecraft:shield"
                    | "minecraft:totem_of_undying"
                    | "minecraft:arrow"
                    | "minecraft:firework_rocket"
                    | "minecraft:filled_map"
                    | "minecraft:nautilus_shell"
            ),
            _ => true,
        }
    }
}

impl PlayerInventory {
    fn inventory(&self, slot: Slot) -> Result<&Inventory> {
        match i32::from(slot.container) {
            CONTAINER_HOT_BAR | CONTAINER_COMBINED_HOT_BAR_AND_INVENTORY | CONTAINER_INVENTORY => {
                Ok(&self.main)
            }
            CONTAINER_ARMOR => Ok(&self.armour),
            CONTAINER_OFFHAND => Ok(&self.offhand),
            CONTAINER_CURSOR if slot.index == 0 => Ok(&self.ui),
            CONTAINER_CREATED_OUTPUT if slot.index == 50 => Ok(&self.ui),
            id if self.workstation.accepts(id, slot.index) => Ok(&self.ui),
            _ => bail!("invalid container or slot"),
        }
    }

    pub(super) fn grid(&self) -> std::ops::Range<u8> {
        if self.workstation == Workstation::CraftingTable {
            32..41
        } else {
            28..32
        }
    }

    pub fn request(
        &mut self,
        packet: &ItemStackRequest,
        catalog: &Catalog,
        creative: bool,
    ) -> ItemStackResponse {
        self.request_with_container(packet, catalog, creative, None)
    }

    pub fn request_with_container(
        &mut self,
        packet: &ItemStackRequest,
        catalog: &Catalog,
        creative: bool,
        window: Option<&mut Inventory>,
    ) -> ItemStackResponse {
        self.request_with_experience(
            packet,
            catalog,
            creative,
            window,
            &mut Experience::default(),
        )
    }

    pub fn request_with_experience(
        &mut self,
        packet: &ItemStackRequest,
        catalog: &Catalog,
        creative: bool,
        mut window: Option<&mut Inventory>,
        experience: &mut Experience,
    ) -> ItemStackResponse {
        let responses = packet
            .requests
            .iter()
            .map(|req| self.request_one(req, catalog, creative, window.as_deref_mut(), experience))
            .collect();
        ItemStackResponse { responses }
    }

    pub(crate) fn request_one(
        &mut self,
        req: &ItemStackRequestData,
        catalog: &Catalog,
        creative: bool,
        window: Option<&mut Inventory>,
        experience: &mut Experience,
    ) -> ItemStackResponseData {
        let mut tx = Transaction {
            player: self,
            experience: *experience,
            window,
            id: req.request_id,
            changes: BTreeMap::new(),
            results: Vec::new(),
            drop: None,
            beacon_effects: None,
            reroll_seed: false,
        };
        match tx.apply(req, catalog, creative) {
            Ok(()) => {
                *experience = tx.experience;
                tx.commit()
            }
            Err(_) => ItemStackResponseData {
                request_id: req.request_id,
                status: ITEM_STACK_RESPONSE_STATUS_ERROR as u8,
                ..Default::default()
            },
        }
    }
}

pub(super) struct Transaction<'a> {
    pub(super) experience: Experience,
    pub(super) player: &'a mut PlayerInventory,
    window: Option<&'a mut Inventory>,
    id: i32,
    changes: BTreeMap<(u8, u8), (Slot, Stack)>,
    results: Vec<Stack>,
    drop: Option<Stack>,
    pub(super) beacon_effects: Option<(i32, i32)>,
    reroll_seed: bool,
}

impl Transaction<'_> {
    fn inventory(&self, slot: Slot) -> Result<&Inventory> {
        if matches!(
            i32::from(slot.key().0),
            CONTAINER_LEVEL_ENTITY | CONTAINER_VIRTUAL_CONTAINER
        ) {
            let window = self.window.as_deref().context("no open container")?;
            let id = i32::from(slot.container);
            ensure!(
                window.window_aliases.contains(&id)
                    || (id == CONTAINER_LEVEL_ENTITY
                        && !window.window_aliases.contains(&CONTAINER_VIRTUAL_CONTAINER)),
                "invalid window type"
            );
            Ok(window)
        } else {
            self.player.inventory(slot)
        }
    }

    pub(super) fn read(&self, slot: Slot) -> Result<&Stack> {
        let inventory = self.inventory(slot)?;
        if let Some((_, stack)) = self.changes.get(&slot.key()) {
            return Ok(stack);
        }
        inventory.item(slot.key().1.into())
    }

    fn allow(&self, slot: Slot, action: InventoryAction, stack: &Stack) -> Result<()> {
        if let Some(h) = self.inventory(slot)?.handler() {
            ensure!(
                h.allow(action, slot.key().1.into(), stack),
                "action rejected by inventory"
            );
        }
        Ok(())
    }

    fn verified(&mut self, slot: &StackRequestSlotInfo) -> Result<(Slot, Stack)> {
        let source = Slot::parse(slot)?;
        let id = slot.stack_network_id;
        self.player.changes.retain_mut(|prior| {
            if id >= 0 {
                prior.slots.remove(&source.key());
            }
            !prior.slots.is_empty() && prior.created.elapsed() <= Duration::from_secs(5)
        });
        ensure!(
            self.player.changes.len() <= 256,
            "too many unacknowledged inventory changes"
        );
        let stack = self.read(source)?;
        ensure!(
            !stack.provided_lapis(),
            "lapis belongs to the enchanting table"
        );
        let expected = if id >= 0 {
            id
        } else if id == self.id {
            self.changes
                .get(&source.key())
                .context("invalid prediction")?
                .1
                .id()
        } else {
            *self
                .player
                .changes
                .iter()
                .rev()
                .find(|prior| prior.id == id)
                .and_then(|prior| prior.slots.get(&source.key()))
                .context("unknown prediction")?
        };
        ensure!(stack.id() == expected, "stack ID mismatch");
        Ok((source, stack.clone()))
    }

    pub(super) fn set(&mut self, slot: Slot, stack: Stack) -> Result<()> {
        self.read(slot)?;
        ensure!(
            slot.accepts(&stack)
                && stack.count() <= stack.max_count()
                && self.inventory(slot)?.accepts(slot.key().1.into(), &stack),
            "item cannot be placed here"
        );
        self.changes.insert(slot.key(), (slot, stack));
        Ok(())
    }

    fn transfer(&mut self, action: &TransferStackRequestAction) -> Result<()> {
        let (from, mut a) = self.verified(&action.source)?;
        let (to, mut b) = self.verified(&action.destination)?;
        ensure!(
            from.key() != to.key() && i32::from(to.container) != CONTAINER_CREATED_OUTPUT,
            "invalid destination"
        );
        let part = a.with_count(action.count.into());
        b.transfer(&mut a, action.count.into())?;
        self.allow(from, InventoryAction::Take, &part)?;
        self.allow(to, InventoryAction::Place, &part)?;
        self.set(from, a)?;
        self.set(to, b)
    }

    pub(super) fn produce(&mut self, items: Vec<Stack>) -> Result<()> {
        ensure!(
            !items.is_empty() && self.results.iter().all(Stack::is_empty),
            "missing or unclaimed results"
        );
        self.results = items;
        if self.results.len() == 1 {
            self.create(0)?;
        }
        Ok(())
    }

    fn create(&mut self, index: u8) -> Result<()> {
        let result = self
            .results
            .get_mut(usize::from(index))
            .context("missing result")?;
        ensure!(!result.is_empty(), "result already collected");
        let item = std::mem::take(result);
        self.set(Slot::new(CONTAINER_CREATED_OUTPUT, 50), item)
    }

    fn apply(
        &mut self,
        req: &ItemStackRequestData,
        catalog: &Catalog,
        creative: bool,
    ) -> Result<()> {
        let mut ignore_destroy = false;
        for (i, action) in req.actions.iter().enumerate() {
            match action {
                TakeStackRequestAction(a) => self.transfer(&a.transfer_stack_request_action)?,
                PlaceStackRequestAction(a) => self.transfer(&a.transfer_stack_request_action)?,
                SwapStackRequestAction(a) => {
                    let (src, x) = self.verified(&a.source)?;
                    let (dst, y) = self.verified(&a.destination)?;
                    ensure!(
                        src.key() != dst.key()
                            && i32::from(dst.container) != CONTAINER_CREATED_OUTPUT,
                        "invalid swap"
                    );
                    self.allow(src, InventoryAction::Take, &x)?;
                    self.allow(src, InventoryAction::Place, &y)?;
                    self.allow(dst, InventoryAction::Take, &y)?;
                    self.allow(dst, InventoryAction::Place, &x)?;
                    self.set(src, y)?;
                    self.set(dst, x)?;
                }
                BeaconPaymentStackRequestAction(a) => {
                    self.beacon(a.primary_effect, a.secondary_effect)?;
                    ignore_destroy = true;
                }
                DestroyStackRequestAction(_) if ignore_destroy => ignore_destroy = false,
                DestroyStackRequestAction(a) => {
                    ensure!(creative, "cannot destroy items");
                    let (slot, mut stack) = self.verified(&a.source)?;
                    ensure!(
                        stack.decrement(a.count.into()) == u16::from(a.count),
                        "insufficient items"
                    );
                    self.set(slot, stack)?;
                }
                DropStackRequestAction(a) => {
                    ensure!(i + 1 == req.actions.len(), "drop must be last");
                    let (slot, mut stack) = self.verified(&a.source)?;
                    let count = u16::from(a.count);
                    ensure!(count > 0 && count <= stack.count(), "invalid drop amount");
                    let dropped = stack.with_count(count);
                    self.allow(slot, InventoryAction::Drop, &dropped)?;
                    self.drop = Some(dropped);
                    stack.decrement(count);
                    self.set(slot, stack)?;
                }
                MineBlockStackRequestAction(a) => {
                    ensure!((0..9).contains(&a.hotbar_slot), "invalid hotbar slot");
                    let (slot, stack) = self.verified(&StackRequestSlotInfo {
                        container: FullContainerName {
                            container_id: CONTAINER_INVENTORY as u8,
                            ..Default::default()
                        },
                        slot: a.hotbar_slot as u8,
                        stack_network_id: a.stack_network_id,
                    })?;
                    self.set(slot, stack)?;
                }
                CraftCreativeStackRequestAction(a) => {
                    ensure!(creative, "creative mode required");
                    let item = catalog.creative_item(a.creative_item_network_id)?;
                    self.produce(vec![item.with_count(item.max_count())])?;
                }
                CraftLoomRecipeStackRequestAction(a) => {
                    self.loom(&a.pattern, a.times_crafted.into())?
                }
                CraftGrindstoneRecipeStackRequestAction(_) => self.grindstone(catalog)?,
                CraftRecipeOptionalStackRequestAction(a) => {
                    let name = if req.filter_strings.is_empty() {
                        None
                    } else {
                        Some(
                            req.filter_strings
                                .get(usize::try_from(a.filter_string_index)?)
                                .context("invalid name index")?
                                .as_str(),
                        )
                    };
                    self.anvil(name, creative)?;
                }
                CreateStackRequestAction(a) => self.create(a.results_slot)?,
                CraftRecipeStackRequestAction(a) => {
                    if let Workstation::EnchantingTable { seed, bookshelves } =
                        self.player.workstation
                    {
                        self.enchant(catalog, a.recipe_network_id, creative, seed, bookshelves)?;
                        self.reroll_seed = true;
                    } else {
                        self.craft(catalog, a.recipe_network_id, a.number_of_crafts, false)?
                    }
                }
                AutoCraftRecipeStackRequestAction(a) => {
                    self.craft(catalog, a.recipe_network_id, a.number_of_crafts, true)?
                }
                ConsumeStackRequestAction(_) | CraftResultsDeprecatedStackRequestAction(_) => {}
                _ => bail!("unsupported action"),
            }
        }
        Ok(())
    }

    fn commit(mut self) -> ItemStackResponseData {
        let mut grouped = BTreeMap::<u8, Vec<StackResponseSlotInfo>>::new();
        let mut changed = BTreeMap::new();
        for (key, (slot, item)) in self.changes {
            let inv = match i32::from(key.0) {
                CONTAINER_COMBINED_HOT_BAR_AND_INVENTORY => &mut self.player.main,
                CONTAINER_ARMOR => &mut self.player.armour,
                CONTAINER_OFFHAND => &mut self.player.offhand,
                CONTAINER_LEVEL_ENTITY | CONTAINER_VIRTUAL_CONTAINER => self
                    .window
                    .as_deref_mut()
                    .expect("validated open container"),
                _ => &mut self.player.ui,
            };
            changed.insert(key, item.id());
            grouped
                .entry(slot.container)
                .or_default()
                .push(StackResponseSlotInfo {
                    slot: slot.index,
                    hotbar_slot: slot.index,
                    count: item.count() as u8,
                    stack_network_id: item.id(),
                    durability_correction: item.damage(),
                    ..Default::default()
                });
            inv.replace(key.1.into(), item);
        }
        if self.id < 0 && !changed.is_empty() {
            self.player.changes.push_back(Prediction {
                id: self.id,
                created: Instant::now(),
                slots: changed,
            });
            if self.player.changes.len() > 257 {
                self.player.changes.pop_front();
            }
        }
        if self.reroll_seed
            && let Workstation::EnchantingTable { seed, .. } = &mut self.player.workstation
        {
            *seed = rand::random::<u64>() & i64::MAX as u64;
        }
        if let Some(effects) = self.beacon_effects {
            self.player.beacon_effects = Some(effects);
        }
        if let Some(stack) = self.drop {
            self.player.drops.push(stack);
        }
        let container_info = grouped
            .into_iter()
            .map(|(container_id, slot_info)| StackResponseContainerInfo {
                container: FullContainerName {
                    container_id,
                    ..Default::default()
                },
                slot_info,
            })
            .collect();
        ItemStackResponseData {
            request_id: self.id,
            container_info,
            ..Default::default()
        }
    }
}
