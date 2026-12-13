use super::*;
impl Server {
    pub fn explode(&mut self, dimension: i32, blast: Explosion, break_blocks: bool) {
        let Some(level) = self.worlds.get(&dimension) else {
            return;
        };
        let mut rng = rand::rng();
        let players: Vec<_> = self
            .players
            .values()
            .filter(|p| p.data.dimension == dimension && p.data.game_mode != 3)
            .filter_map(|p| {
                let body = Body::player(p.data.position);
                blast
                    .impact(&body, level)
                    .map(|impact| (p.runtime_id, impact))
            })
            .collect();
        let mut mobs = Vec::new();
        for (&id, actor) in &mut self.actors.active {
            if actor.dimension != dimension {
                continue;
            }
            let Some(impact) = blast.impact(&actor.body(), level) else {
                continue;
            };
            match &mut actor.kind {
                ActorKind::Mob(mob) => {
                    if !self.actors.policy.dormant(mob.kind) {
                        blast.push(&mut mob.body, impact, mob.kind.definition().eye_height);
                        mobs.push((id, impact));
                    }
                }
                ActorKind::Item(item) => {
                    let proof = item.stack.name().starts_with("minecraft:netherite_")
                        || item.stack.name() == "minecraft:nether_star";
                    blast.affect_item(item, impact, proof);
                }
                ActorKind::Tnt(tnt) => blast.push(&mut tnt.body, impact, 0.),
                ActorKind::Projectile(p) => blast.push(&mut p.body, impact, 0.),
                ActorKind::Orb(o) => blast.push(&mut o.body, impact, 0.),
                _ => {}
            }
        }
        let blocks = if break_blocks {
            blast.affected_blocks(&mut rng, |pos| {
                if !level.dimension.contains_y(pos[1]) {
                    return Resistance::Unbreakable;
                }
                let Some(id) = loaded_block(level, pos) else {
                    return Resistance::Unbreakable;
                };
                if id == level.registry.air() {
                    return Resistance::Air;
                }
                match level.blocks.get(id) {
                    Some(b) if b.hardness >= 0. || b.liquid => {
                        Resistance::Resistant(b.blast_resistance)
                    }
                    _ => Resistance::Unbreakable,
                }
            })
        } else {
            Vec::new()
        };
        let attack = |damage| Attack {
            damage,
            from: blast.position,
            force: 0.,
            source: DamageSource::Explosion,
            owner: None,
        };
        for (id, impact) in mobs {
            self.hit_mob(id, attack(blast.damage(impact)));
        }
        for (id, impact) in players {
            self.hit_player(id, attack(blast.player_damage(impact, Difficulty::Normal)));
            if let Some(p) = self
                .players
                .values_mut()
                .find(|p| p.runtime_id == id && !p.flying)
            {
                let mut body = Body::player(p.data.position);
                body.velocity = p.data.velocity;
                blast.push(&mut body, impact, 1.62);
                p.data.velocity = body.velocity;
                let _ = p.send(&SetActorMotion {
                    entity_runtime_id: 1,
                    velocity: body.velocity.map(|v| v as f32),
                    tick: self.tick as u64,
                });
            }
        }
        let mut drops = Vec::new();
        let Some(level) = self.worlds.get_mut(&dimension) else {
            return;
        };
        for pos in blocks {
            let Some(id) = loaded_block(level, pos) else {
                continue;
            };
            if id == level.registry.air()
                || !level
                    .blocks
                    .get(id)
                    .is_some_and(|p| p.hardness >= 0. && !p.liquid)
            {
                continue;
            }
            if level.set_block(pos, level.registry.air()).unwrap_or(false) {
                if let Some(sim) = self.simulations.get_mut(&dimension) {
                    sim.changed(level, pos);
                }
                if let Some(state) = level.registry.state(id) {
                    let centre = pos.map(|v| f64::from(v) + 0.5);
                    let kind = if state.name == "minecraft:tnt" {
                        ActorKind::Tnt(PrimedTnt::new(centre, rng.random_range(10..30), &mut rng))
                    } else if rng.random::<f64>() < 1. / blast.size
                        && let Ok(stack) = Stack::new(&level.registry, &state.name, 1)
                    {
                        ActorKind::Item(ItemEntity::new(centre, stack))
                    } else {
                        continue;
                    };
                    drops.push(Actor { dimension, kind });
                }
            }
        }
        for actor in drops {
            self.spawn_actor(actor);
        }
        for p in self.players.values().filter(|p| {
            p.data.dimension == dimension
                && p.loaded.contains(&chunk_pos(block_pos(blast.position)))
        }) {
            let _ = p.send(&LevelEvent {
                event_type: 0x4000 | packet::level_event::constants::PARTICLE_TYPE_HUGE_EXPLOSION,
                position: blast.position.map(|v| v as f32),
                event_data: 0,
            });
        }
    }
}
