use super::{Body, Bounds, Effect, EffectKind, Living, movement::sub};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub struct CloudTarget<'a> {
    pub id: u64,
    pub body: &'a Body,
    pub living: &'a mut Living,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AreaEffectCloud {
    pub position: [f64; 3],
    pub effects: Vec<Effect>,
    pub radius: f64,
    pub radius_per_tick: f64,
    pub radius_on_use: f64,
    pub duration: i32,
    pub duration_on_use: i32,
    pub reapplication_delay: u32,
    pub closed: bool,
    pub age: u32,
    pocketmine: bool,
    last_tick: Option<u64>,
    cooldowns: HashMap<u64, u32>,
}
fn instant(effect: &Effect) -> bool {
    matches!(
        effect.kind,
        EffectKind::InstantHealth | EffectKind::InstantDamage
    )
}

impl AreaEffectCloud {
    pub fn new(position: [f64; 3], effects: Vec<Effect>) -> Self {
        let reapplication_delay = if effects.iter().any(instant) { 0 } else { 40 };
        Self {
            position,
            effects,
            radius: 3.,
            radius_per_tick: -0.005,
            radius_on_use: -0.5,
            duration: 600,
            duration_on_use: 0,
            reapplication_delay,
            closed: false,
            age: 0,
            pocketmine: false,
            last_tick: None,
            cooldowns: HashMap::new(),
        }
    }
    pub fn pocketmine(position: [f64; 3], effects: Vec<Effect>) -> Self {
        Self {
            pocketmine: true,
            reapplication_delay: 40,
            ..Self::new(position.map(|v| v.floor() + 0.5), effects)
        }
    }
    pub fn bounds(&self) -> Bounds {
        Bounds::from_size(self.radius * 2., 0.5).translated(self.position)
    }
    pub fn tick(&mut self, tick: u64, targets: &mut [CloudTarget<'_>]) -> usize {
        if self.closed || self.last_tick == Some(tick) {
            return 0;
        }
        let elapsed = if self.pocketmine {
            self.last_tick.map_or(1, |prev| {
                tick.saturating_sub(prev).clamp(1, u64::from(u32::MAX)) as u32
            })
        } else {
            1
        };
        self.last_tick = Some(tick);
        self.age = self.age.saturating_add(elapsed);
        if !self.pocketmine && self.age < 10 {
            return 0;
        }
        self.radius += self.radius_per_tick * f64::from(elapsed);
        if self.radius < 0.5
            || ((!self.pocketmine || self.age.is_multiple_of(10))
                && i64::from(self.age) > i64::from(self.duration))
        {
            self.closed = true;
            return 0;
        }
        if !self.age.is_multiple_of(10) {
            return 0;
        }
        self.cooldowns.retain(|_, until| *until > self.age);
        let area = self.bounds();
        let initial_radius = self.radius;
        let mut affected = 0;
        for target in targets {
            if target.living.dead()
                || self.cooldowns.contains_key(&target.id)
                || !target.body.hit_box().intersects(area)
            {
                continue;
            }
            let delta = sub(target.body.position, self.position);
            let radius = if self.pocketmine {
                initial_radius
            } else {
                self.radius
            };
            if delta[0].hypot(delta[2]) > radius {
                continue;
            }
            for &effect in &self.effects {
                let mut applied = effect;
                if instant(&effect) {
                    if self.pocketmine {
                        applied.potency = 0.5;
                    }
                } else {
                    applied.remaining = effect.remaining.map(|n| {
                        if self.pocketmine {
                            n.saturating_add(2) / 4
                        } else {
                            n / 4
                        }
                    });
                }
                target.living.add_effect(applied);
            }
            if self.reapplication_delay > 0 {
                self.cooldowns
                    .insert(target.id, self.age.saturating_add(self.reapplication_delay));
            }
            affected += 1;
            self.radius += self.radius_on_use;
            self.duration = self.duration.saturating_add(self.duration_on_use);
            let minimum_radius = if self.pocketmine { 0. } else { 0.5 };
            if self.radius <= minimum_radius || self.duration <= 0 {
                self.closed = true;
                break;
            }
        }
        affected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lingering_potions_reduce_duration_and_wait_between_applications() {
        let mut cloud = AreaEffectCloud::new([0.; 3], vec![Effect::new(EffectKind::Speed, 1, 400)]);
        let body = Body::player([0.; 3]);
        let mut living = Living::default();
        let mut targets = [CloudTarget {
            id: 1,
            body: &body,
            living: &mut living,
        }];
        for tick in 1..=50 {
            assert_eq!(
                cloud.tick(tick, &mut targets),
                usize::from(matches!(tick, 10 | 50))
            );
        }
        assert_eq!(
            living.effect(EffectKind::Speed).unwrap().remaining,
            Some(100)
        );
        assert!((cloud.radius - 1.795).abs() < 1e-8);
    }
    #[test]
    fn pocketmine_cloud_catches_up_skipped_ticks_and_ignores_duplicate_ticks() {
        let mut cloud = AreaEffectCloud::pocketmine(
            [-0.5, 0.2, 1.2],
            vec![Effect::new(EffectKind::InstantDamage, 1, 0)],
        );
        assert_eq!(cloud.position, [-0.5, 0.5, 1.5]);
        let body = Body::player(cloud.position);
        let mut living = Living::default();
        let mut targets = [CloudTarget {
            id: 12,
            body: &body,
            living: &mut living,
        }];
        assert_eq!(cloud.tick(15, &mut targets), 0);
        assert_eq!(cloud.tick(24, &mut targets), 1);
        assert_eq!(cloud.tick(24, &mut targets), 0);
        assert_eq!(cloud.age, 10);
        assert_eq!(living.health.current(), 17.);
    }
}
