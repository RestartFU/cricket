use super::*;
impl Server {
    pub(super) fn ignite(&mut self, id: u64, ticks: u32) {
        if let Some(p) = self.players.values_mut().find(|p| p.runtime_id == id) {
            p.data.living.on_fire_ticks = p.data.living.on_fire_ticks.max(ticks);
        }
        if let Some(Actor {
            kind: ActorKind::Mob(m),
            ..
        }) = self.actors.get_mut(id)
            && !m.kind.fire_immune()
        {
            m.living.on_fire_ticks = m.living.on_fire_ticks.max(ticks);
        }
    }
    pub(super) fn hit_mob(&mut self, id: u64, hit: Attack) -> bool {
        let Some(Actor {
            kind: ActorKind::Mob(mob),
            ..
        }) = self.actors.active.get_mut(&id)
        else {
            return false;
        };
        let immune = mob.living.immunity_ticks > 0;
        let attacker = hit
            .owner
            .filter(|id| self.players.values().any(|p| p.runtime_id == *id));
        if mob
            .hurt(hit.damage, hit.source, attacker, &self.actors.policy)
            .is_none()
        {
            return false;
        }
        if !immune && hit.force > 0. {
            mob.body.velocity = Knockback::native(
                hit.force,
                0.3608 + (hit.force - 0.45).max(0.),
                0.,
            )
            .apply(mob.body.velocity, mob.body.position, hit.from);
        }
        let event = if mob.living.dead() {
            ACTOR_EVENT_DEATH
        } else {
            ACTOR_EVENT_HURT
        };
        self.actors.event(&self.players, id, event);
        true
    }
    pub(super) fn hit_player(&mut self, id: u64, hit: Attack) -> bool {
        let Some(p) = self.players.values_mut().find(|p| p.runtime_id == id) else {
            return false;
        };
        if !matches!(p.data.game_mode, 0 | 2) {
            return false;
        }
        let dimension = p.data.dimension;
        let armour = &p.data.inventory.armour;
        let living = &mut p.data.living;
        living.armour = armour.items().map(Stack::defence_points).sum();
        living.defence.toughness = armour.items().map(Stack::toughness).sum();
        let protection = |id| {
            armour
                .items()
                .map(|s| s.enchantment(id))
                .fold(0u16, u16::saturating_add)
        };
        living.defence.protection = protection(0);
        living.defence.fire_protection = protection(1);
        living.defence.feather_falling = protection(2);
        living.defence.blast_protection = protection(3);
        living.defence.projectile_protection = protection(4);
        let result = living.hit(hit.damage, hit.source);
        if !result.accepted {
            return false;
        }
        let event = if living.dead() {
            ACTOR_EVENT_DEATH
        } else {
            ACTOR_EVENT_HURT
        };
        let motion = if result.knockback && hit.force > 0. {
            let resistance = armour.items().map(Stack::knockback_resistance).sum();
            let velocity =
                Knockback::native(hit.force, 0.3608 + (hit.force - 0.45).max(0.), resistance)
                    .apply(p.data.velocity, p.data.position, hit.from);
            p.data.velocity = velocity;
            Some(velocity.map(|v| v as f32))
        } else {
            None
        };
        if hit.source.reduced_by_armour() {
            let armour = &mut p.data.inventory.armour;
            let mut changed = false;
            for slot in 0..armour.size() {
                let mut stack = armour.slots()[slot].clone();
                if stack.armour().is_none() {
                    continue;
                }
                let amount = (hit.damage / 4.).floor().max(1.) as i32;
                stack.apply_damage(amount);
                changed |= armour.set_item(slot, stack).is_ok();
            }
            if changed {
                let _ = p.sync_inventory();
            }
        }
        let _ = p.send(&p.attributes());
        let chunk = p.chunk();
        for viewer in self.players.values().filter(|v| {
            v.data.dimension == dimension && (v.runtime_id == id || v.loaded.contains(&chunk))
        }) {
            let runtime = if viewer.runtime_id == id { 1 } else { id };
            let _ = viewer.send(&ActorEvent {
                entity_runtime_id: runtime,
                event_type: event as u8,
                ..Default::default()
            });
            if let Some(velocity) = motion {
                let _ = viewer.send(&SetActorMotion {
                    entity_runtime_id: runtime,
                    velocity,
                    tick: self.tick as u64,
                });
            }
        }
        true
    }
}
