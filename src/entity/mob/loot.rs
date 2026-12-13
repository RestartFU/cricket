use super::{Mob, MobKind, MobPolicy};
use rand::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drop {
    pub item: &'static str,
    pub count: u16,
}

fn count(rng: &mut impl Rng, min: u16, max: u16, looting: u8) -> u16 {
    rng.random_range(min..=max)
        + if looting > 0 {
            (rng.random::<f64>() * f64::from(looting)).round() as u16
        } else {
            0
        }
}

impl Mob {
    pub fn drops(&self, policy: &MobPolicy, looting: u8, rng: &mut impl Rng) -> (Vec<Drop>, u16) {
        use MobKind::*;
        let mut drops = Vec::new();
        if policy.disable_drops || policy.dormant(self.kind) {
            return (drops, 0);
        }
        let player_kill = self.last_player.is_some() && self.player_hurt_ticks > 0;
        let bonus = if player_kill { looting } else { 0 };
        let cooked = self.living.on_fire_ticks > 0;
        let mut give = |item, count| {
            if count > 0 {
                drops.push(Drop { item, count });
            }
        };
        match self.kind {
            Zombie => {
                give("minecraft:rotten_flesh", count(rng, 0, 2, bonus));
                if player_kill && rng.random::<f64>() < 0.025 + 0.01 * f64::from(bonus) {
                    let rare = [
                        "minecraft:iron_ingot",
                        "minecraft:carrot",
                        "minecraft:potato",
                    ];
                    give(rare[rng.random_range(0..rare.len())], 1);
                }
            }
            Skeleton => {
                give("minecraft:arrow", count(rng, 0, 2, bonus));
                give("minecraft:bone", count(rng, 0, 2, bonus));
            }
            Spider | CaveSpider => {
                give("minecraft:string", count(rng, 0, 2, bonus));
                if player_kill {
                    give("minecraft:spider_eye", count(rng, 0, 1, bonus));
                }
            }
            Creeper => give("minecraft:gunpowder", count(rng, 0, 2, bonus)),
            Enderman => give("minecraft:ender_pearl", count(rng, 0, 1, bonus)),
            Evoker if rng.random_bool(0.10) => give("minecraft:totem_of_undying", 1),
            Blaze if player_kill => give("minecraft:blaze_rod", count(rng, 0, 1, bonus)),
            Ghast => {
                give("minecraft:ghast_tear", count(rng, 0, 1, bonus));
                give("minecraft:gunpowder", count(rng, 0, 2, bonus));
            }
            Slime if self.variant == 1 => give("minecraft:slime_ball", count(rng, 0, 2, bonus)),
            MagmaCube if self.variant > 1 => give("minecraft:magma_cream", count(rng, 0, 1, bonus)),
            Cow => {
                give("minecraft:leather", count(rng, 0, 2, bonus));
                give(
                    if cooked {
                        "minecraft:cooked_beef"
                    } else {
                        "minecraft:beef"
                    },
                    count(rng, 1, 3, bonus),
                );
            }
            Pig => give(
                if cooked {
                    "minecraft:cooked_porkchop"
                } else {
                    "minecraft:porkchop"
                },
                count(rng, 1, 3, bonus),
            ),
            Chicken => {
                give("minecraft:feather", count(rng, 0, 2, bonus));
                give(
                    if cooked {
                        "minecraft:cooked_chicken"
                    } else {
                        "minecraft:chicken"
                    },
                    count(rng, 1, 1, bonus),
                );
            }
            Sheep => {
                if !self.sheared {
                    let wool = [
                        "minecraft:white_wool",
                        "minecraft:orange_wool",
                        "minecraft:magenta_wool",
                        "minecraft:light_blue_wool",
                        "minecraft:yellow_wool",
                        "minecraft:lime_wool",
                        "minecraft:pink_wool",
                        "minecraft:gray_wool",
                        "minecraft:light_gray_wool",
                        "minecraft:cyan_wool",
                        "minecraft:purple_wool",
                        "minecraft:blue_wool",
                        "minecraft:brown_wool",
                        "minecraft:green_wool",
                        "minecraft:red_wool",
                        "minecraft:black_wool",
                    ];
                    give(
                        wool.get(usize::from(self.colour))
                            .copied()
                            .unwrap_or(wool[0]),
                        1,
                    );
                }
                give(
                    if cooked {
                        "minecraft:cooked_mutton"
                    } else {
                        "minecraft:mutton"
                    },
                    count(rng, 1, 2, bonus),
                );
            }
            _ => {}
        }
        let xp = if self.baby() || !player_kill {
            0
        } else {
            match self.kind {
                Cow | Pig | Chicken | Sheep => rng.random_range(1..=3),
                Blaze | Evoker => 10,
                Slime | MagmaCube => u16::from(self.variant),
                _ => 5,
            }
        };
        (drops, xp)
    }

    pub fn split_slime(&self, policy: &MobPolicy, rng: &mut impl Rng) -> Vec<Self> {
        if !self.kind.is_slime() || self.variant <= 1 || policy.dormant(self.kind) {
            return Vec::new();
        }
        let count = rng.random_range(2..=4);
        let mut result = Vec::with_capacity(count);
        for _ in 0..count {
            let mut child = Self::new(self.kind, self.body.position);
            child.yaw = rng.random_range(-180.0..180.0);
            child.name.clone_from(&self.name);
            child.set_slime_size(self.variant / 2);
            child.persistent = self.persistent;
            result.push(child);
        }
        result
    }
}
