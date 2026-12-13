use super::*;
mod combat;
mod explosion;
mod interaction;
mod mobs;
mod pickup;
mod projectile;
mod spawn;
mod storage;
mod terrain;
mod view;
pub use crate::entity::{Actor, ActorKind};
use crate::entity::{AreaEffectCloud, CloudTarget, Impact, potion_effects};
use crate::{
    entity::{
        ActorSnapshot, Body, Collector, Collider, Collision, DamageSource, Difficulty, Effect,
        EffectKind, ExperienceOrb, Explosion, ItemEntity, Knockback, Mob, MobAction, MobKind,
        MobPolicy, PrimedTnt, Projectile, ProjectileKind, Resistance, SpawnRoute, Target, Terrain,
        mob::{NaturalSpawner, SpawnSite},
    },
    item::Stack,
    world::{Face, LightRegion, block_pos, chunk_pos, direction_vector},
};
use pickup::collect;
use rand::Rng;
use rustytunnel::protocol::constants::*;
use std::collections::BTreeMap;
use terrain::{block_name, loaded_block};

#[derive(Default)]
pub struct Actors {
    persistence: storage::Persistence,
    pub policy: MobPolicy,
    pub natural_spawner: Option<NaturalSpawner>,
    active: BTreeMap<u64, Actor>,
    views: HashMap<Uuid, HashMap<u64, Arc<ActorSnapshot>>>,
    cooldowns: HashMap<u64, i64>,
    experience_cooldowns: HashMap<u64, i64>,
    drawing: HashMap<u64, (i64, i32)>,
    spent_arrows: HashSet<u64>,
    falling: HashMap<u64, f64>,
}

impl Actors {
    pub(super) fn forget_viewer(&mut self, id: Uuid) {
        self.views.remove(&id);
    }
    pub fn get(&self, id: u64) -> Option<&Actor> {
        self.active.get(&id)
    }
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Actor> {
        self.active.get_mut(&id)
    }
    pub fn iter(&self) -> impl Iterator<Item = (u64, &Actor)> {
        self.active.iter().map(|(&id, a)| (id, a))
    }
    pub fn remove(&mut self, id: u64) -> Option<Actor> {
        self.spent_arrows.remove(&id);
        self.active.remove(&id)
    }
    pub fn len(&self) -> usize {
        self.active.len()
    }
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    delta(a, b).into_iter().map(|v| v * v).sum()
}
fn raised(mut p: [f64; 3], height: f64) -> [f64; 3] {
    p[1] += height;
    p
}
fn middle([x, y, z]: BlockPos) -> [f64; 3] {
    [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
}
fn facing(p: &Player) -> [f64; 3] {
    direction_vector(p.data.yaw.into(), p.data.pitch.into())
}
fn sees(p: &Player, actor: &Actor) -> bool {
    p.data.dimension == actor.dimension
        && p.loaded
            .contains(&chunk_pos(block_pos(actor.body().position)))
}
fn consume_held(p: &mut Player) -> Result<()> {
    if p.data.game_mode != 1 {
        p.data.inventory.take_held(1)?;
        p.sync_inventory()?;
    }
    Ok(())
}

impl Server {
    pub fn spawn_actor(&mut self, actor: Actor) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.actors.active.insert(id, actor);
        id
    }
    pub fn spawn_mob(
        &mut self,
        dimension: i32,
        kind: MobKind,
        position: [f64; 3],
        route: SpawnRoute,
    ) -> Option<u64> {
        let level = self.worlds.get(&dimension)?;
        if !position
            .iter()
            .all(|v| v.is_finite() && v.abs() < 30_000_000.)
            || !level.dimension.contains_y(position[1].floor() as i32)
        {
            return None;
        }
        let mob = Mob::spawn(kind, position, route, &self.actors.policy, &mut rand::rng())?;
        Some(self.spawn_actor(Actor {
            dimension,
            kind: ActorKind::Mob(Box::new(mob)),
        }))
    }
    pub fn drop_item(&mut self, dimension: i32, position: [f64; 3], stack: Stack) -> u64 {
        self.spawn_actor(Actor {
            dimension,
            kind: ActorKind::Item(ItemEntity::new(position, stack)),
        })
    }
    pub fn drop_experience(&mut self, dimension: i32, position: [f64; 3], amount: u32) {
        for orb in ExperienceOrb::split(position, amount, &mut rand::rng()) {
            self.spawn_actor(Actor {
                dimension,
                kind: ActorKind::Orb(orb),
            });
        }
    }
    pub fn prime_tnt(&mut self, dimension: i32, position: [f64; 3], fuse: u32) -> u64 {
        self.spawn_actor(Actor {
            dimension,
            kind: ActorKind::Tnt(PrimedTnt::new(position, fuse, &mut rand::rng())),
        })
    }
}
#[derive(Clone, Copy)]
struct Attack {
    damage: f64,
    source: DamageSource,
    owner: Option<u64>,
    from: [f64; 3],
    force: f64,
}

impl Server {
    pub(super) fn tick_actors(&mut self) {
        self.actors.falling.retain(|id, _| {
            self.players
                .values()
                .any(|p| p.runtime_id == *id && !p.data.living.dead())
        });
        self.load_actors();
        self.collect_drops();
        self.natural_spawns();
        let ids: Vec<_> = self.actors.active.keys().copied().collect();
        for id in ids {
            let Some(mut actor) = self.actors.active.remove(&id) else {
                continue;
            };
            let dimension = actor.dimension;
            let Some(level) = self.worlds.get(&dimension) else {
                continue;
            };
            let position = actor.body().position;
            let invalid = !position.into_iter().all(f64::is_finite)
                || position[1] < f64::from(level.dimension.min_y()) - 64.;
            if invalid {
                self.actors.spent_arrows.remove(&id);
                continue;
            }
            if !self.players.values().any(|p| sees(p, &actor)) {
                self.actors.active.insert(id, actor);
                continue;
            }
            let alive = match &mut actor.kind {
                ActorKind::Mob(mob) => self.tick_mob(dimension, id, mob),
                ActorKind::Item(item) => {
                    self.tick_item(dimension, id, item);
                    !item.closed()
                }
                ActorKind::Orb(orb) => {
                    self.tick_orb(dimension, id, orb);
                    !orb.closed()
                }
                ActorKind::Projectile(projectile) => {
                    self.tick_projectile(dimension, id, projectile);
                    !projectile.closed
                }
                ActorKind::Tnt(tnt) => {
                    if let Some(explosion) = tnt.tick(level) {
                        self.explode(dimension, explosion, true);
                    }
                    !tnt.exploded
                }
                ActorKind::Cloud(cloud) => {
                    self.tick_cloud(dimension, cloud);
                    !cloud.closed
                }
                ActorKind::Fang {
                    body,
                    owner,
                    warmup,
                    ..
                } => {
                    *warmup = warmup.saturating_sub(1);
                    if *warmup == 0 {
                        self.bite(dimension, id, *owner, body);
                    }
                    *warmup > -22
                }
            };
            if alive {
                self.actors.active.insert(id, actor);
            } else {
                self.actors.spent_arrows.remove(&id);
            }
        }
        self.actors.cooldowns.retain(|_, tick| *tick > self.tick);
        self.actors
            .experience_cooldowns
            .retain(|_, tick| *tick > self.tick);
        self.actors.drawing.retain(|runtime, _| {
            self.players.values().any(|p| {
                p.runtime_id == *runtime && p.data.inventory.held().name() == "minecraft:bow"
            })
        });
        let shield = self
            .registry()
            .item_id("minecraft:shield")
            .unwrap_or_default();
        self.actors.sync(&self.players, self.tick as u64, shield);
    }
}
#[cfg(test)]
mod tests;
