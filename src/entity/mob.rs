mod behaviour;
mod kind;
mod loot;
mod navigation;
mod policy;
mod spawn;

use super::{
    Body, Bounds, DamageSource, Difficulty, EffectKind, Health, Living,
    movement::{add, norm_sq, sub},
};
pub use behaviour::{MobAction, Target};
pub use kind::{Definition, MobKind};
pub use loot::Drop;
pub use policy::{MobPolicy, SpawnRoute, Stacking};
use rand::Rng;
use serde::{Deserialize, Serialize};
pub use spawn::{NaturalSpawner, SpawnRule, SpawnSite, slime_chunk};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mob {
    pub kind: MobKind,
    pub body: Body,
    pub living: Living,
    pub name: String,
    pub persistent: bool,
    pub from_spawner: bool,
    pub variant: u8,
    pub colour: u8,
    pub sheared: bool,
    pub charged: bool,
    pub age: i32,
    pub love_ticks: u16,
    pub breed_cooldown: u16,
    pub target: Option<u64>,
    pub last_player: Option<u64>,
    pub player_hurt_ticks: u16,
    pub anger_ticks: u16,
    pub attack_cooldown: u16,
    pub fuse: u8,
    pub charge: i16,
    pub death_ticks: u8,
    pub egg_ticks: u16,
    pub yaw: f64,
    pub pitch: f64,
    stack: u32,
    unseen: u16,
    jumped: bool,
    #[serde(skip)]
    navigation: navigation::Navigation,
}

impl Mob {
    pub fn new(kind: MobKind, position: [f64; 3]) -> Self {
        let def = kind.definition();
        Self {
            kind,
            body: Body::new(position, def.width, def.height),
            living: Living {
                health: Health::new(def.health, def.health),
                speed: def.speed,
                ..Living::default()
            },
            name: String::new(),
            persistent: false,
            from_spawner: false,
            variant: if kind.is_slime() { 4 } else { 0 },
            colour: 0,
            sheared: false,
            charged: false,
            age: 0,
            love_ticks: 0,
            breed_cooldown: 0,
            target: None,
            last_player: None,
            player_hurt_ticks: 0,
            anger_ticks: 0,
            attack_cooldown: 0,
            fuse: 0,
            charge: 0,
            death_ticks: 0,
            egg_ticks: 0,
            yaw: 0.,
            pitch: 0.,
            stack: 1,
            unseen: 0,
            jumped: false,
            navigation: navigation::Navigation::default(),
        }
    }

    pub fn spawn(
        kind: MobKind,
        position: [f64; 3],
        route: SpawnRoute,
        policy: &MobPolicy,
        rng: &mut impl Rng,
    ) -> Option<Self> {
        if !policy.allows(kind, route) {
            return None;
        }
        let mut mob = Self::new(kind, position);
        mob.from_spawner = route == SpawnRoute::Spawner;
        mob.persistent = route == SpawnRoute::SpawnEgg;
        match kind {
            MobKind::Sheep => {
                mob.colour = match rng.random_range(0..100_000) {
                    ..5000 => 15,
                    5000..10000 => 7,
                    10000..15000 => 8,
                    15000..18000 => 12,
                    18000..18164 => 6,
                    _ => 0,
                };
            }
            MobKind::Chicken => mob.egg_ticks = rng.random_range(6000..=12000),
            MobKind::Slime | MobKind::MagmaCube => {
                mob.set_slime_size(1 << rng.random_range(0..3));
            }
            _ => {}
        }
        Some(mob)
    }

    pub fn baby(&self) -> bool {
        self.age < 0
    }
    pub fn set_baby(&mut self, baby: bool) {
        self.age = if baby { -24000 } else { 0 };
        self.resize();
    }

    pub fn set_slime_size(&mut self, size: u8) -> bool {
        if !self.kind.is_slime() || !matches!(size, 1 | 2 | 4) {
            return false;
        }
        self.variant = size;
        let health = f64::from(size).powi(2);
        self.living.health = Health::new(health, health);
        self.resize();
        true
    }

    pub fn scale(&self) -> f64 {
        if self.kind.is_slime() {
            f64::from(self.variant.max(1)) / 4.
        } else if self.baby() {
            0.5
        } else {
            1.
        }
    }

    fn resize(&mut self) {
        let def = self.kind.definition();
        self.body.bounds = Bounds::from_size(def.width * self.scale(), def.height * self.scale());
    }

    pub fn stack_size(&self) -> u32 {
        self.stack.max(1)
    }
    pub fn set_stack_size(&mut self, value: u32) {
        self.stack = value.max(1);
    }
    pub fn name_tag(&self) -> String {
        if self.name.is_empty() && self.stack > 1 {
            format!("{}x", self.stack)
        } else {
            self.name.clone()
        }
    }

    fn stackable(&self) -> bool {
        !self.living.dead()
            && self.name.is_empty()
            && !self.baby()
            && self.love_ticks == 0
            && self.breed_cooldown == 0
            && self.anger_ticks == 0
            && self.living.immunity_ticks == 0
            && self.fuse == 0
            && self.living.on_fire_ticks == 0
            && self.living.effects().is_empty()
    }

    pub fn merge(&mut self, other: &Self, policy: &MobPolicy) -> bool {
        let Some(stacking) = policy.stacking else {
            return false;
        };
        let Some(total) = self.stack_size().checked_add(other.stack_size()) else {
            return false;
        };
        let radius = if stacking.radius > 0. {
            stacking.radius
        } else {
            5.
        };
        if self.kind != other.kind
            || policy.dormant(self.kind)
            || !self.stackable()
            || !other.stackable()
            || self.variant != other.variant
            || self.colour != other.colour
            || self.sheared != other.sheared
            || self.charged != other.charged
            || self.persistent != other.persistent
            || self.target.zip(other.target).is_some_and(|(a, b)| a != b)
            || self.player_hurt_ticks > 0 && other.player_hurt_ticks > 0
            || stacking.max_size > 0 && total > stacking.max_size
            || norm_sq(sub(self.body.position, other.body.position)) > radius * radius
        {
            return false;
        }
        let health = self
            .living
            .health
            .current()
            .min(other.living.health.current());
        let credited = if self.player_hurt_ticks > 0 {
            (self.last_player, self.player_hurt_ticks)
        } else {
            (other.last_player, other.player_hurt_ticks)
        };
        if self.target.is_none() && other.target.is_some()
            || self.target.is_none() == other.target.is_none()
                && other.stack_size() > self.stack_size()
        {
            self.clone_from(other);
        }
        self.living
            .health
            .add(health - self.living.health.current());
        (self.last_player, self.player_hurt_ticks) = credited;
        self.stack = total;
        true
    }

    pub fn split_remainder(&mut self) -> Option<Self> {
        if self.stack <= 1 {
            return None;
        }
        let mut remainder = Self::new(self.kind, self.body.position);
        remainder.name.clone_from(&self.name);
        remainder.persistent = self.persistent;
        remainder.from_spawner = self.from_spawner;
        if self.kind.is_slime() {
            remainder.set_slime_size(self.variant);
        } else {
            remainder.variant = self.variant;
        }
        remainder.colour = self.colour;
        remainder.sheared = self.sheared;
        remainder.charged = self.charged;
        remainder.age = self.age;
        remainder.yaw = self.yaw;
        remainder.pitch = self.pitch;
        remainder.resize();
        remainder.stack = self.stack - 1;
        self.stack = 1;
        Some(remainder)
    }

    pub fn feed(&mut self, item: &str, policy: &MobPolicy) -> Option<Vec<Self>> {
        if !self.kind.eats(item)
            || !policy.allows(self.kind, SpawnRoute::Breeding)
            || !self.baby() && (self.love_ticks > 0 || self.breed_cooldown > 0 || self.age != 0)
        {
            return None;
        }
        let remainder = self.split_remainder().into_iter().collect();
        if self.baby() {
            self.age = (self.age + 2400).min(0);
            self.resize();
        } else {
            self.love_ticks = 600;
        }
        Some(remainder)
    }

    pub fn breed(
        &mut self,
        other: &mut Self,
        policy: &MobPolicy,
        rng: &mut impl Rng,
    ) -> Option<(Self, u8)> {
        if self.kind != other.kind
            || self.love_ticks == 0
            || other.love_ticks == 0
            || !policy.allows(self.kind, SpawnRoute::Breeding)
        {
            return None;
        }
        self.love_ticks = 0;
        other.love_ticks = 0;
        self.breed_cooldown = 1200;
        other.breed_cooldown = 1200;
        let mut child = Self::new(
            self.kind,
            add(self.body.position, other.body.position).map(|v| v / 2.),
        );
        child.set_baby(true);
        let parent = if rng.random_bool(0.5) { other } else { self };
        child.variant = parent.variant;
        child.colour = parent.colour;
        Some((child, rng.random_range(1..=7)))
    }

    pub fn hurt(
        &mut self,
        amount: f64,
        source: DamageSource,
        attacker: Option<u64>,
        policy: &MobPolicy,
    ) -> Option<f64> {
        if policy.dormant(self.kind)
            || self.living.dead()
            || amount < 0.
            || !amount.is_finite()
            || source.fire()
                && (self.kind.fire_immune() || self.living.level(EffectKind::FireResistance) > 0)
        {
            return None;
        }
        let before = self.living.immunity_ticks;
        let hit = self.living.hit(amount, source);
        if !hit.accepted {
            return None;
        }
        if before != 0 {
            self.living.immunity_ticks = before;
        }
        if let Some(id) = attacker {
            self.last_player = Some(id);
            self.player_hurt_ticks = 400;
            if self.kind.is_monster() {
                self.target = Some(id);
            }
        }
        if self.living.dead() {
            self.target = None;
            self.death_ticks = 20;
        }
        Some(hit.health_lost)
    }

    pub fn should_despawn(
        &self,
        difficulty: Difficulty,
        nearest_distance: f64,
        tick: u64,
        policy: &MobPolicy,
    ) -> bool {
        !policy.dormant(self.kind)
            && !self.persistent
            && self.name.is_empty()
            && self.kind.is_monster()
            && (difficulty == Difficulty::Peaceful
                || tick.is_multiple_of(20) && nearest_distance > 128.)
    }
}

#[cfg(test)]
mod tests;
