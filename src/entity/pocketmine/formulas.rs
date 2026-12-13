#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DamageDecision {
    pub damage: f64,
    pub previous_modifier: f64,
    pub accepted: bool,
    pub cold: bool,
}

pub fn assess_damage(
    base: f64,
    total: f64,
    previous_base: Option<f64>,
    immune: bool,
) -> DamageDecision {
    let previous = previous_base.filter(|_| immune);
    let previous_modifier = previous.map_or(0., |n| -n);
    DamageDecision {
        damage: non_negative(total + previous_modifier),
        previous_modifier,
        accepted: previous.is_none_or(|value| value < base),
        cold: !immune,
    }
}

fn non_negative(value: f64) -> f64 {
    if value <= 0. { 0. } else { value }
}

fn integer(value: f64) -> i64 {
    if value >= i64::MAX as f64 || !value.is_finite() {
        i64::MIN
    } else {
        value as i64
    }
}

pub fn protection_factor(level: i64, modifier: f64) -> i64 {
    if level <= 0 {
        return 0;
    }
    let n = level as f64;
    integer(((6. + n * n) * modifier / 3.).floor())
}
pub fn melee_damage(
    base: f64,
    strength: i64,
    weakness: i64,
    sharpness: i64,
    critical: bool,
) -> f64 {
    let modifier = base * 0.3 * strength as f64 - base * 0.2 * weakness as f64;
    let mut damage = base + modifier;
    if sharpness > 0 {
        damage += 0.5 * sharpness.wrapping_add(1) as f64;
    }
    if critical {
        damage += non_negative(damage) / 2.;
    }
    non_negative(damage)
}
pub fn armour_wear(base: f64) -> i64 {
    let wear = (base / 4.).floor();
    integer(if wear < 1. { 1. } else { wear })
}
pub fn thorns_piece(level: i64, activation_roll: i64, damage_roll: i64) -> (i64, i64) {
    if level <= 0 {
        (0, 0)
    } else if activation_roll >= level.wrapping_mul(15) {
        (0, 1)
    } else if level > 10 {
        (level - 10, 3)
    } else {
        (damage_roll.wrapping_add(1), 3)
    }
}
pub fn helmet_wear(damage: f64, roll: f64) -> i64 {
    integer((damage * 4. + roll * damage * 2.).round())
}
pub fn fire_ticks(seconds: i64, level: i64, existing: i64) -> i64 {
    let seconds_f = seconds as f64;
    let reduction = integer(seconds_f.min(seconds_f * level as f64 * 0.15));
    seconds
        .wrapping_sub(reduction)
        .wrapping_mul(20)
        .max(existing)
        .min(32767)
}
pub fn explosion_force(force: f64, level: i64) -> f64 {
    let reduced = force * level as f64 * 0.15;
    if reduced.is_nan() {
        return reduced;
    }
    if force == 0. {
        return 0.;
    }
    force - force.min(reduced)
}

#[test]
fn signed_and_wrapping_inputs() {
    assert_eq!(thorns_piece(2, 1, 8), (9, 3));
    assert_eq!(thorns_piece(2, 30, 3), (0, 1));
    assert_eq!(protection_factor(-1, 2.), 0);
    assert_eq!(armour_wear(4.), 1);
    assert_eq!(helmet_wear(-1., 0.5), -5);
    assert_eq!(melee_damage(3., 0, 0, i64::MAX, false), 0.);
    assert_eq!(fire_ticks(10, 2, 10), 140);
    assert_eq!(explosion_force(10., 2), 7.);
    assert!(melee_damage(f64::NAN, 1, 1, 0, true).is_nan());
    assert_eq!(explosion_force(-0., -1).to_bits(), 0);
    assert_eq!(armour_wear(f64::NAN), i64::MIN);
    assert!(assess_damage(2., f64::NAN, None, false).damage.is_nan());
}
