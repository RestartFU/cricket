use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DamageSource {
    Attack,
    Projectile,
    Explosion,
    Lightning,
    Fall,
    Glide,
    Void,
    Suffocation,
    Drowning,
    Starvation,
    Poison,
    FatalPoison,
    Wither,
    Magic,
    Fire,
    FireTick,
    Magma,
    Lava,
    Contact,
    FallingBlock,
    Suicide,
}

impl DamageSource {
    pub fn fire(self) -> bool {
        matches!(self, Self::Fire | Self::FireTick | Self::Lava | Self::Magma)
    }

    pub fn reduced_by_armour(self) -> bool {
        matches!(
            self,
            Self::Attack
                | Self::Projectile
                | Self::Explosion
                | Self::Lightning
                | Self::Contact
                | Self::Fire
                | Self::Magma
                | Self::Lava
                | Self::FallingBlock
        )
    }

    pub fn reduced_by_resistance(self) -> bool {
        !matches!(
            self,
            Self::Void | Self::Starvation | Self::Suffocation | Self::Drowning | Self::Suicide
        )
    }

    pub fn ignores_totem(self) -> bool {
        matches!(self, Self::Void | Self::Suicide)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Defence {
    pub toughness: f64,
    pub protection: u16,
    pub blast_protection: u16,
    pub projectile_protection: u16,
    pub fire_protection: u16,
    pub feather_falling: u16,
}

impl Defence {
    pub fn factor(self, source: DamageSource) -> f64 {
        let bonus = match source {
            DamageSource::Projectile => 0.08 * f64::from(self.projectile_protection),
            DamageSource::Explosion => 0.08 * f64::from(self.blast_protection),
            DamageSource::Fall => 0.12 * f64::from(self.feather_falling),
            s if s.fire() => 0.08 * f64::from(self.fire_protection),
            _ => 0.,
        };
        let base = if source.reduced_by_resistance() {
            0.04 * f64::from(self.protection)
        } else {
            0.
        };
        (base + bonus).min(0.8)
    }

    pub fn damage(self, amount: f64, source: DamageSource, armour: f64, resistance: u8) -> f64 {
        let mut damage = amount.max(0.);
        damage -= damage * self.factor(source);
        if source.reduced_by_armour() {
            let effective = (armour * 0.2).max(armour - damage / (2. + self.toughness / 4.));
            damage -= damage * 0.04 * effective;
        }
        if source.reduced_by_resistance() {
            damage *= (1. - 0.2 * f64::from(resistance)).max(0.);
        }
        damage.max(0.)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hit {
    pub accepted: bool,
    pub damage: f64,
    pub absorbed: f64,
    pub health_lost: f64,
    pub knockback: bool,
    pub used_totem: bool,
}

pub fn melee_damage(base: f64, strength: u8, weakness: u8, sharpness: u8, critical: bool) -> f64 {
    let mut damage = base + base * (0.3 * f64::from(strength));
    damage -= damage * (0.2 * f64::from(weakness)).min(1.);
    damage += 1.25 * f64::from(sharpness);
    if critical {
        damage *= 1.5;
    }
    damage
}
