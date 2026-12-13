use super::*;
impl Server {
    pub(in crate::server) fn actor_packet(
        &mut self,
        uuid: Uuid,
        packet: &mut AnyPacket,
    ) -> Result<bool> {
        let Some(player) = self.players.get(&uuid) else {
            return Ok(false);
        };
        if player.data.living.dead() || player.data.game_mode == 3 {
            return Ok(false);
        }
        match packet {
            AnyPacket::InventoryTransaction(t) => match &t.transaction_data {
                InventoryTransactionData::UseItemOnEntityTransactionData(action) => {
                    self.actor_interaction(uuid, action)
                }
                InventoryTransactionData::UseItemTransactionData(action) => {
                    self.actor_use(uuid, action)
                }
                InventoryTransactionData::ReleaseItemTransactionData(action)
                    if action.action_type == RELEASE_ITEM_ACTION_RELEASE =>
                {
                    self.release_bow(uuid)
                }
                _ => Ok(false),
            },
            AnyPacket::PlayerAuthInput(input)
                if player.last_input.is_none_or(|t| t < input.tick) =>
            {
                self.actor_movement(uuid, input);
                if let Some(action) = &input.item_interaction_data
                    && self.actor_use(uuid, action)?
                {
                    input.item_interaction_data = None;
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    pub(super) fn actor_use(
        &mut self,
        uuid: Uuid,
        action: &UseItemTransactionData,
    ) -> Result<bool> {
        let p = &self.players[&uuid];
        let held = p.data.inventory.held();
        if held.is_empty() || i32::from(p.data.inventory.held_slot) != action.hot_bar_slot {
            return Ok(false);
        }
        let dimension = p.data.dimension;
        let runtime = p.runtime_id;
        if action.action_type == USE_ITEM_ACTION_CLICK_BLOCK as u32 {
            let Some(&kind) = MobKind::ALL
                .iter()
                .find(|kind| kind.spawn_egg() == held.name())
            else {
                return Ok(false);
            };
            let Some(face) = Face::ALL.get(action.block_face as usize) else {
                return Ok(true);
            };
            let cell = face.side(action.block_position);
            let position = middle(cell);
            if distance2(position, p.data.position) > 49.
                || !p.loaded.contains(&chunk_pos(cell))
                || self.worlds[&dimension].solid(cell)
            {
                return Ok(true);
            }
            if self
                .spawn_mob(dimension, kind, position, SpawnRoute::SpawnEgg)
                .is_some()
            {
                consume_held(self.players.get_mut(&uuid).unwrap())?;
            }
            return Ok(true);
        }
        if action.action_type != USE_ITEM_ACTION_CLICK_AIR as u32 {
            return Ok(false);
        }
        let kind = match held.name() {
            "minecraft:bow" => {
                self.actors
                    .drawing
                    .entry(runtime)
                    .or_insert((self.tick, held.id()));
                return Ok(true);
            }
            "minecraft:egg" => ProjectileKind::Egg,
            "minecraft:snowball" => ProjectileKind::Snowball,
            "minecraft:ender_pearl" => ProjectileKind::EnderPearl,
            "minecraft:experience_bottle" => ProjectileKind::BottleOfEnchanting,
            "minecraft:splash_potion" => ProjectileKind::SplashPotion,
            "minecraft:lingering_potion" => ProjectileKind::LingeringPotion,
            _ => return Ok(false),
        };
        if self
            .actors
            .cooldowns
            .get(&runtime)
            .is_some_and(|tick| self.tick < *tick)
        {
            return Ok(true);
        }
        let velocity = if matches!(
            kind,
            ProjectileKind::BottleOfEnchanting
                | ProjectileKind::SplashPotion
                | ProjectileKind::LingeringPotion
        ) {
            let pitch = f64::from(p.data.pitch).clamp(-89.9, 89.9);
            let offset = (89.9 * 89.9 - pitch * pitch).max(0.).sqrt() * (26.5 / 89.9);
            direction_vector(p.data.yaw.into(), (pitch - offset).clamp(-89.9, 89.9)).map(|v| {
                v * if kind == ProjectileKind::BottleOfEnchanting {
                    0.6
                } else {
                    0.5
                }
            })
        } else {
            facing(p).map(|v| v * 1.5)
        };
        let mut projectile =
            Projectile::new(kind, raised(p.data.position, 1.62), velocity, Some(runtime));
        projectile.potion_id = held.metadata() as u8;
        consume_held(self.players.get_mut(&uuid).unwrap())?;
        self.actors.cooldowns.insert(
            runtime,
            self.tick
                + if kind == ProjectileKind::EnderPearl {
                    20
                } else {
                    1
                },
        );
        self.spawn_actor(Actor {
            dimension,
            kind: ActorKind::Projectile(projectile),
        });
        Ok(true)
    }

    pub(super) fn release_bow(&mut self, uuid: Uuid) -> Result<bool> {
        let p = self.players.get_mut(&uuid).unwrap();
        let Some((start, held_id)) = self.actors.drawing.remove(&p.runtime_id) else {
            return Ok(false);
        };
        let held = p.data.inventory.held();
        if held.name() != "minecraft:bow" || held.id() != held_id || self.tick - start < 3 {
            return Ok(true);
        }
        let pull = (self.tick - start) as f64 / 20.;
        let force = ((pull * pull + 2. * pull) / 3.).min(1.);
        if force < 0.1 {
            return Ok(true);
        }
        let dimension = p.data.dimension;
        let consume = p.data.game_mode != 1 && held.enchantment(22) == 0;
        let power = held.enchantment(19);
        let mut arrow = Projectile::new(
            ProjectileKind::Arrow,
            raised(p.data.position, 1.62),
            facing(p).map(|v| v * force * 5.),
            Some(p.runtime_id),
        );
        arrow.critical = force >= 1.;
        if power > 0 {
            arrow.base_damage += 0.5 * (1. + f64::from(power));
        }
        if p.data.game_mode != 1 {
            let mut bow = held.clone();
            let arrow_slot = |s: &Stack| s.name() == "minecraft:arrow";
            let inv = &mut p.data.inventory;
            let arrows = if inv.offhand.contains_where(1, arrow_slot) {
                &mut inv.offhand
            } else {
                &mut inv.main
            };
            if !arrows.contains_where(1, arrow_slot)
                || consume && arrows.remove_where(1, arrow_slot) == 0
            {
                return Ok(true);
            }
            bow.apply_damage(1);
            inv.main.set_item(usize::from(inv.held_slot), bow)?;
            p.sync_inventory()?;
        }
        let id = self.spawn_actor(Actor {
            dimension,
            kind: ActorKind::Projectile(arrow),
        });
        if !consume {
            self.actors.spent_arrows.insert(id);
        }
        Ok(true)
    }

    fn actor_interaction(
        &mut self,
        uuid: Uuid,
        action: &UseItemOnEntityTransactionData,
    ) -> Result<bool> {
        let id = action.target_entity_runtime_id;
        let p = &self.players[&uuid];
        if i32::from(p.data.inventory.held_slot) != action.hot_bar_slot {
            return Ok(true);
        }
        let dimension = p.data.dimension;
        let (target, eye, mob_kind) = if let Some(actor) = self.actors.get(id) {
            if !sees(p, actor) {
                return Ok(true);
            }
            let ActorKind::Mob(mob) = &actor.kind else {
                return Ok(true);
            };
            if mob.living.dead() || self.actors.policy.dormant(mob.kind) {
                return Ok(true);
            }
            (
                mob.body.position,
                mob.kind.definition().eye_height * mob.scale(),
                Some(mob.kind),
            )
        } else if let Some(other) = self.players.values().find(|other| {
            other.runtime_id == id
                && id != p.runtime_id
                && other.data.dimension == dimension
                && !other.data.living.dead()
                && matches!(other.data.game_mode, 0 | 2)
        }) {
            (other.data.position, 1.62, None)
        } else {
            return Ok(false);
        };
        let pos = p.data.position;
        let origin = raised(pos, 1.62);
        let reach = if p.data.game_mode == 1 { 14. } else { 8. };
        if distance2(origin, target) > reach * reach
            || !p.loaded.contains(&chunk_pos(block_pos(target)))
            || !self.worlds[&dimension].unobstructed(origin, raised(target, eye))
        {
            return Ok(true);
        }
        let held = p.data.inventory.held();
        match action.action_type {
            USE_ITEM_ON_ENTITY_ACTION_ATTACK => {
                let critical = self
                    .actors
                    .falling
                    .get(&p.runtime_id)
                    .is_some_and(|&fall| fall > 0.)
                    && !p.data.living.sprinting
                    && !p.flying
                    && p.data.living.level(EffectKind::Blindness) == 0
                    && p.data.living.level(EffectKind::SlowFalling) == 0;
                let mut damage = p.data.living.attack_damage(
                    held.attack_damage(),
                    held.enchantment(9).min(255) as u8,
                    false,
                );
                damage += 2.5
                    * f64::from(match mob_kind {
                        Some(MobKind::Zombie | MobKind::Skeleton) => held.enchantment(10),
                        Some(MobKind::Spider | MobKind::CaveSpider) => held.enchantment(11),
                        _ => 0,
                    });
                if critical {
                    damage *= 1.5;
                }
                let fire = u32::from(held.enchantment(13)) * 80;
                let force = 0.45 + f64::from(held.enchantment(12)) * 0.5;
                let hit = Attack {
                    damage,
                    owner: Some(p.runtime_id),
                    from: pos,
                    source: DamageSource::Attack,
                    force,
                };
                let accepted = if mob_kind.is_some() {
                    self.hit_mob(id, hit)
                } else {
                    self.hit_player(id, hit)
                };
                if accepted {
                    if fire > 0 {
                        self.ignite(id, fire);
                    }
                    let p = self.players.get_mut(&uuid).unwrap();
                    if p.data.game_mode != 1 {
                        p.data.living.hunger.exhaust(0.1);
                        let inv = &mut p.data.inventory;
                        let mut held = inv.held().clone();
                        if held.tool().is_some() {
                            held.apply_damage(if held.name().ends_with("_sword") {
                                1
                            } else {
                                2
                            });
                            inv.main.set_item(inv.held_slot.into(), held)?;
                            p.sync_inventory()?;
                        }
                    }
                }
            }
            USE_ITEM_ON_ENTITY_ACTION_INTERACT => {
                if let Some(Actor {
                    kind: ActorKind::Mob(mob),
                    ..
                }) = self.actors.active.get_mut(&id)
                    && let Some(remainder) = mob.feed(held.name(), &self.actors.policy)
                {
                    consume_held(self.players.get_mut(&uuid).unwrap())?;
                    self.actors
                        .event(&self.players, id, ACTOR_EVENT_LOVE_HEARTS);
                    for mob in remainder {
                        self.spawn_actor(Actor {
                            dimension,
                            kind: ActorKind::Mob(Box::new(mob)),
                        });
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    fn actor_movement(&mut self, uuid: Uuid, input: &PlayerAuthInput) {
        let p = self.players.get_mut(&uuid).unwrap();
        let next = raised(input.position.map(f64::from), -1.62);
        let position = p.data.position;
        if !next.iter().all(|v| v.is_finite()) || distance2(next, position) > 1024. {
            return;
        }
        let Some(level) = self.worlds.get(&p.data.dimension) else {
            return;
        };
        let runtime = p.runtime_id;
        p.data.velocity = delta(next, position);
        if !matches!(p.data.game_mode, 0 | 2)
            || p.flying
            || !p.loaded.contains(&chunk_pos(block_pos(next)))
        {
            self.actors.falling.remove(&runtime);
            return;
        }
        let eye = block_pos(raised(next, 1.62));
        let cell = block_pos(next);
        let living = &mut p.data.living;
        living.submerged = level.liquid(eye);
        living.suffocating = level.solid(eye);
        let movement = p.data.velocity;
        let distance = movement[0].hypot(movement[2]);
        if living.sprinting {
            living.hunger.exhaust(distance * 0.1);
        }
        if level.liquid(cell)
            || living.level(EffectKind::SlowFalling) > 0
            || matches!(block_name(level, cell), Some("ladder" | "vine"))
        {
            self.actors.falling.remove(&runtime);
            return;
        }
        let mut body = Body::player(next);
        body.fall_distance = self.actors.falling.get(&runtime).copied().unwrap_or(0.);
        body.on_ground = [-0.29, 0.29].into_iter().any(|dx| {
            [-0.29, 0.29]
                .into_iter()
                .any(|dz| level.solid(block_pos([next[0] + dx, next[1] - 0.025, next[2] + dz])))
        });
        let damage = body.update_fall(movement[1], living.level(EffectKind::JumpBoost));
        self.actors.falling.insert(runtime, body.fall_distance);
        if damage > 0. {
            self.hit_player(
                runtime,
                Attack {
                    damage,
                    owner: None,
                    from: next,
                    force: 0.,
                    source: DamageSource::Fall,
                },
            );
        }
    }
}
