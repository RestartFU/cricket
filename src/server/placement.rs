use super::*;
use crate::{
    entity::{Bounds, ProjectileKind},
    world::{Face, chunk_pos},
};
use constants::*;

impl Player {
    fn placement_bounds(&self) -> Bounds {
        let height = if self.swimming || self.gliding || self.crawling {
            0.6
        } else if self.sneaking {
            1.49
        } else {
            1.8
        };
        Bounds::from_size(0.6, height).translated(self.data.position)
    }
}

fn overlaps(boxes: &[Bounds], body: Bounds) -> bool {
    let body = body.grow(-0.0001);
    boxes.iter().any(|b| b.intersects(body))
}

impl Actors {
    fn obstructs_placement(&self, dimension: i32, boxes: &[Bounds]) -> bool {
        self.iter().any(|(_, actor)| {
            actor.dimension == dimension
                && match &actor.kind {
                    ActorKind::Item(_) | ActorKind::Orb(_) => false,
                    ActorKind::Projectile(p) if p.kind == ProjectileKind::Arrow => false,
                    _ => overlaps(boxes, actor.body().hit_box()),
                }
        })
    }
}

impl Server {
    pub(super) fn use_item(
        &mut self,
        player_id: Uuid,
        item: &UseItemTransactionData,
    ) -> Result<()> {
        let player = self.players.get_mut(&player_id).context("missing player")?;
        let dim = player.data.dimension;
        let level = self
            .worlds
            .get_mut(&dim)
            .context("unknown player dimension")?;
        let sim = self
            .simulations
            .get_mut(&dim)
            .context("missing simulation")?;
        if item.action_type == USE_ITEM_ACTION_CLICK_AIR as u32 {
            return player.consume_held(self.tick, &level.registry, &mut *self.handler);
        }
        let target = item.block_position;
        if !player.can_edit(target) {
            return Ok(());
        }
        if item.action_type == USE_ITEM_ACTION_BREAK_BLOCK as u32 {
            return player.action(
                PLAYER_ACTION_PREDICT_DESTROY_BLOCK,
                target,
                self.tick,
                level,
                sim,
                &mut *self.handler,
            );
        }
        if item.action_type != USE_ITEM_ACTION_CLICK_BLOCK as u32
            || player.open_block_window(level, target)?
            || sim.activate(level, target)
        {
            return Ok(());
        }
        let Some(face) = Face::ALL.get(item.block_face as usize) else {
            return Ok(());
        };
        let pos = face.side(target);
        if !player.can_edit(pos) || !level.dimension.contains_y(pos[1]) {
            return Ok(());
        }
        let player = &self.players[&player_id];
        let held = player.data.inventory.held();
        if held.is_empty() {
            return Ok(());
        }
        let Some(id) = level.registry.block_id(held.name()) else {
            return Ok(());
        };
        let old = level.block(pos)?;
        let boxes = level.placement_boxes(pos, id)?;
        let blocked = !boxes.is_empty()
            && (self.players.iter().any(|(&other, p)| {
                other != player_id
                    && p.data.dimension == dim
                    && p.data.game_mode != 3
                    && overlaps(&boxes, p.placement_bounds())
            }) || self.actors.obstructs_placement(dim, &boxes));
        if !blocked && overlaps(&boxes, player.placement_bounds()) {
            return Ok(());
        }
        if blocked
            || (old != level.registry.air() && !level.blocks.get(old).is_some_and(|p| p.liquid))
            || !self.handler.block_change(player, pos, old, id)
        {
            return player.send(&UpdateBlock {
                position: pos,
                new_block_runtime_id: old,
                flags: 3,
                layer: 0,
            });
        }
        if level.set_block(pos, id)? {
            super::windows::place_container(level, pos, held)?;
            sim.changed(level, pos);
            let sound = LevelSoundEvent {
                sound_type: SOUND_EVENT_PLACE.into(),
                position: pos.map(|v| v as f32),
                extra_data: id as i32,
                entity_type: ":".into(),
                ..Default::default()
            };
            let chunk = chunk_pos(pos);
            for viewer in self
                .players
                .values()
                .filter(|p| p.data.dimension == dim && p.loaded.contains(&chunk))
            {
                let _ = viewer.send(&sound);
            }
            if player.data.game_mode == 0 {
                let player = self.players.get_mut(&player_id).context("missing player")?;
                player.data.inventory.take_held(1)?;
                player.sync_inventory()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entity::{MobKind, Projectile, SpawnRoute},
        item::Stack,
    };

    #[test]
    fn touching_faces_and_roundoff_are_not_obstructions() {
        let body = Bounds::from_size(0.6, 1.8);
        for pos in [
            [0.5, 1., 0.5],
            [0.5, 0.99999, 0.5],
            [1.3, 0., 0.5],
            [-0.3, 0., 0.5],
        ] {
            assert!(!overlaps(&[Bounds::UNIT], body.translated(pos)));
        }
        for pos in [
            [0.5, 0.99, 0.5],
            [1.29, 0., 0.5],
            [-0.29, 0., 0.5],
            [0.5, -1.79, 0.5],
        ] {
            assert!(overlaps(&[Bounds::UNIT], body.translated(pos)));
        }
    }

    #[tokio::test]
    async fn shapes_and_actor_exceptions() -> Result<()> {
        let mut server = Server::bind(Config::offline_local()).await?;
        let level = server.worlds.get_mut(&0).unwrap();
        let registry = level.registry.clone();
        let id = |name| {
            registry
                .block_id(name)
                .with_context(|| format!("missing {name}"))
        };
        let pos = [-2, 0, 0];
        let origin = pos.map(f64::from);
        let grass = registry
            .block_id("minecraft:grass_block")
            .or_else(|| registry.block_id("minecraft:grass"))
            .unwrap();
        let boxes = level.placement_boxes(pos, grass)?;
        assert_eq!(boxes, [Bounds::UNIT.translated(origin)]);
        assert!(
            level
                .placement_boxes(pos, id("minecraft:torch")?)?
                .is_empty()
        );
        let carpet = level.placement_boxes(pos, id("minecraft:white_carpet")?)?;
        let body = Bounds::from_size(0.6, 1.8);
        assert!(!overlaps(&carpet, body.translated([-1.5, 0.0625, 0.5])));
        assert!(overlaps(&carpet, body.translated([-1.5, 0., 0.5])));
        let pane = id("minecraft:glass_pane")?;
        let edge = body.translated([-1., 0., 0.5]);
        assert!(!overlaps(&level.placement_boxes(pos, pane)?, edge));
        level.set_block(Face::East.side(pos), grass)?;
        assert!(overlaps(&level.placement_boxes(pos, pane)?, edge));

        let centre = [-1.5, 0., 0.5];
        server.drop_item(0, centre, Stack::new(&registry, "stone", 1)?);
        server.drop_experience(0, centre, 2);
        server.spawn_actor(Actor {
            dimension: 0,
            kind: ActorKind::Projectile(Projectile::new(
                ProjectileKind::Arrow,
                centre,
                [0.; 3],
                None,
            )),
        });
        assert!(!server.actors.obstructs_placement(0, &boxes));
        server
            .spawn_mob(0, MobKind::Sheep, centre, SpawnRoute::SpawnEgg)
            .unwrap();
        assert!(server.actors.obstructs_placement(0, &boxes));
        assert!(!server.actors.obstructs_placement(1, &boxes));
        Ok(())
    }
}
