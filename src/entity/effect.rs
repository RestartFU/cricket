use super::{DamageSource, Living};
use serde::{Deserialize, Serialize};

macro_rules! effect_types {
    ($($kind:ident = $id:literal => $rgb:literal),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
        #[repr(u8)]
        pub enum EffectKind { $($kind = $id),+ }

        impl EffectKind {
            pub fn by_id(id:u8) -> Option<Self> {
                match id { $($id => Some(Self::$kind),)+ _ => None }
            }
            pub fn rgb(self) -> [u8;3] {
                let colour: u32 = match self { $(Self::$kind => $rgb,)+ };
                let [_,r,g,b] = colour.to_be_bytes();
                [r,g,b]
            }
        }
    };
}

effect_types! {
    Speed = 1 => 0x33ebff,
    Slowness = 2 => 0x8bafe0,
    Haste = 3 => 0xd9c043,
    MiningFatigue = 4 => 0x4a4217,
    Strength = 5 => 0xffc700,
    InstantHealth = 6 => 0xf82423,
    InstantDamage = 7 => 0xa9656a,
    JumpBoost = 8 => 0xfdff84,
    Nausea = 9 => 0x551d4a,
    Regeneration = 10 => 0xcd5cab,
    Resistance = 11 => 0x9146f0,
    FireResistance = 12 => 0xff9900,
    WaterBreathing = 13 => 0x98dac0,
    Invisibility = 14 => 0xf6f6f6,
    Blindness = 15 => 0x1f1f23,
    NightVision = 16 => 0xc2ff66,
    Hunger = 17 => 0x587653,
    Weakness = 18 => 0x484d48,
    Poison = 19 => 0x87a363,
    Wither = 20 => 0x736156,
    HealthBoost = 21 => 0xf87d23,
    Absorption = 22 => 0x2552a5,
    Saturation = 23 => 0xf82423,
    Levitation = 24 => 0xceffff,
    FatalPoison = 25 => 0x4e9331,
    ConduitPower = 26 => 0x1dc2d1,
    SlowFalling = 27 => 0xf3cfb9,
    Darkness = 30 => 0x292721,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    pub level: u8,
    pub remaining: Option<u32>,
    pub elapsed: u32,
    pub ambient: bool,
    pub hidden: bool,
    pub potency: f64,
}

impl Effect {
    pub fn new(kind: EffectKind, level: u8, ticks: u32) -> Self {
        assert!(level > 0);
        Self {
            kind,
            level,
            remaining: Some(ticks),
            elapsed: 0,
            ambient: false,
            hidden: false,
            potency: 1.,
        }
    }
    pub fn infinite(kind: EffectKind, level: u8) -> Self {
        Self {
            remaining: None,
            ..Self::new(kind, level, 0)
        }
    }

    fn longer_than(self, other: Self) -> bool {
        other
            .remaining
            .is_some_and(|time| self.remaining.is_none_or(|t| t > time))
    }

    fn due(self, base: u32) -> bool {
        let interval = (base >> self.level.saturating_sub(1).min(31)).max(1);
        self.elapsed.is_multiple_of(interval)
    }
}

impl Living {
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }
    pub fn effect(&self, kind: EffectKind) -> Option<Effect> {
        self.effects.iter().find(|e| e.kind == kind).copied()
    }
    pub fn level(&self, kind: EffectKind) -> u8 {
        self.effect(kind).map_or(0, |e| e.level)
    }
    pub fn particle_colour(&self) -> ([u8; 3], bool) {
        particle_colour(&self.effects)
    }
    pub fn add_effect(&mut self, effect: Effect) -> Effect {
        use EffectKind::*;
        assert!(effect.level > 0);
        if matches!(effect.kind, InstantHealth | InstantDamage) {
            let scale = 2f64.powi(i32::from(effect.level)) * effect.potency;
            if effect.kind == InstantHealth {
                self.heal(2. * scale);
            } else {
                self.hurt(3. * scale, DamageSource::Magic);
            }
            return effect;
        }
        if let Some(index) = self.effects.iter().position(|e| e.kind == effect.kind) {
            let previous = self.effects[index];
            if previous.level > effect.level
                || (previous.level == effect.level
                    && (previous.remaining.is_none() || previous.longer_than(effect)))
            {
                return previous;
            }
            self.end_effect(previous);
            self.effects[index] = effect;
        } else {
            self.effects.push(effect);
        }
        match effect.kind {
            Absorption => self.absorption = 4. * f64::from(effect.level),
            HealthBoost => self
                .health
                .set_max(self.health.max() + 4. * f64::from(effect.level)),
            _ => {}
        }
        effect
    }

    pub fn extend_effect(&mut self, effect: Effect) -> bool {
        if let Some(entry) = self
            .effects
            .iter_mut()
            .find(|e| e.kind == effect.kind && e.level == effect.level && effect.longer_than(**e))
        {
            *entry = effect;
            return true;
        }
        false
    }

    fn end_effect(&mut self, effect: Effect) {
        match effect.kind {
            EffectKind::Absorption => self.absorption = 0.,
            EffectKind::HealthBoost => self
                .health
                .set_max(self.health.max() - 4. * f64::from(effect.level)),
            _ => {}
        }
    }

    pub fn remove_effect(&mut self, kind: EffectKind) -> Option<Effect> {
        let i = self.effects.iter().position(|e| e.kind == kind)?;
        let effect = self.effects.remove(i);
        self.end_effect(effect);
        Some(effect)
    }

    pub fn clear_effects(&mut self) {
        while let Some(e) = self.effects.pop() {
            self.end_effect(e);
        }
    }

    pub(super) fn tick_effects(&mut self, exhaust: bool) {
        use EffectKind::*;
        if self.effects.is_empty() {
            return;
        }
        for e in self.effects.clone() {
            if self.effect(e.kind) != Some(e) {
                continue;
            }
            if e.remaining == Some(0) {
                self.remove_effect(e.kind);
                continue;
            }
            match e.kind {
                Poison if e.due(25) && self.health.current() > 1. => {
                    self.hurt(1., DamageSource::Poison);
                }
                FatalPoison if e.due(25) => {
                    self.hurt(1., DamageSource::FatalPoison);
                }
                Wither if e.due(40) => {
                    self.hurt(1., DamageSource::Wither);
                }
                Hunger if exhaust => self.hunger.exhaust(0.005 * f64::from(e.level)),
                Saturation => self
                    .hunger
                    .saturate(i32::from(e.level), 2. * f64::from(e.level)),
                Regeneration if e.due(50) => {
                    self.heal(1.);
                }
                _ => {}
            }
            if let Some(current) = self.effects.iter_mut().find(|active| **active == e) {
                current.elapsed = current.elapsed.wrapping_add(1);
                current.remaining = current.remaining.map(|n| n - 1);
            }
        }
    }
}

pub(super) fn particle_colour(effects: &[Effect]) -> ([u8; 3], bool) {
    let mut count = 0u32;
    let mut components = [0u32; 3];
    let mut ambient = true;
    for e in effects.iter().filter(|e| !e.hidden) {
        for (sum, value) in components.iter_mut().zip(e.kind.rgb()) {
            *sum += u32::from(value);
        }
        count += 1;
        ambient &= e.ambient;
    }
    if count == 0 {
        ([0x38, 0x5d, 0xc6], false)
    } else {
        (components.map(|x| (x / count) as u8), ambient)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacing_effects_undoes_only_the_previous_modifier() {
        let mut player = Living::default();
        player.add_effect(Effect::new(EffectKind::HealthBoost, 1, 20));
        player.add_effect(Effect::new(EffectKind::HealthBoost, 2, 10));
        assert_eq!(player.health.max(), 28.);
        let weaker = player.add_effect(Effect::infinite(EffectKind::HealthBoost, 1));
        assert_eq!(weaker.level, 2);
        player.add_effect(Effect::infinite(EffectKind::Speed, 1));
        player.add_effect(Effect::new(EffectKind::Speed, 1, 40));
        assert_eq!(player.effect(EffectKind::Speed).unwrap().remaining, None);
        player.clear_effects();
        assert_eq!(player.health.max(), 20.);
        assert_eq!(player.movement_speed(), 0.1);
    }
    #[test]
    fn poison_spares_the_last_health_point() {
        let mut player = Living::default();
        player.health.add(-18.);
        player.add_effect(Effect::infinite(EffectKind::Poison, 1));
        player.tick_effects(false);
        assert_eq!(player.health.current(), 1.);
        player.immunity_ticks = 0;
        for _ in 0..25 {
            player.tick_effects(false);
        }
        assert_eq!(player.health.current(), 1.);
        player.add_effect(Effect::new(EffectKind::FatalPoison, 1, 1));
        player.tick_effects(false);
        assert!(player.dead());
    }
    #[test]
    fn hidden_effects_do_not_affect_particle_colour() {
        let mut player = Living::default();
        let mut speed = Effect::infinite(EffectKind::Speed, 1);
        speed.ambient = true;
        player.add_effect(speed);
        let mut hunger = Effect::new(EffectKind::Hunger, 1, 5);
        hunger.hidden = true;
        player.add_effect(hunger);
        assert_eq!(player.particle_colour(), (EffectKind::Speed.rgb(), true));
        player.remove_effect(EffectKind::Speed);
        assert_eq!(player.particle_colour(), ([0x38, 0x5d, 0xc6], false));
    }
}
