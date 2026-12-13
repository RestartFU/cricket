use super::{
    DamageSource, Defence, Difficulty, Effect, EffectKind, Experience, Health, Hit, Hunger,
    melee_damage,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Living {
    pub health: Health,
    pub hunger: Hunger,
    pub experience: Experience,
    pub absorption: f64,
    pub armour: f64,
    pub defence: Defence,
    pub on_fire_ticks: u32,
    pub air_ticks: i32,
    pub max_air_ticks: i32,
    pub submerged: bool,
    pub suffocating: bool,
    pub invulnerable: bool,
    pub sprinting: bool,
    pub speed: f64,
    pub difficulty: Difficulty,
    pub totems: u8,
    pub immunity_ticks: u32,
    pub(super) effects: Vec<Effect>,
    pub(super) last_damage: f64,
}

impl Default for Living {
    fn default() -> Self {
        Self {
            health: Health::default(),
            hunger: Hunger::default(),
            experience: Experience::default(),
            absorption: 0.,
            armour: 0.,
            defence: Defence::default(),
            on_fire_ticks: 0,
            air_ticks: 300,
            max_air_ticks: 300,
            submerged: false,
            suffocating: false,
            invulnerable: false,
            sprinting: false,
            speed: 0.1,
            difficulty: Difficulty::Normal,
            totems: 0,
            immunity_ticks: 0,
            effects: Vec::new(),
            last_damage: 0.,
        }
    }
}

impl Living {
    pub fn dead(&self) -> bool {
        self.health.current() <= 0.
    }

    pub fn heal(&mut self, amount: f64) -> f64 {
        if self.dead() || self.invulnerable || amount < 0. || !amount.is_finite() {
            return 0.;
        }
        let before = self.health.current();
        self.health.add(amount);
        self.health.current() - before
    }

    pub fn movement_speed(&self) -> f64 {
        let boost = 1. + 0.2 * f64::from(self.level(EffectKind::Speed));
        let slow = 1. - 0.15 * f64::from(self.level(EffectKind::Slowness));
        self.speed * boost * slow.max(0.00001) * if self.sprinting { 1.3 } else { 1. }
    }

    pub fn attack_damage(&self, base: f64, sharpness: u8, critical: bool) -> f64 {
        melee_damage(
            base,
            self.level(EffectKind::Strength),
            self.level(EffectKind::Weakness),
            sharpness,
            critical,
        )
    }

    pub fn final_damage(&self, amount: f64, source: DamageSource) -> f64 {
        self.defence.damage(
            amount,
            source,
            self.armour,
            self.level(EffectKind::Resistance),
        )
    }

    pub fn hurt(&mut self, amount: f64, source: DamageSource) -> f64 {
        self.hit(amount, source).damage
    }

    pub fn hit(&mut self, amount: f64, source: DamageSource) -> Hit {
        if self.dead()
            || self.invulnerable
            || !amount.is_finite()
            || amount < 0.
            || source.fire() && self.level(EffectKind::FireResistance) > 0
        {
            return Hit::default();
        }
        let damage = self.final_damage(amount, source);
        let immune = self.immunity_ticks > 0;
        let remaining = if immune {
            if damage <= self.last_damage {
                return Hit::default();
            }
            damage - self.last_damage
        } else {
            damage
        };
        self.last_damage = damage;
        self.immunity_ticks = 10;
        let absorbed = self.absorption.min(remaining);
        self.absorption -= absorbed;
        if absorbed > 0. && self.absorption == 0. {
            self.remove_effect(EffectKind::Absorption);
        }
        let loss = remaining - absorbed;
        let before = self.health.current();
        if before <= loss && self.totems > 0 && !source.ignores_totem() {
            self.totems -= 1;
            self.health.add(2. - before);
            self.clear_effects();
            self.add_effect(Effect::new(EffectKind::Regeneration, 2, 800));
            self.add_effect(Effect::new(EffectKind::FireResistance, 1, 800));
            self.add_effect(Effect::new(EffectKind::Absorption, 2, 100));
            return Hit {
                used_totem: true,
                absorbed,
                health_lost: (before - self.health.current()).max(0.),
                ..Hit::default()
            };
        }
        self.health.add(-loss);
        if source.reduced_by_armour() && self.difficulty != Difficulty::Peaceful {
            self.hunger.exhaust(0.1);
        }
        Hit {
            accepted: true,
            damage,
            absorbed,
            health_lost: before - self.health.current(),
            knockback: !immune,
            used_totem: false,
        }
    }

    fn regenerate(&mut self) {
        if self.heal(1.) > 0. && self.difficulty != Difficulty::Peaceful {
            self.hunger.exhaust(6.);
        }
    }

    fn tick_food(&mut self) {
        let peaceful = self.difficulty == Difficulty::Peaceful;
        let tick = self.hunger.tick;
        if tick.is_multiple_of(10) && (self.hunger.can_quickly_regenerate() || peaceful) {
            if peaceful {
                self.hunger.add_food(1);
            }
            if tick.is_multiple_of(20) {
                self.regenerate();
            }
        }
        if tick == 1 {
            if self.hunger.can_regenerate() {
                self.regenerate();
            } else if self.hunger.starving()
                && self.health.current() > self.difficulty.starvation_limit()
            {
                self.hurt(1., DamageSource::Starvation);
            }
        }
        self.sprinting &= self.hunger.can_sprint();
        self.hunger.tick = tick % 80 + 1;
    }

    pub fn tick_food_pocketmine(&mut self, elapsed: u32) {
        if self.dead() || self.invulnerable {
            return;
        }
        let tick = u32::from(self.hunger.pocketmine_tick).saturating_add(elapsed);
        self.hunger.pocketmine_tick = if tick >= 80 { 0 } else { tick as u8 };
        let health = self.health.current();
        if self.difficulty == Difficulty::Peaceful && self.hunger.pocketmine_tick.is_multiple_of(10)
        {
            self.hunger.add_food(1);
            if self.hunger.pocketmine_tick.is_multiple_of(20) {
                self.heal(1.);
            }
        }
        if self.hunger.pocketmine_tick == 0 {
            if self.hunger.can_regenerate() && health < self.health.max() {
                self.heal(1.);
                self.hunger.exhaust(6.);
            } else if self.hunger.starving()
                && match self.difficulty {
                    Difficulty::Peaceful => false,
                    Difficulty::Easy => health > 10.,
                    Difficulty::Normal => health > 1.,
                    Difficulty::Hard => true,
                }
            {
                self.hurt(1., DamageSource::Starvation);
            }
        }
        self.sprinting &= self.hunger.can_sprint();
    }

    pub fn tick(&mut self, difficulty: Difficulty) {
        self.difficulty = difficulty;
        if self.dead() {
            return;
        }
        self.immunity_ticks = self.immunity_ticks.saturating_sub(1);
        self.tick_effects(!self.invulnerable && difficulty != Difficulty::Peaceful);
        if !self.invulnerable {
            self.tick_food();
        }
        self.tick_environment();
    }

    pub(super) fn tick_environment(&mut self) {
        if !self.invulnerable
            && (self.submerged || self.suffocating)
            && self.level(EffectKind::WaterBreathing) == 0
            && self.level(EffectKind::ConduitPower) == 0
        {
            self.air_ticks = self.air_ticks.saturating_sub(1);
            if self.air_ticks <= -20 {
                self.air_ticks = 0;
                self.hurt(2., DamageSource::Drowning);
            }
        } else if self.air_ticks < self.max_air_ticks {
            self.air_ticks = self.air_ticks.saturating_add(5).min(self.max_air_ticks);
        }
        if self.suffocating {
            self.hurt(1., DamageSource::Suffocation);
        }
        if self.submerged || self.invulnerable {
            self.on_fire_ticks = 0;
        }
        if self.on_fire_ticks > 0 {
            self.on_fire_ticks -= 1;
            if self.on_fire_ticks.is_multiple_of(20) {
                self.hurt(1., DamageSource::Fire);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stronger_hit_only_costs_difference_until_cooldown() {
        let mut player = Living::default();
        assert_eq!(player.hit(4., DamageSource::Attack).health_lost, 4.);
        assert!(!player.hit(3., DamageSource::Attack).accepted);
        let hit = player.hit(6., DamageSource::Attack);
        assert_eq!(hit.health_lost, 2.);
        assert!(!hit.knockback);
        for _ in 0..10 {
            player.tick(Difficulty::Normal);
        }
        assert!(player.hit(1., DamageSource::Attack).accepted);
    }
    #[test]
    fn effect_extend_preserves_absorption_and_is_inclusive() {
        let mut player = Living::default();
        player.add_effect(Effect::new(EffectKind::Absorption, 2, 1));
        assert_eq!(player.hit(3., DamageSource::Attack).absorbed, 3.);
        assert!(player.extend_effect(Effect::new(EffectKind::Absorption, 2, 2)));
        for _ in 0..2 {
            player.tick(Difficulty::Normal);
        }
        assert_eq!(player.absorption, 5.);
        player.tick(Difficulty::Normal);
        assert_eq!(player.absorption, 0.);
    }
    #[test]
    fn starvation_threshold_and_sprinting() {
        let mut player = Living {
            sprinting: true,
            ..Living::default()
        };
        player.hunger.set_food(0);
        for _ in 0..1600 {
            player.tick(Difficulty::Easy);
        }
        assert_eq!(player.health.current(), 10.);
        assert!(!player.sprinting);
        player.tick(Difficulty::Hard);
        assert_eq!(player.health.current(), 9.);
    }
    #[test]
    fn totem_clears_poison_but_void_bypasses_it() {
        let mut player = Living {
            totems: 2,
            ..Living::default()
        };
        player.add_effect(Effect::new(EffectKind::Poison, 1, 80));
        assert!(player.hit(25., DamageSource::Attack).used_totem);
        assert_eq!(player.health.current(), 2.);
        assert_eq!(player.absorption, 8.);
        assert!(player.effect(EffectKind::Poison).is_none());
        player.hurt(50., DamageSource::Void);
        assert!(player.dead());
        assert_eq!(player.totems, 1);
    }
}
