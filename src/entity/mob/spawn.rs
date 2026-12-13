use super::{Difficulty, MobKind, MobPolicy, SpawnRoute};
use rand::Rng;

pub fn slime_chunk(x: i32, z: i32) -> bool {
    let seed = (x as u32).wrapping_mul(0x1f1f1f1f) ^ z as u32;
    let step = |v: u32, i: u32| (v ^ (v >> 30)).wrapping_mul(1812433253).wrapping_add(i);
    let first = step(seed, 1);
    let state = (2..=397).fold(first, step);
    let y = (seed & 0x80000000) | (first & 0x7fffffff);
    let mut v = state ^ (y >> 1);
    if y & 1 != 0 {
        v ^= 0x9908b0df;
    }
    v ^= v >> 11;
    v ^= (v << 7) & 0x9d2c5680;
    v ^= (v << 15) & 0xefc60000;
    v ^= v >> 18;
    v.is_multiple_of(10)
}

#[derive(Clone, Copy, Debug)]
pub struct SpawnSite<'a> {
    pub pos: [i32; 3],
    pub dimension: i32,
    pub surface: bool,
    pub light: u8,
    pub tags: &'a [&'a str],
    pub below: &'a str,
    pub difficulty: Difficulty,
    pub nearest_distance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnRule {
    pub kind: MobKind,
    pub dimension: i32,
    pub weight: u16,
    pub herd: [u8; 2],
    pub biome_tag: &'static str,
}

impl SpawnRule {
    pub fn eligible(self, site: SpawnSite<'_>, policy: &MobPolicy) -> bool {
        if self.dimension != site.dimension
            || !policy.allows(self.kind, SpawnRoute::Natural)
            || self.weight == 0
        {
            return false;
        }
        if !self.biome_tag.is_empty()
            && !site.tags.contains(&self.biome_tag)
            && !(self.kind == MobKind::Pig && site.tags.contains(&"cherry_grove"))
        {
            return false;
        }
        let block = site.below.strip_prefix("minecraft:").unwrap_or(site.below);
        if !self.kind.is_monster() {
            return site.surface && site.light >= 7 && matches!(block, "grass" | "grass_block");
        }
        if site.difficulty == Difficulty::Peaceful || self.dimension == 1 && site.surface {
            return false;
        }
        match self.kind {
            MobKind::Ghast | MobKind::Slime => true,
            MobKind::MagmaCube => !matches!(block, "nether_wart_block" | "shroomlight"),
            MobKind::Skeleton => {
                site.light <= 7
                    && !site
                        .tags
                        .iter()
                        .any(|tag| matches!(*tag, "frozen" | "mangrove_swamp"))
            }
            _ => self.dimension == 2 || site.light <= 7,
        }
    }
}

#[derive(Clone, Debug)]
pub struct NaturalSpawner {
    pub rules: Vec<SpawnRule>,
    pub min_distance: f64,
    pub max_distance: f64,
    pub global_cap: usize,
    pub surface_monster_cap: usize,
    pub underground_monster_cap: usize,
    pub surface_creature_cap: usize,
    pub underground_creature_cap: usize,
}

impl Default for NaturalSpawner {
    fn default() -> Self {
        use MobKind::*;
        let rules = [
            (Zombie, 0, 100, [2, 4], "monster"),
            (Skeleton, 0, 80, [1, 2], "monster"),
            (Spider, 0, 100, [1, 1], "monster"),
            (Creeper, 0, 100, [1, 1], "monster"),
            (Enderman, 0, 10, [1, 2], "monster"),
            (Slime, 0, 100, [1, 1], ""),
            (Cow, 0, 8, [2, 3], "animal"),
            (Pig, 0, 10, [1, 3], "animal"),
            (Chicken, 0, 10, [2, 4], "animal"),
            (Sheep, 0, 12, [2, 3], "animal"),
            (Ghast, 1, 40, [1, 1], "spawn_ghast"),
            (MagmaCube, 1, 10, [1, 4], "spawn_magma_cubes"),
            (MagmaCube, 1, 100, [2, 5], "spawn_many_magma_cubes"),
            (Enderman, 1, 6, [1, 1], "spawn_endermen"),
            (Enderman, 2, 10, [4, 4], "the_end"),
        ]
        .into_iter()
        .map(|(kind, dimension, weight, herd, biome_tag)| SpawnRule {
            kind,
            dimension,
            weight,
            herd,
            biome_tag,
        })
        .collect();
        Self {
            rules,
            min_distance: 24.,
            max_distance: 44.,
            global_cap: 200,
            surface_monster_cap: 8,
            underground_monster_cap: 16,
            surface_creature_cap: 4,
            underground_creature_cap: 4,
        }
    }
}

impl NaturalSpawner {
    pub fn select(
        &self,
        site: SpawnSite<'_>,
        policy: &MobPolicy,
        global_count: usize,
        local_counts: impl Fn(MobKind) -> (usize, usize),
        rng: &mut impl Rng,
    ) -> Option<(MobKind, usize)> {
        if global_count >= self.global_cap
            || !(self.min_distance..=self.max_distance).contains(&site.nearest_distance)
        {
            return None;
        }
        let mut candidates = self.rules.iter().filter(|r| r.eligible(site, policy));
        let weight: u64 = candidates.clone().map(|r| u64::from(r.weight)).sum();
        if weight == 0 {
            return None;
        }
        let mut roll = rng.random_range(0..weight);
        let chosen = candidates.find(|r| {
            if roll < u64::from(r.weight) {
                true
            } else {
                roll -= u64::from(r.weight);
                false
            }
        })?;
        let kind = chosen.kind;
        let [x, y, z] = site.pos;
        if kind == MobKind::Slime
            && !(y < 40 && slime_chunk(x >> 4, z >> 4)
                || site.tags.contains(&"swamp") && site.light <= 7)
        {
            return None;
        }
        let (category, same) = local_counts(kind);
        let cap = match (kind.is_monster(), site.surface) {
            (true, true) => self.surface_monster_cap,
            (true, false) => self.underground_monster_cap,
            (false, true) => self.surface_creature_cap,
            (false, false) => self.underground_creature_cap,
        };
        let density = match (kind, site.surface) {
            (MobKind::Creeper, true) => 5usize.saturating_sub(same),
            (MobKind::Ghast, false) => 2usize.saturating_sub(same),
            _ => usize::MAX,
        };
        let [min, max] = chosen.herd;
        let draw = rng.random::<f64>();
        let size =
            usize::from(min) + (draw * draw * f64::from(max.saturating_sub(min))).round() as usize;
        let count = size
            .min(cap.saturating_sub(category))
            .min(density)
            .min(self.global_cap - global_count);
        (count > 0).then_some((kind, count))
    }
}
