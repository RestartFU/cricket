use super::super::movement::unit;
use super::{Difficulty, Mob, MobKind, MobPolicy, add, norm_sq, sub};
use crate::entity::{EffectKind, Terrain};
use rand::Rng;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub id: u64,
    pub position: [f64; 3],
    pub width: f64,
    pub eye_height: f64,
    pub visible: bool,
    pub invisible: bool,
    pub looking_at_mob: bool,
    pub tempting: bool,
}

impl Target {
    pub fn player(id: u64, position: [f64; 3]) -> Self {
        Self {
            id,
            position,
            width: 0.6,
            eye_height: 1.62,
            visible: true,
            invisible: false,
            looking_at_mob: false,
            tempting: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MobAction {
    Melee {
        target: u64,
        damage: f64,
        poison_ticks: u16,
    },
    Arrow(u64),
    SmallFireball(u64),
    Fireball(u64),
    Fangs(u64),
    Explode {
        power: f64,
        break_blocks: bool,
    },
    LayEggs(u32),
    Despawn,
}

impl Mob {
    pub fn tick(
        &mut self,
        terrain: &impl Terrain,
        policy: &MobPolicy,
        targets: &[Target],
        difficulty: Difficulty,
        light: u8,
        rng: &mut impl Rng,
    ) -> Option<MobAction> {
        if self.living.dead() {
            self.death_ticks = self.death_ticks.saturating_sub(1);
            return (self.death_ticks == 0).then_some(MobAction::Despawn);
        }
        if policy.dormant(self.kind) {
            return None;
        }
        self.living.immunity_ticks = self.living.immunity_ticks.saturating_sub(1);
        self.living.difficulty = difficulty;
        self.living.tick_effects(false);
        self.player_hurt_ticks = self.player_hurt_ticks.saturating_sub(1);
        self.attack_cooldown = self.attack_cooldown.saturating_sub(1);
        self.anger_ticks = self.anger_ticks.saturating_sub(1);
        self.love_ticks = self.love_ticks.saturating_sub(1);
        self.breed_cooldown = self.breed_cooldown.saturating_sub(1);
        let baby = self.baby();
        self.age -= self.age.signum();
        if baby && !self.baby() {
            self.resize();
        }
        if self.kind.fire_immune() {
            self.living.on_fire_ticks = 0;
        }
        if self.living.dead() {
            self.death_ticks = 20;
            return None;
        }
        let target = self.choose_target(targets, difficulty, light, rng);
        let (destination, attack) = if let Some(t) = target {
            self.engage(t, difficulty, policy)
        } else {
            if self.kind == MobKind::Creeper {
                self.fuse = self.fuse.saturating_sub(1);
            }
            self.charge = 0;
            (None, None)
        };
        if self.living.dead() {
            return attack;
        }
        let destination = if let Some(goal) = destination {
            self.navigate(terrain, goal, rng)
        } else {
            self.stop_navigation();
            None
        };
        self.travel(terrain, destination);
        self.living.tick_environment();
        if self.living.dead() {
            self.death_ticks = 20;
            return None;
        }
        if self.kind == MobKind::Chicken && !self.baby() && !policy.disable_breeding {
            if self.egg_ticks == 0 {
                self.egg_ticks = rng.random_range(6000..=12000);
            }
            self.egg_ticks -= 1;
            if self.egg_ticks == 0 {
                return Some(MobAction::LayEggs(self.stack_size()));
            }
        }
        attack
    }

    fn choose_target(
        &mut self,
        targets: &[Target],
        difficulty: Difficulty,
        light: u8,
        rng: &mut impl Rng,
    ) -> Option<Target> {
        let position = self.body.position;
        let distance = |t: &Target| norm_sq(sub(t.position, position));
        if !self.kind.is_monster() {
            return targets
                .iter()
                .copied()
                .filter(|t| t.tempting && distance(t) < 100.)
                .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        }
        if difficulty == Difficulty::Peaceful {
            self.target = None;
            return None;
        }
        let range = self.kind.definition().follow_range;
        if let Some(t) = targets
            .iter()
            .find(|t| Some(t.id) == self.target && distance(t) <= range * range)
        {
            self.unseen = if t.visible {
                0
            } else {
                self.unseen.saturating_add(1)
            };
            if self.unseen <= 60 || !matches!(self.kind, MobKind::Blaze | MobKind::Evoker) {
                return Some(*t);
            }
        }
        self.target = None;
        self.unseen = 0;
        if matches!(self.kind, MobKind::Spider | MobKind::CaveSpider) && light > 7 {
            return None;
        }
        if self.kind != MobKind::Enderman && !rng.random_ratio(1, 10) {
            return None;
        }
        let nearest = targets
            .iter()
            .copied()
            .filter(|t| {
                let radius = if t.invisible { range * 0.7 } else { range };
                t.visible
                    && distance(t) < radius * radius
                    && (self.kind != MobKind::Enderman || t.looking_at_mob)
            })
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        self.target = Some(nearest.id);
        if self.kind == MobKind::Skeleton {
            self.attack_cooldown = 30;
        }
        Some(nearest)
    }

    fn engage(
        &mut self,
        t: Target,
        difficulty: Difficulty,
        policy: &MobPolicy,
    ) -> (Option<[f64; 3]>, Option<MobAction>) {
        use MobKind::*;
        let def = self.kind.definition();
        let diff = sub(t.position, self.body.position);
        let d = norm_sq(diff).sqrt();
        let horizontal = diff[0].hypot(diff[2]);
        self.pitch = -(diff[1] + t.eye_height - def.eye_height * self.scale())
            .atan2(horizontal)
            .to_degrees();
        let mut destination = Some(t.position);
        let mut action = None;
        match self.kind {
            Creeper if self.fuse > 0 || d <= 2.5 => {
                destination = None;
                if d <= 6. && t.visible {
                    self.fuse = self.fuse.saturating_add(1);
                    if self.fuse >= 30 {
                        self.living.health.add(-self.living.health.max());
                        action = Some(MobAction::Explode {
                            power: if self.charged { 6. } else { 3. },
                            break_blocks: !policy.disable_griefing,
                        });
                    }
                } else {
                    self.fuse = self.fuse.saturating_sub(1);
                }
            }
            Skeleton => {
                if t.visible && d <= 11.25 {
                    destination = None;
                }
                if t.visible && d <= 15. && self.attack_cooldown == 0 {
                    self.attack_cooldown = if difficulty == Difficulty::Hard {
                        40
                    } else {
                        60
                    };
                    action = Some(MobAction::Arrow(t.id));
                }
            }
            Blaze if d >= 2. => {
                if diff[1] + t.eye_height > def.eye_height + 0.5 && self.body.velocity[1] < 0.3 {
                    self.body.velocity[1] += 0.3 * (0.6 - self.body.velocity[1]);
                }
                if t.visible && d <= 48. {
                    if d <= 16. {
                        destination = None;
                    }
                    self.charge += 1;
                    if self.charge > 60 && self.charge % 6 == 0 {
                        action = Some(MobAction::SmallFireball(t.id));
                        if self.charge >= 78 {
                            self.charge = -40;
                        }
                    }
                }
            }
            Ghast => {
                destination = None;
                if t.visible && d < 64. {
                    self.charge += 1;
                    if self.charge == 20 {
                        self.charge = -40;
                        action = Some(MobAction::Fireball(t.id));
                    }
                } else {
                    self.charge = 0;
                }
            }
            Evoker => {
                if self.charge > 0 {
                    self.charge -= 1;
                    destination = None;
                    if self.charge == 0 && t.visible && d <= 12. {
                        action = Some(MobAction::Fangs(t.id));
                    }
                } else if t.visible && d <= 12. {
                    destination = if d < 5. {
                        Some(sub(self.body.position, unit(diff).map(|v| v * 4.)))
                    } else {
                        None
                    };
                    if self.attack_cooldown == 0 {
                        self.attack_cooldown = 100;
                        self.charge = 20;
                    }
                }
            }
            Pig | Cow | Sheep | Chicken => {
                if d < 2.5 {
                    destination = None;
                }
            }
            _ => {
                let reach = (2. * def.width * self.scale() + t.width).max(1.5);
                let damage = self.kind.attack_damage(self.variant, difficulty);
                if self.kind.is_slime() && self.body.on_ground {
                    self.jumped = true;
                }
                if damage > 0.
                    && horizontal <= reach
                    && diff[1].abs() < 2.5
                    && self.attack_cooldown == 0
                {
                    self.attack_cooldown = if self.kind.is_slime() { 10 } else { 20 };
                    let poison_ticks = match (self.kind, difficulty) {
                        (CaveSpider, Difficulty::Normal) => 140,
                        (CaveSpider, Difficulty::Hard) => 300,
                        _ => 0,
                    };
                    action = Some(MobAction::Melee {
                        target: t.id,
                        damage,
                        poison_ticks,
                    });
                }
            }
        }
        (destination, action)
    }

    pub fn travel(&mut self, terrain: &impl Terrain, destination: Option<[f64; 3]>) {
        let flying = self.kind == MobKind::Ghast;
        let mut desired = [0.; 3];
        if let Some(point) = destination {
            let mut delta = sub(point, self.body.position);
            if !flying {
                delta[1] = 0.;
            }
            let length = norm_sq(delta).sqrt();
            if length > 0.01 {
                let speed = self.living.movement_speed() * if flying { 1. } else { 0.43 };
                desired = delta.map(|x| x * speed.min(length) / length);
                let yaw = (-delta[0]).atan2(delta[2]).to_degrees();
                let turn = (yaw - self.yaw + 180.).rem_euclid(360.) - 180.;
                self.yaw += turn.clamp(-30., 30.);
            }
        }
        let grounded = self.body.on_ground;
        let mut velocity = self.body.velocity;
        if flying {
            velocity = add(velocity.map(|v| v * 0.91), desired.map(|v| v * 0.09));
        } else if self.living.submerged {
            for i in [0, 2] {
                velocity[i] = velocity[i] * 0.8 + desired[i] * 0.12;
            }
            velocity[1] = velocity[1] * 0.8 + 0.02;
        } else {
            let (friction, blend) = if grounded {
                let f = 0.546 * terrain.friction(self.body.below()) / 0.6;
                (f, 1. - f)
            } else {
                (0.91, 0.05)
            };
            for i in [0, 2] {
                velocity[i] = velocity[i] * friction + desired[i] * blend;
            }
            velocity[1] = (velocity[1] - 0.08) * 0.98;
            if matches!(self.kind, MobKind::Chicken | MobKind::Blaze) && velocity[1] < 0. {
                velocity[1] *= 0.6;
            }
            if let Some(levitation) = self.living.effect(EffectKind::Levitation) {
                velocity[1] = 0.05 * f64::from(levitation.level);
            }
        }
        if self.jumped && grounded && !flying {
            velocity[1] = 0.42 + 0.1 * f64::from(self.living.level(EffectKind::JumpBoost));
        }
        self.body.velocity = velocity;
        let delta = self.body.move_and_collide(terrain);
        let collided = velocity[0] != self.body.velocity[0] || velocity[2] != self.body.velocity[2];
        self.jumped = collided && self.body.on_ground && destination.is_some() && !flying;
        if collided
            && matches!(self.kind, MobKind::Spider | MobKind::CaveSpider)
            && destination.is_some()
        {
            self.body.velocity[1] = 0.2;
            self.body.fall_distance = 0.;
        } else if !flying
            && !self.living.submerged
            && !matches!(
                self.kind,
                MobKind::Chicken | MobKind::Blaze | MobKind::MagmaCube
            )
        {
            let damage = self
                .body
                .update_fall(delta[1], self.living.level(EffectKind::JumpBoost));
            if damage > 0. {
                self.living.hurt(damage, crate::entity::DamageSource::Fall);
            }
        }
    }
}
