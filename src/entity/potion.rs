use super::{Effect, EffectKind};

pub fn potion_effects(id: u8) -> Vec<Effect> {
    use EffectKind::*;
    let (kind, level, ticks) = match id {
        5 => (NightVision, 1, 3600),
        6 => (NightVision, 1, 9600),
        7 => (Invisibility, 1, 3600),
        8 => (Invisibility, 1, 9600),
        9 => (JumpBoost, 1, 3600),
        10 => (JumpBoost, 1, 9600),
        11 => (JumpBoost, 2, 1800),
        12 => (FireResistance, 1, 3600),
        13 => (FireResistance, 1, 9600),
        14 => (Speed, 1, 3600),
        15 => (Speed, 1, 9600),
        16 => (Speed, 2, 1800),
        17 => (Slowness, 1, 1800),
        18 => (Slowness, 1, 4800),
        19 => (WaterBreathing, 1, 3600),
        20 => (WaterBreathing, 1, 9600),
        21 => (InstantHealth, 1, 0),
        22 => (InstantHealth, 2, 0),
        23 => (InstantDamage, 1, 0),
        24 => (InstantDamage, 2, 0),
        25 => (Poison, 1, 900),
        26 => (Poison, 1, 2400),
        27 => (Poison, 2, 450),
        28 => (Regeneration, 1, 900),
        29 => (Regeneration, 1, 2400),
        30 => (Regeneration, 2, 450),
        31 => (Strength, 1, 3600),
        32 => (Strength, 1, 9600),
        33 => (Strength, 2, 1800),
        34 => (Weakness, 1, 1800),
        35 => (Weakness, 1, 4800),
        36 => (Wither, 1, 800),
        37..=39 => {
            let ticks = if id == 38 { 800 } else { 400 };
            let level = if id == 39 { 5 } else { 3 };
            return vec![
                Effect::new(Resistance, level, ticks),
                Effect::new(Slowness, level + 1, ticks),
            ];
        }
        40 => (SlowFalling, 1, 1800),
        41 => (SlowFalling, 1, 4800),
        42 => (Slowness, 4, 400),
        _ => return Vec::new(),
    };
    vec![Effect::new(kind, level, ticks)]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn potion_metadata_preserves_half_seconds_and_multiple_effects() {
        assert_eq!(
            potion_effects(27),
            [Effect::new(EffectKind::Poison, 2, 450)]
        );
        assert_eq!(
            potion_effects(39),
            [
                Effect::new(EffectKind::Resistance, 5, 400),
                Effect::new(EffectKind::Slowness, 6, 400)
            ]
        );
        assert!(potion_effects(0).is_empty());
    }
}
