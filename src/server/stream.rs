use super::*;
use crate::{
    entity::{DamageSource, Difficulty},
    world::block_pos,
};

impl Player {
    fn stream(&mut self, world: &mut Level) -> Result<()> {
        let center = self.chunk();
        if self.center != Some(center) {
            self.center = Some(center);
            self.send(&NetworkChunkPublisherUpdate {
                position: block_pos(self.data.position),
                radius: (self.radius as u32) * 16,
                saved_chunks: vec![],
            })?;
            let [cx, cz] = center;
            let radius = self.radius;
            self.loaded.retain(|[x, z]| {
                (i64::from(*x) - i64::from(cx)).pow(2) + (i64::from(*z) - i64::from(cz)).pow(2)
                    <= i64::from(radius * radius)
            });
            let mut order = vec![];
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    let distance = dx * dx + dz * dz;
                    let pos = [cx + dx, cz + dz];
                    if distance <= radius * radius && !self.loaded.contains(&pos) {
                        order.push((distance, pos))
                    }
                }
            }
            order.sort_unstable();
            self.queued = order.into_iter().map(|(_, pos)| pos).collect();
        }
        if self.outgoing.capacity() > 16 && !self.queued.is_empty() {
            let mut batch = vec![];
            for _ in 0..8 {
                let Some(pos) = self.queued.pop_front() else {
                    break;
                };
                batch.push(world.packet(pos)?.to_packet()?);
                self.loaded.insert(pos);
            }
            self.send_batch(batch)?;
        }
        Ok(())
    }
}

impl Server {
    pub(super) fn advance(&mut self) -> Result<()> {
        self.tick += 1;
        let mut rng = rand::rng();
        for (id, level) in &mut self.worlds {
            let visible = self
                .players
                .values()
                .filter(|p| p.data.dimension == *id)
                .count();
            if level.clock.advance(visible, false, &mut rng) {
                if let Some(sim) = self.simulations.get_mut(id) {
                    let positions: Vec<_> = self
                        .players
                        .values()
                        .filter(|p| p.data.dimension == *id && p.data.game_mode != 3)
                        .map(|p| p.data.position)
                        .collect();
                    level.tick_simulation(sim, &positions, &mut rng);
                    super::windows::tick_containers(level, &self.resources.catalog, &positions)?;
                }
                if self.tick % 20 == 0 {
                    for player in self.players.values().filter(|p| p.data.dimension == *id) {
                        let _ = player.send(&SetTime {
                            time: level.clock.time as i32,
                        });
                    }
                }
            }
        }
        self.handler.tick(&mut self.worlds, &mut self.players);
        self.advance_travel()?;
        for p in self.players.values_mut() {
            let world = self
                .worlds
                .get_mut(&p.data.dimension)
                .context("invalid dimension")?;
            p.refresh_window(world)
                .unwrap_or_else(|_| p.disconnect("Window update failed"));
            if let Some(shapes) = p.debug.updates(p.data.dimension, p.runtime_id) {
                let _ = p.send(&shapes);
            }
            let old = p.data.living.health.current();
            if matches!(p.data.game_mode, 0 | 2) {
                p.data.living.tick(Difficulty::Normal);
                if p.data.position[1] < f64::from(world.dimension.min_y() - 16)
                    && self.tick % 10 == 0
                {
                    p.data.living.hurt(4., DamageSource::Void);
                }
            }
            if p.sync_effects()
                .and_then(|_| p.sync_weather(world))
                .is_err()
            {
                p.disconnect("Effect update failed");
            }
            if old != p.data.living.health.current() || self.tick % 20 == 0 {
                let _ = p.send(&p.attributes());
            }
            if let Err(e) = p.stream(world) {
                p.disconnect("Unable to load chunks");
                eprintln!("Chunk stream failed {e:#}");
            }
        }
        self.sync_players();
        self.tick_actors();
        if self.tick % 1200 == 0 {
            self.save_actors()?;
        }
        for (dim, level) in &mut self.worlds {
            for pos in level.take_chunk_changes() {
                let packet = level.packet(pos)?;
                for p in self
                    .players
                    .values()
                    .filter(|p| p.data.dimension == *dim && p.loaded.contains(&pos))
                {
                    let _ = p.send(&packet);
                }
            }
            for change in level.take_changes() {
                let cp = crate::world::chunk_pos(change.position);
                for p in self
                    .players
                    .values()
                    .filter(|p| p.data.dimension == *dim && p.loaded.contains(&cp))
                {
                    let _ = p.send(&change);
                }
            }
            if self.tick % 1200 == 0 {
                let active = self
                    .players
                    .values()
                    .filter(|p| p.data.dimension == *dim)
                    .flat_map(|p| p.loaded.iter().copied())
                    .collect();
                let sim = self
                    .simulations
                    .get_mut(dim)
                    .context("missing simulation")?;
                level.unload_with_simulation(&active, 2400, sim)?;
            }
        }
        if self.tick % 12000 == 0 {
            self.save()?;
        }
        Ok(())
    }
}
