use super::*;
impl Server {
    pub(super) fn collect_drops(&mut self) {
        let mut drops = Vec::new();
        for (&uuid, p) in &mut self.players {
            let dimension = p.data.dimension;
            for stack in p.data.inventory.take_drops() {
                let mut item = ItemEntity::new(raised(p.data.position, 1.4), stack);
                item.pickup_delay = 40;
                item.body.velocity = facing(p).map(|v| v * 0.4);
                item.owner = Some(uuid);
                drops.push(Actor {
                    dimension,
                    kind: ActorKind::Item(item),
                });
            }
            for (cell, amount) in std::mem::take(&mut p.mined_xp) {
                for orb in
                    ExperienceOrb::split(cell.map(|v| f64::from(v) + 0.5), amount, &mut rand::rng())
                {
                    drops.push(Actor {
                        dimension,
                        kind: ActorKind::Orb(orb),
                    });
                }
            }
            for (cell, stack) in std::mem::take(&mut p.mined_drops) {
                drops.push(Actor {
                    dimension,
                    kind: ActorKind::Item(ItemEntity::new(cell.map(|v| f64::from(v) + 0.5), stack)),
                });
            }
        }
        for drop in drops {
            self.spawn_actor(drop);
        }
    }

    pub(super) fn tick_item(&mut self, dimension: i32, id: u64, item: &mut ItemEntity) {
        if !item.tick(&self.worlds[&dimension]) {
            return;
        }
        let mut picked = None;
        let mut refused = false;
        for p in self.players.values_mut().filter(|p| {
            p.data.dimension == dimension && p.data.game_mode != 3 && !p.data.living.dead()
        }) {
            let bounds = Body::player(p.data.position).hit_box();
            if !bounds.intersects(item.pickup_box()) {
                continue;
            }
            let count = item.try_pickup(bounds, |stack, _| collect(p, stack));
            if count > 0 {
                let _ = p.sync_inventory();
                picked = Some(p.runtime_id);
                break;
            }
            refused = true;
        }
        if let Some(taker) = picked {
            self.actors.picked_up(&self.players, id, taker);
        } else if !refused {
            for other in self.actors.active.values_mut() {
                if other.dimension == dimension
                    && let ActorKind::Item(other) = &mut other.kind
                    && item.merge_into(other) > 0
                {
                    break;
                }
            }
        }
    }
    pub(super) fn tick_orb(&mut self, dimension: i32, id: u64, orb: &mut ExperienceOrb) {
        let nearby: Vec<_> = self
            .players
            .values()
            .filter(|p| p.data.dimension == dimension)
            .map(|p| Collector {
                id: p.runtime_id,
                body: Body::player(p.data.position),
                eye_height: 1.62,
                dead: p.data.living.dead(),
                can_collect: p.data.game_mode != 3,
            })
            .collect();
        let taker = orb.tick(&self.worlds[&dimension], &nearby, |runtime, amount| {
            if self
                .actors
                .experience_cooldowns
                .get(&runtime)
                .is_some_and(|tick| *tick > self.tick)
            {
                return false;
            }
            let Some(p) = self
                .players
                .values_mut()
                .find(|p| p.runtime_id == runtime && p.data.game_mode != 3)
            else {
                return false;
            };
            p.data.living.experience.add(amount.into());
            self.actors
                .experience_cooldowns
                .insert(runtime, self.tick + 2);
            let _ = p.send(&p.attributes());
            let _ = p.send(&LevelEvent {
                event_type: packet::level_event::constants::LEVEL_EVENT_SOUND_EXPERIENCE_ORB_PICKUP,
                position: p.data.position.map(|v| v as f32),
                event_data: 0,
            });
            true
        });
        if let Some(taker) = taker {
            self.actors.picked_up(&self.players, id, taker);
        }
    }
}
pub(super) fn collect(p: &mut Player, stack: &Stack) -> u16 {
    let inv = &mut p.data.inventory;
    let mut count = 0;
    if inv.offhand.items().any(|item| item.comparable(stack)) {
        count = inv.offhand.add(stack.clone());
    }
    if count < stack.count() {
        count += inv.main.add(stack.with_count(stack.count() - count));
    }
    count
}
