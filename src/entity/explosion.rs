use super::{
    Body, Bounds, Difficulty, ItemEntity, Terrain,
    movement::{add, norm_sq, sub, unit},
    pickup::PASSIVE_MOTION,
    trace::first_block,
};
use rand::{Rng, seq::SliceRandom};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlastProfile {
    #[default]
    Native,
    Java,
    PocketMine,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resistance {
    Air,
    Resistant(f64),
    Unbreakable,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Explosion {
    pub position: [f64; 3],
    pub size: f64,
    pub profile: BlastProfile,
}
impl Explosion {
    pub fn new(position: [f64; 3], size: f64) -> Self {
        Self {
            position,
            size: if size == 0. { 4. } else { size },
            profile: BlastProfile::Native,
        }
    }
    pub fn damage(&self, impact: f64) -> f64 {
        let factor = impact * impact + impact;
        match self.profile {
            BlastProfile::Native => (factor * 3.5 * self.size * 2. + 1.).floor(),
            BlastProfile::PocketMine => (factor * 4. * self.size * 2. + 1.).floor(),
            BlastProfile::Java => f64::from((7. * self.size * factor + 1.) as f32),
        }
    }
    pub fn player_damage(&self, impact: f64, difficulty: Difficulty) -> f64 {
        let damage = self.damage(impact);
        if self.profile != BlastProfile::Java {
            return damage;
        }
        match difficulty {
            Difficulty::Peaceful => 0.,
            Difficulty::Easy => damage.min(damage / 2. + 1.),
            Difficulty::Normal => damage,
            Difficulty::Hard => f64::from(damage as f32 * 3. / 2.),
        }
    }
    pub fn push(&self, body: &mut Body, impact: f64, eye_height: f64) {
        let mut diff = sub(body.position, self.position);
        if self.profile == BlastProfile::Java {
            diff[1] += eye_height;
        }
        body.velocity = add(body.velocity, unit(diff).map(|v| v * impact));
    }
    pub fn affect_item(&self, item: &mut ItemEntity, impact: f64, blast_proof: bool) {
        if self.profile == BlastProfile::Java {
            if !blast_proof {
                item.health = (f64::from(item.health) - self.damage(impact)) as i16;
            }
            if !item.closed() {
                self.push(&mut item.body, impact, 0.2125);
            }
        } else if !blast_proof && impact > 0. {
            item.health = 0;
        }
    }
    pub fn impact(&self, body: &Body, terrain: &impl Terrain) -> Option<f64> {
        let radius = self.size * 2.;
        let distance = norm_sq(sub(body.position, self.position)).sqrt();
        if radius <= 0.
            || distance > radius
            || (distance == 0. && self.profile != BlastProfile::Java)
        {
            return None;
        }
        Some((1. - distance / radius) * self.exposure(body.hit_box(), terrain))
    }
    pub fn exposure(&self, bounds: Bounds, terrain: &impl Terrain) -> f64 {
        let span = sub(bounds.max, bounds.min);
        let step = span.map(|v| 1. / (v * 2. + 1.));
        if step.iter().any(|&v| v <= 0. || !v.is_finite()) {
            return 0.;
        }
        let mut offset = step.map(|s| (1. - (1. / s).floor() * s) / 2.);
        offset[1] = 0.;
        let mut count = 0u32;
        let mut visible = 0u32;
        let mut x = 0.;
        while x <= 1. {
            let mut y = 0.;
            while y <= 1. {
                let mut z = 0.;
                while z <= 1. {
                    let point =
                        std::array::from_fn(|i| bounds.min[i] + span[i] * [x, y, z][i] + offset[i]);
                    let clear = if self.profile == BlastProfile::Java {
                        let delta = sub(self.position, point);
                        norm_sq(delta) < 1e-7
                            || first_block(terrain, point, delta).is_none_or(|(_, t)| t >= 1.)
                    } else {
                        first_block(terrain, self.position, sub(point, self.position)).is_none()
                    };
                    visible += u32::from(clear);
                    count += 1;
                    z += step[2];
                }
                y += step[1];
            }
            x += step[0];
        }
        if self.profile == BlastProfile::Java {
            f64::from(visible as f32 / count as f32)
        } else {
            f64::from(visible) / f64::from(count)
        }
    }
    pub fn affected_blocks(
        &self,
        rng: &mut impl Rng,
        mut resistance: impl FnMut([i32; 3]) -> Resistance,
    ) -> Vec<[i32; 3]> {
        static RAYS: LazyLock<Vec<[f64; 3]>> = LazyLock::new(|| rays(false));
        static JAVA_RAYS: LazyLock<Vec<[f64; 3]>> = LazyLock::new(|| rays(true));
        if !self.size.is_finite() || self.size <= 0. {
            return Vec::new();
        }
        let java = self.profile == BlastProfile::Java;
        let mut cache = HashMap::new();
        let mut affected = Vec::new();
        let directions = if java { &JAVA_RAYS } else { &RAYS };
        for &ray in directions.iter() {
            let mut pos = self.position;
            let mut force = if java {
                f64::from(self.size as f32 * (0.7 + rng.random::<f32>() * 0.6))
            } else {
                self.size * (0.7 + rng.random::<f64>() * 0.6)
            };
            while force > 0. {
                let p = pos.map(|v| v.floor() as i32);
                let (block, marked) = cache.entry(p).or_insert_with(|| (resistance(p), false));
                let initial = force;
                match *block {
                    Resistance::Air => {}
                    Resistance::Unbreakable => break,
                    Resistance::Resistant(r) => {
                        let r = r.max(0.);
                        if java {
                            force = f64::from(force as f32 - (r as f32 + 0.3) * 0.3);
                        } else {
                            force -= (r + 0.3) * 0.3;
                        }
                    }
                }
                if force > 0. && !*marked {
                    affected.push(p);
                    *marked = true;
                }
                pos = add(pos, ray);
                force = if java {
                    f64::from(force as f32 - 0.22500001)
                } else {
                    force - 0.225
                };
                if force >= initial {
                    break;
                }
            }
        }
        if java {
            affected.shuffle(rng);
        }
        affected
    }
}

fn rays(java: bool) -> Vec<[f64; 3]> {
    let mut result = Vec::with_capacity(1352);
    for x in 0..16 {
        for y in 0..16 {
            for z in 0..16 {
                let coord = [x, y, z];
                if !coord.iter().any(|&v| v == 0 || v == 15) {
                    continue;
                }
                let direction = coord.map(|v| {
                    if java {
                        f64::from(v as f32 / 15. * 2. - 1.)
                    } else {
                        f64::from(v) / 15. * 2. - 1.
                    }
                });
                let distance = if java { f64::from(0.3f32) } else { 0.3 };
                result.push(unit(direction).map(|v| v * distance));
            }
        }
    }
    result
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PrimedTnt {
    pub body: Body,
    pub fuse: u32,
    pub exploded: bool,
}

impl PrimedTnt {
    pub fn new(position: [f64; 3], fuse: u32, rng: &mut impl Rng) -> Self {
        let mut body = Body::new(position, 0.98, 0.98);
        let angle = rng.random::<f64>() * std::f64::consts::TAU;
        body.velocity = [-angle.sin() * 0.02, 0.1, -angle.cos() * 0.02];
        Self {
            body,
            fuse,
            exploded: false,
        }
    }
    pub fn tick(&mut self, terrain: &impl Terrain) -> Option<Explosion> {
        if self.exploded {
            return None;
        }
        self.body.tick(terrain, PASSIVE_MOTION);
        if self.fuse == 0 {
            self.exploded = true;
            return Some(Explosion::new(self.body.position, 4.));
        }
        self.fuse -= 1;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cover_blocks_exposure_and_impulse() {
        let blast = Explosion::new([0.5, 0.5, 0.5], 4.);
        let mut target = Body::player([4.5, 0.5, 0.5]);
        assert_eq!(blast.impact(&target, &|_| false), Some(0.5));
        assert_eq!(
            blast.impact(&target, &|[x, _, _]: [i32; 3]| x == 2),
            Some(0.)
        );
        let exposure = blast.exposure(target.hit_box(), &|[x, y, _]: [i32; 3]| x == 2 && y == 0);
        assert!(exposure > 0. && exposure < 1.);
        blast.push(&mut target, 0.5, 1.62);
        assert_eq!(target.velocity, [0.5, 0., 0.]);
    }
    #[test]
    fn damage_rounding_depends_on_profile() {
        let mut blast = Explosion::new([0.; 3], 0.);
        assert_eq!(blast.damage(0.5), 22.);
        blast.profile = BlastProfile::PocketMine;
        assert_eq!(blast.damage(0.5), 25.);
        blast.profile = BlastProfile::Java;
        assert_eq!(blast.player_damage(0.5, Difficulty::Easy), 12.);
        assert_eq!(blast.player_damage(0.5, Difficulty::Hard), 33.);
        assert_eq!(blast.player_damage(0.5, Difficulty::Peaceful), 0.);
    }
    #[test]
    fn rays_stop_at_unbreakable_blocks_and_query_each_position_once() {
        let blast = Explosion::new([0.5; 3], 2.);
        let mut queried = std::collections::HashSet::new();
        let blocks = blast.affected_blocks(&mut rand::rng(), |p| {
            assert!(queried.insert(p));
            if p[0] == 1 {
                Resistance::Unbreakable
            } else {
                Resistance::Air
            }
        });
        assert!(blocks.contains(&[0; 3]));
        assert!(blocks.iter().all(|p| p[0] <= 0));
        assert_eq!(
            blocks
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            blocks.len()
        );
    }
    #[test]
    fn fuse_fires_exactly_once() {
        let mut tnt = PrimedTnt::new([0.; 3], 2, &mut rand::rng());
        assert!(tnt.tick(&|_| false).is_none());
        assert!(tnt.tick(&|_| false).is_none());
        assert_eq!(tnt.tick(&|_| false).unwrap().size, 4.);
        assert!(tnt.tick(&|_| false).is_none());
    }
}
