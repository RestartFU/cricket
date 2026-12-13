use super::{Stack, Workstation};
use anyhow::{Context, Result, ensure};
use rustytunnel::protocol::{InventoryContent, constants::*};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Debug,
    sync::Arc,
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventoryAction {
    Take,
    Place,
    Drop,
}

pub trait InventoryHandler: Debug + Send + Sync {
    fn accepts(&self, _slot: usize, _item: &Stack) -> bool {
        true
    }

    fn allow(&self, _action: InventoryAction, _slot: usize, _item: &Stack) -> bool {
        true
    }

    fn changed(&self, _slot: usize, _before: &Stack, _after: &Stack) {}
}

#[derive(Clone, Debug)]
pub(super) struct Prediction {
    pub id: i32,
    pub created: Instant,
    pub slots: BTreeMap<(u8, u8), i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Inventory {
    pub(super) slots: Vec<Stack>,
    #[serde(skip)]
    handler: Option<Arc<dyn InventoryHandler>>,
    #[serde(skip)]
    pub(crate) window_aliases: &'static [i32],
}

impl Inventory {
    pub fn new(size: usize) -> Self {
        assert!(size > 0, "inventory size must be at least 1");
        Self {
            slots: vec![Stack::default(); size],
            handler: None,
            window_aliases: &[],
        }
    }

    pub fn size(&self) -> usize {
        self.slots.len()
    }

    pub fn slots(&self) -> &[Stack] {
        &self.slots
    }

    pub fn items(&self) -> impl Iterator<Item = &Stack> {
        self.slots.iter().filter(|s| !s.is_empty())
    }

    pub fn item(&self, slot: usize) -> Result<&Stack> {
        self.slots.get(slot).context("slot is out of range")
    }

    pub fn set_handler(&mut self, handler: Option<Arc<dyn InventoryHandler>>) {
        self.handler = handler;
    }

    pub fn handler(&self) -> Option<&dyn InventoryHandler> {
        self.handler.as_deref()
    }

    pub(super) fn accepts(&self, slot: usize, stack: &Stack) -> bool {
        self.handler().is_none_or(|h| h.accepts(slot, stack))
    }

    pub(super) fn replace(&mut self, slot: usize, stack: Stack) -> Stack {
        let before = std::mem::replace(&mut self.slots[slot], stack);
        if let Some(h) = self.handler() {
            h.changed(slot, &before, &self.slots[slot]);
        }
        before
    }

    pub fn set_item(&mut self, slot: usize, mut stack: Stack) -> Result<()> {
        self.item(slot)?;
        if stack.count() > stack.max_count() {
            stack = stack.with_count(stack.max_count());
        }
        ensure!(self.accepts(slot, &stack), "item rejected by inventory");
        self.replace(slot, stack);
        Ok(())
    }

    pub fn take(&mut self, slot: usize, count: u16) -> Result<Stack> {
        let source = self.item(slot)?;
        let count = count.min(source.count());
        if count == 0 {
            return Ok(Stack::default());
        }
        let taken = source.with_count(count);
        self.set_item(slot, source.with_count(source.count() - count))?;
        Ok(taken)
    }

    pub fn swap(&mut self, a: usize, b: usize) -> Result<()> {
        let first = self.item(a)?;
        let second = self.item(b)?;
        ensure!(
            self.accepts(a, second) && self.accepts(b, first),
            "invalid swap"
        );
        self.slots.swap(a, b);
        if let Some(h) = self.handler() {
            h.changed(a, &self.slots[b], &self.slots[a]);
            h.changed(b, &self.slots[a], &self.slots[b]);
        }
        Ok(())
    }

    pub fn add(&mut self, mut stack: Stack) -> u16 {
        let count = stack.count();
        for empty in [false, true] {
            for slot in 0..self.size() {
                if stack.is_empty() {
                    return count;
                }
                let item = &self.slots[slot];
                if item.is_empty() != empty || !item.comparable(&stack) {
                    continue;
                }
                let target = if empty { &stack } else { item };
                let n = stack
                    .count()
                    .min(target.max_count().saturating_sub(item.count()));
                if n > 0
                    && self
                        .set_item(slot, target.with_count(item.count() + n))
                        .is_ok()
                {
                    stack.decrement(n);
                }
            }
        }
        count - stack.count()
    }

    pub fn remove(&mut self, stack: &Stack) -> u16 {
        self.remove_where(stack.count(), |s| stack.comparable(s))
    }

    pub fn remove_where(&mut self, count: u16, mut predicate: impl FnMut(&Stack) -> bool) -> u16 {
        let mut remaining = count;
        for index in 0..self.size() {
            if remaining == 0 {
                break;
            }
            let slot = &self.slots[index];
            if !slot.is_empty()
                && predicate(slot)
                && let Ok(taken) = self.take(index, remaining)
            {
                remaining -= taken.count();
            }
        }
        count - remaining
    }

    pub fn contains(&self, stack: &Stack) -> bool {
        self.contains_where(stack.count(), |s| stack.comparable(s))
    }

    pub fn contains_where(
        &self,
        mut count: u16,
        mut predicate: impl FnMut(&Stack) -> bool,
    ) -> bool {
        for stack in self.items() {
            if predicate(stack) {
                count = count.saturating_sub(stack.count());
                if count == 0 {
                    return true;
                }
            }
        }
        count == 0
    }

    pub fn first_empty(&self) -> Option<usize> {
        self.slots.iter().position(Stack::is_empty)
    }

    pub fn first(&self, stack: &Stack) -> Option<usize> {
        self.first_where(|s| s.comparable(stack))
    }

    pub fn first_where(&self, mut predicate: impl FnMut(&Stack) -> bool) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| !s.is_empty() && predicate(s))
    }

    pub fn merge(&self, other: &Self) -> Self {
        Self {
            slots: self
                .slots
                .iter()
                .chain(other.slots.iter())
                .cloned()
                .collect(),
            handler: None,
            window_aliases: &[],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items().next().is_none()
    }

    pub fn clear(&mut self) -> Vec<Stack> {
        let mut removed = Vec::new();
        for i in 0..self.size() {
            if !self.slots[i].is_empty() && self.accepts(i, &Stack::default()) {
                removed.push(self.replace(i, Stack::default()));
            }
        }
        removed
    }

    pub fn content(&self, window_id: u32) -> InventoryContent {
        InventoryContent {
            window_id,
            content: self.slots.iter().map(Stack::instance).collect(),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayerInventory {
    #[serde(deserialize_with = "slots::<36,_>")]
    pub main: Inventory,
    #[serde(default = "ender_chest", deserialize_with = "slots::<27,_>")]
    pub ender_chest: Inventory,
    #[serde(deserialize_with = "slots::<4,_>")]
    pub armour: Inventory,
    #[serde(deserialize_with = "slots::<1,_>")]
    pub offhand: Inventory,
    pub held_slot: u8,
    #[serde(deserialize_with = "slots::<54,_>")]
    pub(super) ui: Inventory,
    #[serde(skip)]
    pub workstation: Workstation,
    #[serde(skip)]
    pub(super) changes: VecDeque<Prediction>,
    #[serde(skip)]
    pub(super) drops: Vec<Stack>,
    #[serde(skip)]
    pub(super) beacon_effects: Option<(i32, i32)>,
}

fn slots<'de, const N: usize, D: Deserializer<'de>>(d: D) -> Result<Inventory, D::Error> {
    let inv = Inventory::deserialize(d)?;
    if inv.size() != N || inv.items().any(|s| s.count() > s.max_count()) {
        return Err(serde::de::Error::custom("invalid saved inventory"));
    }
    Ok(inv)
}

fn ender_chest() -> Inventory {
    Inventory::new(27)
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            main: Inventory::new(36),
            ender_chest: ender_chest(),
            armour: Inventory::new(4),
            offhand: Inventory::new(1),
            held_slot: 0,
            ui: Inventory::new(54),
            workstation: Workstation::Personal,
            changes: VecDeque::new(),
            drops: Vec::new(),
            beacon_effects: None,
        }
    }
}

impl PlayerInventory {
    pub fn held(&self) -> &Stack {
        self.main
            .slots()
            .get(usize::from(self.held_slot))
            .unwrap_or(&self.main.slots()[0])
    }

    pub fn take_held(&mut self, count: u16) -> Result<Stack> {
        ensure!(self.held_slot < 9, "invalid hotbar slot");
        self.main.take(self.held_slot.into(), count)
    }

    pub fn ui(&self) -> &Inventory {
        &self.ui
    }

    pub fn cursor(&self) -> &Stack {
        &self.ui.slots()[0]
    }

    pub fn contents(&self) -> [InventoryContent; 3] {
        [
            self.main.content(WINDOW_ID_INVENTORY as u32),
            self.armour.content(WINDOW_ID_ARMOUR as u32),
            self.offhand.content(WINDOW_ID_OFF_HAND as u32),
        ]
    }

    pub fn take_drops(&mut self) -> Vec<Stack> {
        std::mem::take(&mut self.drops)
    }

    pub fn take_beacon_effects(&mut self) -> Option<(i32, i32)> {
        self.beacon_effects.take()
    }

    pub fn close_crafting(&mut self) {
        for slot in (0..54).filter(|&slot| slot != 50) {
            if let Ok(mut stack) = self.ui.take(slot, u16::MAX)
                && !stack.is_empty()
                && !stack.provided_lapis()
            {
                stack.decrement(self.main.add(stack.clone()));
                if !stack.is_empty() {
                    self.drops.push(stack);
                }
            }
        }
        self.ui.slots[50] = Stack::default();
        self.workstation = Workstation::Personal;
    }
}
