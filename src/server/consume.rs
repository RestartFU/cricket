use super::*;
use crate::{
    entity::{Effect, EffectKind, Living},
    item::Stack,
    world::block_pos,
};
use rand::Rng;
use serde::Deserialize;
use std::{sync::LazyLock, time::Instant};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Consumable {
    pub name: String,
    pub meta: u32,
    pub food: i32,
    pub saturation: f64,
    pub duration: u64,
    pub always: bool,
    residue: String,
    variant: u32,
    buffs: Vec<(u8, u8, u32)>,
}

static FOODS: LazyLock<Vec<Consumable>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/consumables.json"))
        .expect("invalid consumable definitions")
});

impl Stack {
    pub fn consumable(&self) -> Option<&'static Consumable> {
        let i = FOODS
            .binary_search_by(|food| {
                (food.name.as_str(), food.meta).cmp(&(self.name(), self.metadata()))
            })
            .ok()?;
        Some(&FOODS[i])
    }
}

impl Consumable {
    pub fn consume(
        &self,
        target: &mut Living,
        registry: &Registry,
        rng: &mut impl Rng,
    ) -> Result<Stack> {
        let residue = if self.residue.is_empty() {
            Stack::default()
        } else {
            Stack::new(registry, &self.residue, 1)?.with_metadata(self.variant)
        };
        target.hunger.saturate(self.food, self.saturation);
        let before = target.absorption;
        for &(id, level, ticks) in &self.buffs {
            if let Some(kind) = EffectKind::by_id(id) {
                target.add_effect(Effect::new(kind, level, ticks));
            }
        }
        match self.name.as_str() {
            "minecraft:milk_bucket" => target.clear_effects(),
            "minecraft:honey_bottle" => {
                target.remove_effect(EffectKind::Poison);
            }
            "minecraft:golden_apple" => target.absorption = before.max((before + 4.).min(16.)),
            "minecraft:poisonous_potato" if rng.random_bool(0.6) => {
                target.add_effect(Effect::new(EffectKind::Poison, 1, 100));
            }
            "minecraft:chicken" if rng.random_bool(0.3) => {
                target.add_effect(Effect::new(EffectKind::Hunger, 1, 600));
            }
            "minecraft:rotten_flesh" if rng.random_bool(0.8) => {
                target.add_effect(Effect::new(EffectKind::Hunger, 1, 600));
            }
            _ => {}
        }
        Ok(residue)
    }
}

#[derive(Default)]
pub(super) struct Consumption {
    started: Option<(i32, i64, Instant)>,
}

impl Player {
    pub(super) fn consume_held(
        &mut self,
        tick: i64,
        registry: &Registry,
        handler: &mut dyn Handler,
    ) -> Result<()> {
        let held = self.data.inventory.held();
        let Some(food) = held.consumable() else {
            return Ok(());
        };
        if self.data.game_mode == 3
            || self.data.living.dead()
            || (!food.always && self.data.game_mode != 1 && self.data.living.hunger.food() >= 20)
        {
            self.consumption.started = None;
            return Ok(());
        }
        let now = Instant::now();
        let (id, start, time) = *self
            .consumption
            .started
            .get_or_insert((held.id(), tick, now));
        if held.id() != id {
            self.consumption.started = Some((held.id(), tick, now));
            return Ok(());
        }
        let elapsed = (tick - start).max(0) as u64 * 50;
        if elapsed < food.duration
            && (elapsed + 50 < food.duration
                || time.elapsed() + Duration::from_millis(50)
                    < Duration::from_millis(food.duration))
        {
            return Ok(());
        }
        self.consumption.started = None;
        if !handler.consume(self, held) {
            return self.sync_inventory();
        }
        let result = food.consume(&mut self.data.living, registry, &mut rand::rng())?;
        if self.data.game_mode != 1 {
            self.data.inventory.take_held(1)?;
            if !result.is_empty() && self.data.inventory.main.add(result.clone()) == 0 {
                self.mined_drops
                    .push((block_pos(self.data.position), result));
            }
            self.sync_inventory()?;
        }
        self.send(&self.attributes())
    }
    pub(super) fn sync_effects(&mut self) -> Result<()> {
        let current = self.data.living.effects();
        for old in &self.sent_effects {
            if !current.iter().any(|effect| effect.kind == old.kind) {
                self.send(&MobEffect {
                    entity_runtime_id: 1,
                    operation: 3,
                    effect_type: old.kind as i32,
                    ..Default::default()
                })?;
            }
        }
        for effect in current {
            let old = self.sent_effects.iter().find(|old| old.kind == effect.kind);
            if old.is_some_and(|old| {
                old.level == effect.level
                    && old.hidden == effect.hidden
                    && old.ambient == effect.ambient
                    && old.remaining.map(|n| n.saturating_sub(1)) == effect.remaining
            }) {
                continue;
            }
            self.send(&MobEffect {
                entity_runtime_id: 1,
                operation: if old.is_some() { 2 } else { 1 },
                effect_type: effect.kind as i32,
                amplifier: i32::from(effect.level) - 1,
                particles: !effect.hidden,
                duration: effect
                    .remaining
                    .map_or(-1, |n| n.min(i32::MAX as u32) as i32),
                ambient: effect.ambient,
                ..Default::default()
            })?;
        }
        self.sent_effects.clear();
        self.sent_effects.extend_from_slice(current);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogue_and_residue() -> Result<()> {
        let registry = Registry::vanilla()?;
        let mut living = Living::default();
        for food in FOODS.iter() {
            let stack = Stack::new(&registry, &food.name, 1)?.with_metadata(food.meta);
            assert!(stack.consumable().is_some());
            food.consume(&mut living, &registry, &mut rand::rng())?;
        }
        let milk = Stack::new(&registry, "milk_bucket", 1)?;
        living.add_effect(Effect::new(EffectKind::Haste, 1, 60));
        assert_eq!(
            milk.consumable()
                .unwrap()
                .consume(&mut living, &registry, &mut rand::rng())?
                .name(),
            "minecraft:bucket"
        );
        assert!(living.effects().is_empty());
        Ok(())
    }
}
