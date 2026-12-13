use super::*;
use crate::{
    entity::PortalTravel,
    world::{block_pos, portal},
};

pub(super) struct Travel {
    portal: PortalTravel,
    requested: Option<(Dimension, [f64; 3])>,
    last_screen: u32,
    loading: bool,
}

impl Default for Travel {
    fn default() -> Self {
        Self {
            portal: PortalTravel::player(),
            requested: None,
            last_screen: 0,
            loading: false,
        }
    }
}

impl Travel {
    pub(super) fn ack(&mut self, screen: &ServerBoundLoadingScreen) -> Result<()> {
        if self.loading
            && let Some(id) = screen.loading_screen_id
        {
            ensure!(id == self.last_screen, "unexpected loading screen");
            if screen.kind == constants::LOADING_SCREEN_TYPE_END {
                self.loading = false;
            }
        }
        Ok(())
    }
}

impl Player {
    pub fn changing_dimension(&self) -> bool {
        self.travel.loading || self.travel.requested.is_some()
    }
    pub fn change_dimension(&mut self, dimension: Dimension, position: [f64; 3]) -> Result<()> {
        ensure!(
            position
                .iter()
                .all(|x| x.is_finite() && x.abs() <= 30_000_000.),
            "invalid destination"
        );
        if dimension.id() == self.data.dimension {
            return self.teleport(position);
        }
        self.travel.requested = Some((dimension, position));
        Ok(())
    }
    fn enter(&mut self, dimension: Dimension, pos: [f64; 3]) -> Result<()> {
        ensure!(
            pos.iter().all(|x| x.is_finite() && x.abs() <= 30_000_000.),
            "invalid destination"
        );
        self.close_window(u8::MAX)?;
        self.loaded.clear();
        self.queued.clear();
        self.center = None;
        self.weather = None;
        self.mining = None;
        self.travel.last_screen = self.travel.last_screen.wrapping_add(1).max(1);
        self.travel.loading = true;
        self.data.dimension = dimension.id();
        self.send(&ChangeDimension {
            dimension: dimension.id(),
            position: packets::eye(pos),
            respawn: false,
            loading_screen_id: Some(self.travel.last_screen),
        })?;
        self.send(&StopSound::default())?;
        self.send(&PlayStatus {
            status: constants::PLAY_STATUS_PLAYER_SPAWN,
        })?;
        self.send(&PlayerAction {
            entity_runtime_id: 1,
            action_type: constants::PLAYER_ACTION_DIMENSION_CHANGE_DONE,
            ..Default::default()
        })?;
        self.teleport(pos)
    }
}

fn center([x, y, z]: BlockPos) -> [f64; 3] {
    [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
}

impl Server {
    pub(super) fn advance_travel(&mut self) -> Result<()> {
        let mut moved = vec![];
        for (&id, p) in &mut self.players {
            let old = p.data.dimension;
            let level = self.worlds.get_mut(&old).context("unknown dimension")?;
            let request = if let Some(request) = p.travel.requested.take() {
                Some(request)
            } else {
                let block = level.block(block_pos(p.data.position))?;
                let contact = match level.registry.state(block).map(|s| s.name.as_str()) {
                    Some("minecraft:portal") => Some(Dimension::Nether),
                    Some("minecraft:end_portal") => Some(Dimension::End),
                    _ => None,
                };
                let Some(transfer) = p.travel.portal.tick(
                    self.tick as u64,
                    p.data.position,
                    level.dimension,
                    contact,
                    p.data.game_mode == 1,
                ) else {
                    continue;
                };
                let dim = transfer.destination;
                let destination = self
                    .worlds
                    .get_mut(&dim.id())
                    .context("missing portal destination")?;
                let spawn = if dim == Dimension::End {
                    portal::generate_end_platform(destination);
                    Some(portal::end_spawn(true))
                } else if transfer.source == Dimension::End {
                    Some(center(destination.spawn))
                } else {
                    portal::find_or_create_nether(
                        destination,
                        dim,
                        transfer.search_origin,
                        128,
                        &mut rand::rng(),
                    )
                    .map(|portal| center(portal.spawn))
                };
                spawn.map(|spawn| (dim, spawn))
            };
            let accepted = if let Some((dim, mut pos)) = request
                && self.worlds.contains_key(&dim.id())
                && self.handler.change_dimension(p, dim, &mut pos)
            {
                if let Err(e) = p.enter(dim, pos) {
                    p.disconnect("Failed to change dimension");
                    eprintln!("Dimension change failed {e:#}");
                    false
                } else {
                    moved.push((id, old));
                    true
                }
            } else {
                false
            };
            p.travel.portal.finish(self.tick as u64, accepted);
        }
        for (id, old) in moved {
            let p = &self.players[&id];
            for (&other_id, other) in &self.players {
                if id == other_id {
                    continue;
                }
                if other.data.dimension == old {
                    let _ = other.send(&RemoveActor {
                        entity_unique_id: p.runtime_id as i64,
                    });
                    let _ = p.send(&RemoveActor {
                        entity_unique_id: other.runtime_id as i64,
                    });
                }
                if other.data.dimension == p.data.dimension {
                    let _ = other.send(&p.add_player());
                    let _ = p.send(&other.add_player());
                }
            }
        }
        Ok(())
    }
}
