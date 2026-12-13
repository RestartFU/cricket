use super::DamageSource;

pub const ATTACK_COOLDOWN_TICKS: u32 = 10;

mod formulas;
pub use formulas::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectionKind {
    General,
    Fire,
    FeatherFalling,
    Blast,
    Projectile,
}

pub fn protection_epf(source: DamageSource, kind: ProtectionKind, level: u8) -> u32 {
    let modifier = match kind {
        ProtectionKind::General => 0.75,
        ProtectionKind::Fire if source.fire() => 1.25,
        ProtectionKind::FeatherFalling if source == DamageSource::Fall => 2.5,
        ProtectionKind::Blast if source == DamageSource::Explosion => 1.5,
        ProtectionKind::Projectile if source == DamageSource::Projectile => 1.5,
        _ => 0.,
    };
    protection_factor(level.into(), modifier) as u32
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DefenceInput {
    pub armour_points: f64,
    pub resistance_level: u8,
    pub protection_epf: u32,
    pub protection_roll: u8,
    pub absorption: f64,
    pub helmet: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DefenceResult {
    pub damage: f64,
    pub before_absorption: f64,
    pub after_absorption: f64,
    pub absorbed: f64,
    pub armour_modifier: f64,
    pub resistance_modifier: f64,
    pub protection_modifier: f64,
    pub helmet_modifier: f64,
}

pub fn resolve_defences(
    mut total: f64,
    source: DamageSource,
    input: DefenceInput,
) -> DefenceResult {
    let mut result = DefenceResult::default();
    if source == DamageSource::Suicide {
        result.before_absorption = total.max(0.);
        result.after_absorption = result.before_absorption;
    } else {
        if source.reduced_by_armour() {
            result.armour_modifier = -total.max(0.) * input.armour_points * 0.04;
            total += result.armour_modifier;
        }
        if source != DamageSource::Void {
            result.resistance_modifier =
                -total.max(0.) * (0.2 * f64::from(input.resistance_level)).min(1.);
            total += result.resistance_modifier;
        }
        let protection = (f64::from(input.protection_epf.min(25))
            * (f64::from(input.protection_roll) / 100.))
            .ceil()
            .min(20.);
        result.protection_modifier = -total.max(0.) * protection * 0.04;
        total += result.protection_modifier;
        result.before_absorption = total.max(0.);
        result.absorbed = result.before_absorption.min(input.absorption);
        total -= result.absorbed;
        result.after_absorption = total.max(0.);
        if input.helmet && source == DamageSource::FallingBlock {
            result.helmet_modifier = -total.max(0.) * 0.25;
            total += result.helmet_modifier;
        }
    }
    result.damage = total.max(0.);
    result
}

pub fn attacker_modifier(base: f64, strength: u8, weakness: u8, source: DamageSource) -> f64 {
    let mut delta = base * 0.3 * f64::from(strength);
    if source == DamageSource::Attack {
        delta -= base * 0.2 * f64::from(weakness);
    }
    delta
}

pub fn unbreaking_wear(
    amount: u32,
    level: u8,
    armour: bool,
    mut roll_integer: impl FnMut(u8) -> u8,
    mut roll_float: impl FnMut() -> f64,
) -> u32 {
    if level == 0 {
        return amount;
    }
    let chance = 1. / (f64::from(level) + 1.);
    let mut remaining = amount;
    for _ in 0..amount {
        if (!armour || roll_integer(100) >= 60) && roll_float() > chance {
            remaining -= 1;
        }
    }
    remaining
}

pub fn totem_modifier(damage: f64, health: f64, source: DamageSource, has_totem: bool) -> f64 {
    let adjustment = health - damage - 1.;
    if has_totem && !source.ignores_totem() && adjustment <= -1. {
        adjustment
    } else {
        0.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immunity_compares_unmodified_damage() {
        let critical = assess_damage(8., 16.5, Some(8.), true);
        assert!(!critical.accepted);
        assert_eq!(critical.damage, 8.5);
        let stronger = assess_damage(10., 13., Some(8.), true);
        assert!(stronger.accepted);
        assert_eq!(stronger.damage, 5.);
    }

    #[test]
    fn defence_order_matches_profile() {
        let input = DefenceInput {
            armour_points: 20.,
            resistance_level: 1,
            protection_epf: 20,
            protection_roll: 50,
            absorption: 1.,
            helmet: false,
        };
        let output = resolve_defences(20., DamageSource::Attack, input);
        assert!((output.before_absorption - 1.92).abs() < 1e-10);
        assert!((output.damage - 0.92).abs() < 1e-10);
        let helmet = resolve_defences(
            10.,
            DamageSource::FallingBlock,
            DefenceInput {
                absorption: 4.,
                helmet: true,
                ..Default::default()
            },
        );
        assert_eq!(helmet.damage, 4.5);
        assert_eq!(
            resolve_defences(20., DamageSource::Suicide, input).damage,
            20.
        );
    }

    #[test]
    fn penalty_rounding_and_offensive_modifiers() {
        assert_eq!(
            protection_epf(DamageSource::Fall, ProtectionKind::FeatherFalling, 4),
            18
        );
        assert_eq!(
            protection_epf(DamageSource::Attack, ProtectionKind::FeatherFalling, 4),
            0
        );
        assert!((melee_damage(8., 2, 1, 3, true) - 19.8).abs() < 1e-10);
        assert!((melee_damage(8., 0, 6, 5, true) - 2.1).abs() < 1e-10);
        assert_eq!(fire_ticks(5, 2, 20), 80);
        assert_eq!(unbreaking_wear(3, 1, true, |_| 59, || panic!()), 3);
    }
}
