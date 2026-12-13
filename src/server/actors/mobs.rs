use super::*;

impl Server {
    pub(super) fn tick_mob(&mut self, dimension: i32, id: u64, mob: &mut Mob) -> bool {
        let policy = self.actors.policy;
        let mut rng = rand::rng();
        if mob.living.dead() && mob.death_ticks == 20 {
            let looting = self
                .players
                .values()
                .find(|p| Some(p.runtime_id) == mob.last_player)
                .map_or(0, |p| {
                    p.data.inventory.held().enchantment(14).min(255) as u8
                });
            let (drops, xp) = mob.drops(&policy, looting, &mut rng);
            for drop in drops {
                if let Ok(stack) = Stack::new(self.registry(), drop.item, drop.count) {
                    self.drop_item(dimension, mob.body.position, stack);
                }
            }
            self.drop_experience(dimension, mob.body.position, xp.into());
            for child in mob
                .split_slime(&policy, &mut rng)
                .into_iter()
                .chain(mob.split_remainder())
            {
                self.spawn_actor(Actor {
                    dimension,
                    kind: ActorKind::Mob(Box::new(child)),
                });
            }
        }
        let level = &self.worlds[&dimension];
        let pos = mob.body.position;
        let eye = raised(pos, mob.kind.definition().eye_height * mob.scale());
        let mut nearest = f64::INFINITY;
        let mut targets = Vec::new();
        for p in self.players.values().filter(|p| {
            p.data.dimension == dimension && p.data.game_mode != 3 && !p.data.living.dead()
        }) {
            let dist = distance2(p.data.position, pos).sqrt();
            nearest = nearest.min(dist);
            if dist > mob.kind.definition().follow_range.max(10.)
                || mob.kind.is_monster() && p.data.game_mode == 1
            {
                continue;
            }
            let mut t = Target::player(p.runtime_id, p.data.position);
            let player_eye = raised(p.data.position, 1.62);
            t.visible = level.unobstructed(eye, player_eye);
            t.invisible = p.data.living.level(EffectKind::Invisibility) > 0;
            t.tempting = mob.kind.eats(p.data.inventory.held().name());
            if mob.kind == MobKind::Enderman {
                let direction = delta(eye, player_eye);
                let len = distance2(eye, player_eye).sqrt();
                let dot = direction
                    .into_iter()
                    .zip(facing(p))
                    .map(|(a, b)| a * b)
                    .sum::<f64>();
                t.looking_at_mob = dot > len - 0.025
                    && !p
                        .data
                        .inventory
                        .armour
                        .items()
                        .any(|s| s.name() == "minecraft:carved_pumpkin");
            }
            targets.push(t);
        }
        if mob.should_despawn(Difficulty::Normal, nearest, self.tick as u64, &policy) {
            return false;
        }
        let cell = block_pos(pos);
        let light = spawn::effective_light(level, cell);
        mob.living.submerged = level.liquid(block_pos(eye));
        let before = mob.living.health.current();
        let action = mob.tick(
            level,
            &policy,
            &targets,
            Difficulty::Normal,
            light,
            &mut rng,
        );
        if before > mob.living.health.current()
            && !matches!(action, Some(MobAction::Explode { .. }))
        {
            self.actors.event(
                &self.players,
                id,
                if mob.living.dead() {
                    ACTOR_EVENT_DEATH
                } else {
                    ACTOR_EVENT_HURT
                },
            );
        }
        if let Some(action) = action {
            match action {
                MobAction::Despawn => return false,
                MobAction::Explode {
                    power,
                    break_blocks,
                } => {
                    self.explode(
                        dimension,
                        Explosion::new(mob.body.position, power),
                        break_blocks,
                    );
                    return false;
                }
                MobAction::Melee {
                    target,
                    damage,
                    poison_ticks,
                } => {
                    let hit = Attack {
                        damage,
                        source: DamageSource::Attack,
                        owner: Some(id),
                        from: pos,
                        force: 0.45,
                    };
                    if self.hit_player(target, hit)
                        && poison_ticks > 0
                        && let Some(p) = self.players.values_mut().find(|p| p.runtime_id == target)
                    {
                        p.data.living.add_effect(Effect::new(
                            EffectKind::Poison,
                            1,
                            poison_ticks.into(),
                        ));
                    }
                }
                MobAction::LayEggs(mut count) => {
                    while count > 0 {
                        let n = count.min(16);
                        if let Ok(stack) = Stack::new(self.registry(), "egg", n as u16) {
                            self.drop_item(dimension, pos, stack);
                        }
                        count -= n;
                    }
                }
                MobAction::Arrow(target)
                | MobAction::SmallFireball(target)
                | MobAction::Fireball(target)
                | MobAction::Fangs(target) => {
                    if let Some(t) = targets.iter().find(|t| t.id == target) {
                        if matches!(action, MobAction::Fangs(_)) {
                            self.cast_fangs(dimension, id, pos, t.position);
                        } else if let Some(projectile) =
                            ranged_attack(id, eye, t.position, action, &mut rng)
                        {
                            let projectile_id = self.spawn_actor(Actor {
                                dimension,
                                kind: ActorKind::Projectile(projectile),
                            });
                            if matches!(action, MobAction::Arrow(_)) {
                                self.actors.spent_arrows.insert(projectile_id);
                            }
                        }
                    }
                }
            }
        }
        if mob.living.dead() || policy.dormant(mob.kind) {
            return true;
        }
        if mob.love_ticks > 0 {
            let mut child = None;
            for actor in self.actors.active.values_mut() {
                if actor.dimension == dimension
                    && let ActorKind::Mob(other) = &mut actor.kind
                    && !other.living.dead()
                    && distance2(other.body.position, pos) <= 9.
                {
                    child = mob.breed(other, &policy, &mut rng);
                    if child.is_some() {
                        break;
                    }
                }
            }
            if let Some((baby, xp)) = child {
                self.drop_experience(dimension, baby.body.position, xp.into());
                self.spawn_actor(Actor {
                    dimension,
                    kind: ActorKind::Mob(Box::new(baby)),
                });
            }
        }
        if policy.stacking.is_some() && self.tick % 20 == 0 {
            let merged = self.actors.active.iter().find_map(|(&other_id, actor)| {
                if other_id > id
                    && actor.dimension == dimension
                    && let ActorKind::Mob(other) = &actor.kind
                    && mob.merge(other, &policy)
                {
                    Some(other_id)
                } else {
                    None
                }
            });
            if let Some(other) = merged {
                self.actors.remove(other);
            }
        }
        true
    }
    fn cast_fangs(&mut self, dimension: i32, owner: u64, pos: [f64; 3], target: [f64; 3]) {
        let mut dir = delta(target, pos);
        let length = dir[0].hypot(dir[2]);
        if length < 0.01 {
            return;
        }
        dir[1] = 0.;
        dir = dir.map(|v| v / length);
        let yaw = (-dir[0]).atan2(dir[2]).to_degrees();
        let low = pos[1].min(target[1]).floor() as i32 - 1;
        let high = pos[1].max(target[1]).floor() as i32 + 1;
        for n in 0..16 {
            let mut point = std::array::from_fn(|i| pos[i] + dir[i] * 1.25 * f64::from(n + 1));
            let level = &self.worlds[&dimension];
            for y in (low..=high).rev() {
                let mut at = block_pos(point);
                at[1] = y;
                if level.solid(at) && !level.solid(Face::Up.side(at)) {
                    point[1] = f64::from(y + 1);
                    let body = Body::new(point, 0.5, 0.8);
                    self.spawn_actor(Actor {
                        dimension,
                        kind: ActorKind::Fang {
                            body,
                            owner,
                            warmup: n + 8,
                            yaw,
                        },
                    });
                    break;
                }
            }
        }
    }
    pub(super) fn bite(&mut self, dimension: i32, id: u64, owner: u64, body: &Body) {
        if self.actors.policy.dormant(MobKind::Evoker) {
            return;
        }
        for p in self.players.values().filter(|p| {
            p.data.dimension == dimension && p.loaded.contains(&chunk_pos(block_pos(body.position)))
        }) {
            let _ = p.send(&Animate {
                entity_runtime_id: id,
                action_type: 1,
                ..Default::default()
            });
        }
        let hit = Attack {
            source: DamageSource::Magic,
            damage: 6.,
            owner: Some(owner),
            from: body.position,
            force: 0.,
        };
        let victims = self.colliders(dimension);
        for victim in victims
            .into_iter()
            .filter(|v| v.id != owner && v.bounds.intersects(body.hit_box()))
        {
            if !self.hit_mob(victim.id, hit) {
                self.hit_player(victim.id, hit);
            }
        }
    }
}
fn ranged_attack(
    owner: u64,
    eye: [f64; 3],
    target: [f64; 3],
    action: MobAction,
    rng: &mut impl Rng,
) -> Option<Projectile> {
    let (kind, offset, speed) = match action {
        MobAction::Arrow(_) => (ProjectileKind::Arrow, 0., 1.6),
        MobAction::SmallFireball(_) => (ProjectileKind::SmallFireball, 0.5, 1.),
        MobAction::Fireball(_) => (ProjectileKind::Fireball, 2.5, 0.9),
        _ => return None,
    };
    let mut start = eye;
    let arrow = kind == ProjectileKind::Arrow;
    if arrow {
        start[1] -= 0.1;
    }
    let mut direction = delta(raised(target, if arrow { 0.6 } else { 0.9 }), start);
    if arrow {
        direction[1] += direction[0].hypot(direction[2]) * 0.2;
    }
    let length = direction.into_iter().map(|v| v * v).sum::<f64>().sqrt();
    if length < 0.001 {
        return None;
    }
    direction = direction.map(|v| v / length);
    if arrow {
        for v in &mut direction {
            let normal = (-2. * (1. - rng.random::<f64>()).ln()).sqrt()
                * (std::f64::consts::TAU * rng.random::<f64>()).cos();
            *v += normal * 0.045;
        }
    }
    let position = std::array::from_fn(|i| start[i] + offset * direction[i]);
    let mut projectile = Projectile::new(kind, position, direction.map(|v| v * speed), Some(owner));
    if arrow {
        projectile.base_damage = 2.22;
    }
    Some(projectile)
}
