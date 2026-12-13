use super::{Body, DamageSource, Impact, Living, Projectile, ProjectileKind};
use crate::world::{Dimension, block_pos};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub source: Dimension,
    pub destination: Dimension,
    pub search_origin: [i32; 3],
    pub create_portal: bool,
}

pub fn translate_portal_position(
    mut cell: [i32; 3],
    source: Dimension,
    target: Dimension,
) -> [i32; 3] {
    for axis in [0, 2] {
        cell[axis] = match source {
            Dimension::Overworld => cell[axis] >> 3,
            Dimension::Nether => cell[axis].saturating_mul(8),
            _ => cell[axis],
        };
    }
    cell[1] = cell[1].clamp(target.min_y(), target.max_y());
    cell
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PortalTravel {
    player: bool,
    contact_start: Option<u64>,
    cooldown_until: u64,
    pending: Option<Transfer>,
    arrived: bool,
}

impl PortalTravel {
    pub fn player() -> Self {
        Self {
            player: true,
            ..Self::default()
        }
    }
    pub fn pending(&self) -> Option<Transfer> {
        self.pending
    }
    pub fn tick(
        &mut self,
        tick: u64,
        position: [f64; 3],
        source: Dimension,
        contact: Option<Dimension>,
        instant: bool,
    ) -> Option<Transfer> {
        if self.pending.is_some() {
            return None;
        }
        let Some(target) = contact else {
            self.arrived = false;
            self.contact_start = None;
            return None;
        };
        if self.arrived || tick < self.cooldown_until {
            return None;
        }
        let destination = if target == source {
            Dimension::Overworld
        } else {
            target
        };
        if destination == source {
            return None;
        }
        let start = *self.contact_start.get_or_insert(tick);
        if self.player && !instant && target != Dimension::End && tick.saturating_sub(start) < 80 {
            return None;
        }
        let transfer = Transfer {
            source,
            destination,
            search_origin: translate_portal_position(block_pos(position), source, destination),
            create_portal: self.player,
        };
        self.contact_start = None;
        self.pending = Some(transfer);
        Some(transfer)
    }
    pub fn finish(&mut self, tick: u64, success: bool) -> Option<Transfer> {
        let transfer = self.pending.take()?;
        self.arrived = success;
        self.cooldown_until = tick.saturating_add(if self.player { 0 } else { 300 });
        Some(transfer)
    }
}

impl Projectile {
    pub fn teleport_owner(
        &self,
        impact: &Impact,
        owner_id: u64,
        body: &mut Body,
        living: &mut Living,
    ) -> bool {
        if self.kind != ProjectileKind::EnderPearl || self.owner != Some(owner_id) || self.travelled
        {
            return false;
        }
        body.position = impact.position;
        body.fall_distance = 0.;
        living.hurt(5., DamageSource::Fall);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Dimension::{End, Nether, Overworld};
    #[test]
    fn interrupted_player_travel_starts_over() {
        let mut travel = PortalTravel::player();
        let pos = [-1., 222., 16.5];
        assert!(
            travel
                .tick(1, pos, Overworld, Some(Nether), false)
                .is_none()
        );
        travel.tick(79, pos, Overworld, None, false);
        assert!(
            travel
                .tick(81, pos, Overworld, Some(Nether), false)
                .is_none()
        );
        let transfer = travel
            .tick(161, pos, Overworld, Some(Nether), false)
            .unwrap();
        assert_eq!(transfer.search_origin, [-1, 127, 2]);
        assert!(
            travel
                .tick(162, pos, Overworld, Some(Nether), false)
                .is_none()
        );
        assert_eq!(travel.finish(163, true), Some(transfer));
        assert!(travel.tick(164, pos, Nether, Some(Nether), true).is_none());
        travel.tick(165, pos, Nether, None, false);
        assert_eq!(
            travel
                .tick(166, pos, Nether, Some(Nether), true)
                .unwrap()
                .destination,
            Overworld
        );
    }
    #[test]
    fn failed_entity_transfer_retries_after_cooldown() {
        let mut travel = PortalTravel::default();
        assert!(
            travel
                .tick(0, [0.; 3], Overworld, Some(Nether), false)
                .is_some()
        );
        travel.finish(0, false);
        assert!(
            travel
                .tick(299, [0.; 3], Overworld, Some(Nether), false)
                .is_none()
        );
        assert!(
            travel
                .tick(300, [0.; 3], Overworld, Some(Nether), false)
                .is_some()
        );
        assert!(
            PortalTravel::player()
                .tick(0, [0.; 3], Overworld, Some(End), false)
                .is_some()
        );
    }
}
