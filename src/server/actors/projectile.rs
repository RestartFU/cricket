use super::*;

impl Server {
    pub(super) fn colliders(&self, dimension: i32) -> Vec<Collider> {
        let players = self
            .players
            .values()
            .filter(|p| {
                p.data.dimension == dimension
                    && matches!(p.data.game_mode, 0 | 2)
                    && !p.data.living.dead()
            })
            .map(|p| Collider {
                id: p.runtime_id,
                bounds: Body::player(p.data.position).hit_box(),
                shield_blocks: false,
            });
        let mobs = self.actors.iter().filter_map(|(id, a)| {
            if a.dimension == dimension
                && let ActorKind::Mob(m) = &a.kind
                && !m.living.dead()
                && !self.actors.policy.dormant(m.kind)
            {
                Some(Collider {
                    id,
                    bounds: m.body.hit_box(),
                    shield_blocks: false,
                })
            } else {
                None
            }
        });
        players.chain(mobs).collect()
    }
    pub(super) fn tick_projectile(&mut self, dimension: i32, id: u64, projectile: &mut Projectile) {
        use ProjectileKind::*;
        let targets = if projectile.attached().is_some() {
            Vec::new()
        } else {
            self.colliders(dimension)
        };
        if projectile.can_pick_up() && !self.actors.spent_arrows.contains(&id) {
            let mut taker = None;
            let mut bounds = projectile.body.hit_box().grow(1.);
            bounds.min[1] += 0.5;
            bounds.max[1] -= 0.5;
            for p in self.players.values_mut().filter(|p| {
                p.data.dimension == dimension && p.data.game_mode != 3 && !p.data.living.dead()
            }) {
                if bounds.intersects(Body::player(p.data.position).hit_box())
                    && let Ok(arrow) = Stack::new(&self.resources.registry, "arrow", 1)
                    && collect(p, &arrow) > 0
                {
                    let _ = p.sync_inventory();
                    taker = Some(p.runtime_id);
                    break;
                }
            }
            if let Some(runtime) = taker {
                self.actors.picked_up(&self.players, id, runtime);
                projectile.closed = true;
                return;
            }
        }
        let Some(impact) = projectile.tick(&self.worlds[&dimension], &targets, &mut rand::rng())
        else {
            return;
        };
        let fire = matches!(projectile.kind, SmallFireball | Fireball);
        let direct = match projectile.kind {
            SmallFireball => Some(5.),
            Fireball => Some(6.),
            _ => impact.damage,
        };
        if let Collision::Entity(target) = impact.collision
            && let Some(damage) = direct
            && !impact.reflected
        {
            let hit = Attack {
                damage,
                source: if fire {
                    DamageSource::Fire
                } else {
                    DamageSource::Projectile
                },
                owner: projectile.owner,
                from: delta(impact.position, impact.velocity),
                force: if fire { 0. } else { 0.45 },
            };
            let vulnerable = self.hit_mob(target, hit) || self.hit_player(target, hit);
            if vulnerable && projectile.kind == SmallFireball {
                if let Some(p) = self.players.values_mut().find(|p| p.runtime_id == target) {
                    p.data.living.on_fire_ticks = 100;
                }
                if let Some(Actor {
                    kind: ActorKind::Mob(m),
                    ..
                }) = self.actors.get_mut(target)
                {
                    m.living.on_fire_ticks = 100;
                }
            }
        }
        match projectile.kind {
            Egg => {
                for _ in 0..impact.chicks {
                    if let Some(id) = self.spawn_mob(
                        dimension,
                        MobKind::Chicken,
                        impact.position,
                        SpawnRoute::Breeding,
                    ) && let Some(Actor {
                        kind: ActorKind::Mob(m),
                        ..
                    }) = self.actors.get_mut(id)
                    {
                        m.set_baby(true);
                    }
                }
            }
            EnderPearl => {
                if let Some(p) = self.players.values_mut().find(|p| {
                    Some(p.runtime_id) == projectile.owner
                        && p.data.dimension == dimension
                        && !p.data.living.dead()
                }) {
                    let mut body = Body::player(p.data.position);
                    if p.data.game_mode == 1 && !projectile.travelled {
                        let _ = p.teleport(impact.position);
                    } else if p.data.game_mode != 3
                        && projectile.teleport_owner(
                            &impact,
                            p.runtime_id,
                            &mut body,
                            &mut p.data.living,
                        )
                    {
                        let _ = p.teleport(body.position);
                        let _ = p.send(&p.attributes());
                    }
                }
            }
            BottleOfEnchanting => {
                self.drop_experience(dimension, impact.position, impact.experience.into())
            }
            Fireball => self.explode(
                dimension,
                Explosion::new(impact.position, 1.),
                !self.actors.policy.disable_griefing,
            ),
            SplashPotion | LingeringPotion => self.splash(dimension, projectile, &impact),
            _ => {}
        }
    }
    fn splash(&mut self, dimension: i32, projectile: &Projectile, impact: &Impact) {
        let lingering = projectile.kind == ProjectileKind::LingeringPotion;
        let duration = if lingering { 0.25 } else { 1. };
        let effects = potion_effects(projectile.potion_id);
        let apply = |id, body: &Body, living: &mut crate::entity::Living| {
            for &effect in &effects {
                if let Some(scaled) = impact.splash_effect(id, body, effect, duration) {
                    living.add_effect(scaled);
                }
            }
        };
        for p in self.players.values_mut().filter(|p| {
            p.data.dimension == dimension
                && p.data.game_mode != 3
                && distance2(p.data.position, impact.position) <= 16.
        }) {
            apply(
                p.runtime_id,
                &Body::player(p.data.position),
                &mut p.data.living,
            );
            let _ = p.send(&p.attributes());
        }
        for (&id, actor) in &mut self.actors.active {
            if actor.dimension == dimension
                && let ActorKind::Mob(m) = &mut actor.kind
            {
                apply(id, &m.body, &mut m.living);
            }
        }
        if lingering {
            self.spawn_actor(Actor {
                dimension,
                kind: ActorKind::Cloud(AreaEffectCloud::new(impact.position, effects)),
            });
        }
    }
    pub(super) fn tick_cloud(&mut self, dimension: i32, cloud: &mut AreaEffectCloud) {
        let bounds = cloud.bounds();
        let mut players: Vec<_> = self
            .players
            .values_mut()
            .filter(|p| {
                p.data.dimension == dimension
                    && p.data.game_mode != 3
                    && Body::player(p.data.position).hit_box().intersects(bounds)
            })
            .map(|p| (Body::player(p.data.position), p))
            .collect();
        let mut targets: Vec<_> = players
            .iter_mut()
            .map(|(body, p)| CloudTarget {
                id: p.runtime_id,
                body,
                living: &mut p.data.living,
            })
            .collect();
        for (&id, actor) in &mut self.actors.active {
            if actor.dimension == dimension
                && let ActorKind::Mob(m) = &mut actor.kind
                && bounds.intersects(m.body.hit_box())
            {
                targets.push(CloudTarget {
                    id,
                    body: &m.body,
                    living: &mut m.living,
                });
            }
        }
        if cloud.tick(self.tick as u64, &mut targets) > 0 {
            for (_, p) in players {
                let _ = p.send(&p.attributes());
            }
        }
    }
}
