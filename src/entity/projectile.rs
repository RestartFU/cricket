use super::{
    Body, Bounds, Effect, EffectKind, Motion, Terrain,
    movement::{add, norm_sq, sub},
    trace::first_block,
};
use rand::Rng;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectileKind {
    Arrow,
    Fireball,
    SmallFireball,
    Egg,
    Snowball,
    EnderPearl,
    SplashPotion,
    LingeringPotion,
    BottleOfEnchanting,
}
impl ProjectileKind {
    fn motion(self) -> Motion {
        use ProjectileKind::*;
        let gravity = match self {
            Egg | Snowball | EnderPearl => 0.03,
            Arrow | SplashPotion | LingeringPotion => 0.05,
            BottleOfEnchanting => 0.07,
            Fireball | SmallFireball => 0.,
        };
        Motion {
            gravity,
            drag: if matches!(self, Fireball | SmallFireball) {
                0.
            } else {
                0.01
            },
            drag_before_gravity: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Collider {
    pub id: u64,
    pub bounds: Bounds,
    pub shield_blocks: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collision {
    Entity(u64),
    Block([i32; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    pub collision: Collision,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub damage: Option<f64>,
    pub reflected: bool,
    pub chicks: u8,
    pub experience: u8,
}

impl Impact {
    pub fn splash_effect(
        &self,
        id: u64,
        body: &Body,
        mut effect: Effect,
        duration_factor: f64,
    ) -> Option<Effect> {
        let distance = norm_sq(sub(body.position, self.position)).sqrt();
        let area = Bounds::from_size(0.25, 0.25).translated(self.position);
        let radius = [4.125, 2.125, 4.125];
        let splash = Bounds {
            min: sub(area.min, radius),
            max: add(area.max, radius),
        };
        if distance > 4. || !body.hit_box().intersects(splash) {
            return None;
        }
        let scale = if self.collision == Collision::Entity(id) {
            1.
        } else {
            1. - distance / 4.
        };
        match effect.kind {
            EffectKind::InstantHealth | EffectKind::InstantDamage => effect.potency = scale,
            _ => {
                if let Some(duration) = effect.remaining {
                    let ticks = (f64::from(duration) * duration_factor * scale) as u32;
                    if ticks < 20 {
                        return None;
                    }
                    effect.remaining = Some(ticks);
                }
            }
        }
        Some(effect)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Projectile {
    pub kind: ProjectileKind,
    #[serde(default)]
    pub potion_id: u8,
    pub body: Body,
    pub owner: Option<u64>,
    pub critical: bool,
    #[serde(default)]
    pub travelled: bool,
    pub piercing: u8,
    pub base_damage: f64,
    pub pocketmine: bool,
    pub yaw: f64,
    pub pitch: f64,
    pub closed: bool,
    pub age: u32,
    pub(crate) attached: Option<[i32; 3]>,
    attached_ticks: u16,
    hit: Vec<u64>,
}

impl Projectile {
    pub fn new(
        kind: ProjectileKind,
        position: [f64; 3],
        velocity: [f64; 3],
        owner: Option<u64>,
    ) -> Self {
        let size = match kind {
            ProjectileKind::Fireball => 1.,
            ProjectileKind::SmallFireball => 0.3125,
            _ => 0.25,
        };
        let mut body = Body::new(position, size, size);
        body.velocity = velocity;
        let base_damage = match kind {
            ProjectileKind::Arrow => 2.,
            ProjectileKind::Egg | ProjectileKind::Snowball | ProjectileKind::EnderPearl => 0.,
            _ => -1.,
        };
        Self {
            kind,
            potion_id: 0,
            body,
            owner,
            base_damage,
            critical: false,
            travelled: false,
            pocketmine: false,
            piercing: 0,
            yaw: 0.,
            pitch: 0.,
            closed: false,
            age: 0,
            attached: None,
            attached_ticks: 0,
            hit: Vec::new(),
        }
    }
    pub fn attached(&self) -> Option<[i32; 3]> {
        self.attached
    }
    pub fn can_pick_up(&self) -> bool {
        !self.closed && self.attached_ticks > 5
    }
    pub fn tick(
        &mut self,
        terrain: &impl Terrain,
        targets: &[Collider],
        rng: &mut impl Rng,
    ) -> Option<Impact> {
        if self.closed {
            return None;
        }
        let owner_grace = self.age < 5;
        self.age = self.age.saturating_add(1);
        if let Some(block) = self.attached {
            let hit_box = self.body.hit_box();
            if terrain
                .collision_boxes(block)
                .iter()
                .any(|b| hit_box.intersects(b.translated(block.map(f64::from)).grow(0.05)))
            {
                self.attached_ticks += 1;
                self.closed = self.attached_ticks > 1200;
                return None;
            }
            self.attached = None;
            self.attached_ticks = 0;
        }
        let start = self.body.position;
        let before = self.body.velocity;
        let delta = self.kind.motion().velocity(before, None);
        self.body.velocity = delta;
        self.yaw = delta[0].atan2(delta[2]).to_degrees();
        self.pitch = delta[1].atan2(delta[0].hypot(delta[2])).to_degrees();
        if norm_sq(delta) < 1e-12 {
            return None;
        }
        let mut nearest = first_block(terrain, start, delta)
            .map(|(block, time)| (Collision::Block(block), time, false));
        for target in targets {
            if (owner_grace && self.owner == Some(target.id)) || self.hit.contains(&target.id) {
                continue;
            }
            if let Some(time) = target.bounds.grow(0.3).ray_hit(start, delta)
                && nearest.is_none_or(|(_, t, _)| time < t)
            {
                nearest = Some((Collision::Entity(target.id), time, target.shield_blocks));
            }
        }
        let Some((collision, t, blocked)) = nearest else {
            self.body.position = add(start, delta);
            return None;
        };
        let position = add(start, delta.map(|v| v * t));
        self.body.position = position;
        let arrow = self.kind == ProjectileKind::Arrow;
        let reflected = arrow && blocked && self.piercing == 0;
        let damage = if matches!(collision, Collision::Entity(_)) && self.base_damage >= 0. {
            let mut damage = (self.base_damage * norm_sq(before).sqrt()).ceil();
            if self.pocketmine {
                damage = self.base_damage.ceil();
                if arrow {
                    damage = (norm_sq(delta).sqrt() * damage).ceil();
                }
            } else if self.critical {
                damage += rng.random::<f64>() * damage / 2.;
            }
            Some(damage)
        } else {
            None
        };
        if self.pocketmine {
            self.critical = false;
        }
        match collision {
            Collision::Block(block) if arrow => {
                self.attached = Some(block);
                self.body.velocity = [0.; 3];
            }
            Collision::Block(_) => {
                self.body.velocity = [0.; 3];
                self.closed = true;
            }
            Collision::Entity(_) if reflected => {
                self.body.velocity = delta.map(|v| v * (-0.1));
                self.body.position = sub(position, super::movement::unit(delta).map(|v| v * 1e-6));
            }
            Collision::Entity(id) => {
                if self.piercing == 0 {
                    self.body.velocity = [0.; 3];
                }
                self.hit.push(id);
                self.closed = self.hit.len() > usize::from(self.piercing);
            }
        }
        let chicks = if self.kind == ProjectileKind::Egg && rng.random_ratio(1, 8) {
            if rng.random_ratio(1, 32) { 4 } else { 1 }
        } else {
            0
        };
        let experience = if self.kind == ProjectileKind::BottleOfEnchanting {
            rng.random_range(3..=11)
        } else {
            0
        };
        Some(Impact {
            collision,
            position,
            velocity: delta,
            damage,
            reflected,
            chicks,
            experience,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn arrow() -> Projectile {
        Projectile::new(ProjectileKind::Arrow, [0., 0.5, 0.5], [4., 0., 0.], Some(1))
    }
    fn target(id: u64, x: f64) -> Collider {
        Collider {
            id,
            bounds: Bounds::UNIT.translated([x, 0., 0.]),
            shield_blocks: false,
        }
    }
    #[test]
    fn arrow_stops_at_wall_before_target_and_drops_when_wall_is_removed() {
        let mut arrow = arrow();
        let wall = |[x, _, _]: [i32; 3]| x == 2;
        let hit = arrow
            .tick(&wall, &[target(2, 3.)], &mut rand::rng())
            .unwrap();
        assert_eq!(hit.collision, Collision::Block([2, 0, 0]));
        assert_eq!(hit.position[0], 2.);
        for _ in 0..6 {
            arrow.tick(&wall, &[], &mut rand::rng());
        }
        assert!(arrow.can_pick_up());
        arrow.tick(&|_| false, &[], &mut rand::rng());
        assert_eq!(arrow.attached(), None);
        assert_eq!(arrow.body.velocity[1], -0.05);
    }
    #[test]
    fn piercing_skips_owner_and_already_hit_targets() {
        let targets = [target(1, 0.), target(2, 1.), target(3, 2.)];
        let mut arrow = arrow();
        arrow.piercing = 1;
        let first = arrow.tick(&|_| false, &targets, &mut rand::rng()).unwrap();
        assert_eq!(
            (first.collision, first.damage),
            (Collision::Entity(2), Some(8.))
        );
        assert!(!arrow.closed);
        let second = arrow.tick(&|_| false, &targets, &mut rand::rng()).unwrap();
        assert_eq!(second.collision, Collision::Entity(3));
        assert!(arrow.closed);
    }
    #[test]
    fn shield_reflects_and_splash_falloff_respects_direct_hits() {
        let mut arrow = arrow();
        let hit = arrow
            .tick(
                &|_| false,
                &[Collider {
                    shield_blocks: true,
                    ..target(2, 1.)
                }],
                &mut rand::rng(),
            )
            .unwrap();
        assert!(hit.reflected && arrow.body.velocity[0] < 0.);
        let body = Body::player(add(hit.position, [2., 0., 0.]));
        let speed = Effect::new(EffectKind::Speed, 1, 38);
        assert_eq!(hit.splash_effect(2, &body, speed, 1.), Some(speed));
        assert!(hit.splash_effect(3, &body, speed, 1.).is_none());
        let healing = Effect::new(EffectKind::InstantHealth, 1, 0);
        assert_eq!(
            hit.splash_effect(3, &body, healing, 1.).unwrap().potency,
            0.5
        );
    }
}
