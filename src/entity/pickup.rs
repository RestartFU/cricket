use super::{
    Body, Bounds, Motion, Terrain,
    movement::{add, norm_sq, sub, unit},
};
use crate::item::Stack;
use rand::Rng;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(super) const PASSIVE_MOTION: Motion = Motion {
    gravity: 0.04,
    drag: 0.02,
    drag_before_gravity: true,
};
const LIFETIME: u32 = 6000;
const PICKUP_DELAY: u16 = 10;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemEntity {
    pub stack: Stack,
    pub body: Body,
    pub owner: Option<Uuid>,
    pub pickup_delay: u16,
    pub age: u32,
    pub health: i16,
}

impl ItemEntity {
    pub fn new(position: [f64; 3], stack: Stack) -> Self {
        let stack = if stack.count() > stack.max_count() {
            stack.with_count(stack.max_count())
        } else {
            stack
        };
        Self {
            stack,
            body: Body::new(position, 0.25, 0.25),
            owner: None,
            pickup_delay: PICKUP_DELAY,
            age: 0,
            health: 5,
        }
    }
    pub fn closed(&self) -> bool {
        self.stack.is_empty() || self.age > LIFETIME || self.health <= 0
    }
    pub fn pickup_box(&self) -> Bounds {
        let b = self.body.hit_box();
        let grow = [1., 0.5, 1.];
        Bounds {
            min: sub(b.min, grow),
            max: add(b.max, grow),
        }
    }
    pub fn tick(&mut self, terrain: &impl Terrain) -> bool {
        if self.closed() {
            return false;
        }
        self.body.tick(terrain, PASSIVE_MOTION);
        self.age += 1;
        if self.pickup_delay == 0 {
            return !self.closed();
        }
        if self.pickup_delay < i16::MAX as u16 {
            self.pickup_delay -= 1;
        }
        false
    }
    fn refresh(&mut self) {
        self.health = 5;
        self.age = 0;
        self.pickup_delay = PICKUP_DELAY;
        self.body.on_ground = false;
        self.body.fall_distance = 0.;
    }
    pub fn merge_into(&mut self, other: &mut Self) -> u16 {
        if self.closed()
            || other.closed()
            || self.owner != other.owner
            || self.pickup_delay != 0
            || !self.pickup_box().intersects(other.body.hit_box())
            || self.stack.count() >= self.stack.max_count()
            || other.stack.count() >= other.stack.max_count()
        {
            return 0;
        }
        let moved = other.stack.add_stack(&mut self.stack);
        if moved > 0 {
            self.refresh();
            other.refresh();
        }
        moved
    }
    fn collect(&mut self, amount: u16) -> u16 {
        let accepted = self.stack.decrement(amount);
        if accepted > 0 && !self.closed() {
            self.body.velocity = [0.; 3];
            self.refresh();
        }
        accepted
    }
    pub fn try_pickup(
        &mut self,
        bounds: Bounds,
        accept: impl FnOnce(&Stack, Option<Uuid>) -> u16,
    ) -> u16 {
        if self.closed() || self.pickup_delay != 0 || !self.pickup_box().intersects(bounds) {
            return 0;
        }
        self.collect(accept(&self.stack, self.owner))
    }
    pub fn try_hopper(&mut self, accept: impl FnOnce([i32; 3], &Stack) -> u16) -> u16 {
        if self.closed() {
            return 0;
        }
        let amount = accept(self.body.below(), &self.stack);
        let moved = self.collect(amount);
        if moved > 0 && !self.closed() {
            self.body.position = self.body.position.map(|v| v.floor() + 0.5);
        }
        moved
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Collector {
    pub id: u64,
    pub body: Body,
    pub eye_height: f64,
    pub dead: bool,
    pub can_collect: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExperienceOrb {
    pub body: Body,
    pub value: u32,
    pub target: Option<u64>,
    pub age: u32,
    search_delay: u8,
}

impl ExperienceOrb {
    pub fn new(position: [f64; 3], value: u32, rng: &mut impl Rng) -> Self {
        let mut body = Body::new(position, 0.25, 0.25);
        body.velocity = [
            (rng.random::<f64>() * 0.2 - 0.1) * 2.,
            rng.random::<f64>() * 0.4,
            (rng.random::<f64>() * 0.2 - 0.1) * 2.,
        ];
        Self {
            body,
            value: value.max(1),
            target: None,
            age: 0,
            search_delay: 20,
        }
    }
    pub fn split(position: [f64; 3], mut amount: u32, rng: &mut impl Rng) -> Vec<Self> {
        let mut orbs = Vec::new();
        for value in [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1] {
            while amount >= value {
                orbs.push(Self::new(position, value, rng));
                amount -= value;
            }
        }
        orbs
    }
    pub fn closed(&self) -> bool {
        self.value == 0 || self.age > LIFETIME
    }
    pub fn tick(
        &mut self,
        terrain: &impl Terrain,
        nearby: &[Collector],
        accept: impl FnOnce(u64, u32) -> bool,
    ) -> Option<u64> {
        if self.closed() {
            return None;
        }
        self.body.tick(terrain, PASSIVE_MOTION);
        self.age += 1;
        self.search_delay = self.search_delay.saturating_sub(1);
        let pos = self.body.position;
        let active = nearby.iter().find(|c| {
            Some(c.id) == self.target && !c.dead && norm_sq(sub(c.body.position, pos)) <= 64.
        });
        let Some(target) = active else {
            if self.search_delay == 0 {
                self.target = nearby
                    .iter()
                    .find(|c| {
                        c.can_collect
                            && !c.dead
                            && sub(c.body.position, pos).iter().all(|x| x.abs() <= 8.)
                    })
                    .map(|c| c.id);
                self.search_delay = 20;
            }
            return None;
        };
        let mut destination = target.body.position;
        destination[1] += target.eye_height / 2.;
        let diff = sub(destination, pos).map(|v| v * 0.125);
        let distance = norm_sq(diff).sqrt();
        if distance < 1. {
            let force = 0.2 * (1. - distance).powi(2);
            self.body.velocity = add(self.body.velocity, unit(diff).map(|v| v * force));
        }
        if self.body.hit_box().intersects(target.body.hit_box()) && accept(target.id, self.value) {
            self.value = 0;
            return Some(target.id);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Registry;
    #[test]
    fn drops_keep_owner_when_merged_and_partially_collected() {
        let registry = Registry::vanilla().unwrap();
        let owner = Some(Uuid::from_u128(12));
        let mut a = ItemEntity::new([0.; 3], Stack::new(&registry, "stone", 12).unwrap());
        let mut b = ItemEntity::new([0.; 3], Stack::new(&registry, "stone", 60).unwrap());
        a.owner = owner;
        a.pickup_delay = 0;
        assert_eq!(a.merge_into(&mut b), 0);
        b.owner = owner;
        assert_eq!(a.merge_into(&mut b), 4);
        assert_eq!(
            (a.stack.count(), b.stack.count(), a.pickup_delay),
            (8, 64, 10)
        );
        for _ in 0..10 {
            assert!(!a.tick(&|[_, y, _]: [i32; 3]| y < 0));
        }
        assert_eq!(
            a.try_pickup(Bounds::UNIT, |_, id| {
                assert_eq!(id, owner);
                3
            }),
            3
        );
        assert_eq!((a.stack.count(), a.owner, a.pickup_delay), (5, owner, 10));
        assert_eq!(
            a.try_hopper(|pos, _| {
                assert_eq!(pos, [0, -1, 0]);
                5
            }),
            5
        );
        assert!(a.closed());
    }
    #[test]
    fn orb_split_and_pickup_are_conservative() {
        let mut orbs = ExperienceOrb::split([0.; 3], 2502, &mut rand::rng());
        assert_eq!(
            orbs.iter().map(|o| o.value).collect::<Vec<_>>(),
            [2477, 17, 7, 1]
        );
        let orb = &mut orbs[0];
        orb.body.velocity = [0.; 3];
        let collector = Collector {
            id: 7,
            body: Body::player([0.; 3]),
            eye_height: 1.62,
            dead: false,
            can_collect: true,
        };
        let floor = |[_, y, _]: [i32; 3]| y < 0;
        for _ in 0..20 {
            orb.tick(&floor, &[collector], |_, _| panic!());
        }
        assert_eq!(orb.target, Some(7));
        assert_eq!(orb.tick(&floor, &[collector], |_, _| false), None);
        assert_eq!(
            orb.tick(&floor, &[collector], |id, amount| id == 7 && amount == 2477),
            Some(7)
        );
        assert!(orb.closed());
    }
}
