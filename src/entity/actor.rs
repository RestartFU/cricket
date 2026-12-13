use super::{
    AreaEffectCloud, Body, EffectKind, ExperienceOrb, ItemEntity, Mob, PrimedTnt, Projectile,
    ProjectileKind,
};
use anyhow::Result;
use rustytunnel::protocol::{data::entity_metadata::constants::*, *};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ActorKind {
    Mob(Box<Mob>),
    Item(ItemEntity),
    Orb(ExperienceOrb),
    Projectile(Projectile),
    Tnt(PrimedTnt),
    Cloud(AreaEffectCloud),
    Fang {
        body: Body,
        owner: u64,
        warmup: i16,
        yaw: f64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Actor {
    pub dimension: i32,
    pub kind: ActorKind,
}

impl Actor {
    pub fn body(&self) -> Body {
        match &self.kind {
            ActorKind::Mob(m) => m.body,
            ActorKind::Item(i) => i.body,
            ActorKind::Orb(o) => o.body,
            ActorKind::Projectile(p) => p.body,
            ActorKind::Tnt(t) => t.body,
            ActorKind::Cloud(cloud) => Body::new(cloud.position, cloud.radius * 2., 0.5),
            ActorKind::Fang { body, .. } => *body,
        }
    }
    pub fn identifier(&self) -> &'static str {
        use ProjectileKind::*;
        match &self.kind {
            ActorKind::Mob(m) => m.kind.definition().identifier,
            ActorKind::Item(_) => "minecraft:item",
            ActorKind::Orb(_) => "minecraft:xp_orb",
            ActorKind::Tnt(_) => "minecraft:tnt",
            ActorKind::Cloud(_) => "minecraft:area_effect_cloud",
            ActorKind::Fang { .. } => "minecraft:evocation_fang",
            ActorKind::Projectile(p) => match p.kind {
                Arrow => "minecraft:arrow",
                Fireball => "minecraft:fireball",
                SmallFireball => "minecraft:small_fireball",
                Egg => "minecraft:egg",
                Snowball => "minecraft:snowball",
                EnderPearl => "minecraft:ender_pearl",
                SplashPotion => "minecraft:splash_potion",
                LingeringPotion => "minecraft:lingering_potion",
                BottleOfEnchanting => "minecraft:xp_bottle",
            },
        }
    }
    fn rotation(&self) -> Vec3 {
        let (pitch, yaw) = match &self.kind {
            ActorKind::Mob(m) => (m.pitch, m.yaw),
            ActorKind::Fang { yaw, .. } => (0., *yaw),
            ActorKind::Projectile(p) => (p.pitch, p.yaw),
            _ => (0., 0.),
        };
        [pitch as f32, yaw as f32, yaw as f32]
    }
    fn offset(&self) -> f32 {
        match &self.kind {
            ActorKind::Item(_) => 0.125,
            ActorKind::Tnt(_) => 0.49,
            _ => 0.,
        }
    }
    fn metadata(&self) -> EntityMetadata {
        let bounds = self.body().bounds;
        let mut data = EntityMetadata::new();
        let mut flags = (1i64 << ENTITY_DATA_FLAG_HAS_GRAVITY) | (1i64 << ENTITY_DATA_FLAG_CLIMB);
        let mut set = |flag: i32, value: bool| {
            if value {
                flags |= 1i64 << flag;
            }
        };
        data.insert(
            ENTITY_DATA_KEY_WIDTH as u32,
            Metadata::Float((bounds.max[0] - bounds.min[0]) as f32),
        );
        data.insert(
            ENTITY_DATA_KEY_HEIGHT as u32,
            Metadata::Float((bounds.max[1] - bounds.min[1]) as f32),
        );
        data.insert(ENTITY_DATA_KEY_EFFECT_COLOR as u32, Metadata::Int(0));
        data.insert(ENTITY_DATA_KEY_EFFECT_AMBIENCE as u32, Metadata::Byte(0));
        data.insert(ENTITY_DATA_KEY_COLOR_INDEX as u32, Metadata::Byte(0));
        match &self.kind {
            ActorKind::Mob(m) => {
                set(ENTITY_DATA_FLAG_BABY, m.baby());
                set(ENTITY_DATA_FLAG_SHEARED, m.sheared);
                set(ENTITY_DATA_FLAG_POWERED, m.charged);
                set(ENTITY_DATA_FLAG_IGNITED, m.fuse > 0);
                set(ENTITY_DATA_FLAG_ANGRY, m.anger_ticks > 0);
                set(ENTITY_DATA_FLAG_IN_LOVE, m.love_ticks > 0);
                set(ENTITY_DATA_FLAG_ON_FIRE, m.living.on_fire_ticks > 0);
                set(
                    ENTITY_DATA_FLAG_INVISIBLE,
                    m.living.level(EffectKind::Invisibility) > 0,
                );
                let name = m.name_tag();
                set(ENTITY_DATA_FLAG_SHOW_NAME, !name.is_empty());
                set(ENTITY_DATA_FLAG_ALWAYS_SHOW_NAME, !name.is_empty());
                data.insert(
                    ENTITY_DATA_KEY_ALWAYS_SHOW_NAME_TAG as u32,
                    Metadata::Byte(u8::from(!name.is_empty())),
                );
                data.insert(ENTITY_DATA_KEY_NAME as u32, Metadata::String(name));
                data.insert(
                    ENTITY_DATA_KEY_SCALE as u32,
                    Metadata::Float(m.scale() as f32),
                );
                data.insert(ENTITY_DATA_KEY_COLOR_INDEX as u32, Metadata::Byte(m.colour));
                data.insert(
                    ENTITY_DATA_KEY_VARIANT as u32,
                    Metadata::Int(i32::from(m.variant)),
                );
                if m.fuse > 0 {
                    data.insert(
                        ENTITY_DATA_KEY_FUSE_TIME as u32,
                        Metadata::Int(30 - i32::from(m.fuse)),
                    );
                }
                if !m.living.effects().is_empty() {
                    let ([r, g, b], ambient) = m.living.particle_colour();
                    data.insert(
                        ENTITY_DATA_KEY_EFFECT_COLOR as u32,
                        Metadata::Int(i32::from_be_bytes([255, r, g, b])),
                    );
                    data.insert(
                        ENTITY_DATA_KEY_EFFECT_AMBIENCE as u32,
                        Metadata::Byte(u8::from(ambient)),
                    );
                }
            }
            ActorKind::Orb(o) => {
                data.insert(ENTITY_DATA_KEY_VALUE as u32, Metadata::Int(o.value as i32));
            }
            ActorKind::Projectile(p) => {
                data.insert(
                    ENTITY_DATA_KEY_AUX_VALUE_DATA as u32,
                    Metadata::Short(i16::from(p.potion_id)),
                );
                set(
                    ENTITY_DATA_FLAG_CRITICAL,
                    p.critical && p.attached().is_none(),
                );
                set(
                    ENTITY_DATA_FLAG_LINGERING,
                    p.kind == ProjectileKind::LingeringPotion,
                );
                if let Some(owner) = p.owner {
                    data.insert(ENTITY_DATA_KEY_OWNER as u32, Metadata::Long(owner as i64));
                }
            }
            ActorKind::Tnt(t) => {
                set(ENTITY_DATA_FLAG_IGNITED, true);
                data.insert(
                    ENTITY_DATA_KEY_FUSE_TIME as u32,
                    Metadata::Int(t.fuse as i32),
                );
            }
            ActorKind::Fang { .. } | ActorKind::Item(_) => {}
            ActorKind::Cloud(cloud) => {
                data.insert(
                    ENTITY_DATA_KEY_DATA_RADIUS as u32,
                    Metadata::Float(cloud.radius as f32),
                );
                data.insert(
                    ENTITY_DATA_KEY_DATA_DURATION as u32,
                    Metadata::Int(i32::MAX),
                );
                data.insert(
                    ENTITY_DATA_KEY_DATA_CHANGE_ON_PICKUP as u32,
                    Metadata::Float(f32::from_bits(1)),
                );
                data.insert(
                    ENTITY_DATA_KEY_DATA_CHANGE_RATE as u32,
                    Metadata::Float(f32::from_bits(1)),
                );
                let ([r, g, b], ambient) = super::effect::particle_colour(&cloud.effects);
                data.insert(
                    ENTITY_DATA_KEY_EFFECT_COLOR as u32,
                    Metadata::Int(i32::from_be_bytes([255, r, g, b])),
                );
                data.insert(
                    ENTITY_DATA_KEY_EFFECT_AMBIENCE as u32,
                    Metadata::Byte(u8::from(ambient)),
                );
            }
        }
        data.insert(ENTITY_DATA_KEY_FLAGS as u32, Metadata::Long(flags));
        data
    }
    pub(crate) fn snapshot(&self) -> ActorSnapshot {
        let body = self.body();
        ActorSnapshot {
            position: body.position.map(|v| v as f32),
            rotation: self.rotation(),
            velocity: body.velocity.map(|v| v as f32),
            on_ground: body.on_ground,
            metadata: self.metadata(),
            item_count: if let ActorKind::Item(i) = &self.kind {
                i.stack.count()
            } else {
                0
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ActorSnapshot {
    position: Vec3,
    rotation: Vec3,
    velocity: Vec3,
    on_ground: bool,
    metadata: EntityMetadata,
    item_count: u16,
}
impl ActorSnapshot {
    fn metadata_for(&self, viewer: u64) -> EntityMetadata {
        let mut metadata = self.metadata.clone();
        if let Some(Metadata::Long(id)) = metadata.get_mut(&(ENTITY_DATA_KEY_OWNER as u32))
            && *id == viewer as i64
        {
            *id = 1;
        }
        metadata
    }
    pub(crate) fn spawn(
        &self,
        actor: &Actor,
        id: u64,
        viewer: u64,
        shield: i32,
    ) -> Result<RawPacket> {
        let data = self.metadata_for(viewer);
        if let ActorKind::Item(item) = &actor.kind {
            let mut io = Io::writer();
            io.shield_id = shield;
            AddItemActor {
                entity_runtime_id: id,
                entity_unique_id: id as i64,
                position: self.position,
                velocity: self.velocity,
                item: item.stack.instance(),
                entity_metadata: data,
                from_fishing: false,
            }
            .marshal(&mut io)?;
            return Ok(RawPacket {
                header: Header {
                    id: AddItemActor::ID,
                    ..Default::default()
                },
                payload: io.finish(),
            });
        }
        AddActor {
            entity_runtime_id: id,
            entity_unique_id: id as i64,
            entity_type: actor.identifier().into(),
            position: self.position,
            velocity: self.velocity,
            pitch: self.rotation[0],
            yaw: self.rotation[1],
            head_yaw: self.rotation[1],
            body_yaw: self.rotation[1],
            entity_metadata: data,
            ..Default::default()
        }
        .to_packet()
    }
    pub(crate) fn replace(&self, previous: &Self) -> bool {
        self.item_count != previous.item_count
    }
    pub(crate) fn changes(
        &self,
        previous: &Self,
        id: u64,
        actor: &Actor,
        viewer: u64,
        tick: u64,
    ) -> Result<Vec<RawPacket>> {
        let mut packets = Vec::new();
        if self.position != previous.position
            || self.rotation != previous.rotation
            || self.on_ground != previous.on_ground
        {
            let mut position = self.position;
            position[1] += actor.offset();
            packets.push(
                MoveActorAbsolute {
                    entity_runtime_id: id,
                    position,
                    rotation: self.rotation,
                    flags: u8::from(self.on_ground),
                }
                .to_packet()?,
            );
        }
        if self.velocity != previous.velocity {
            packets.push(
                SetActorMotion {
                    entity_runtime_id: id,
                    velocity: self.velocity,
                    tick,
                }
                .to_packet()?,
            );
        }
        if self.metadata != previous.metadata {
            packets.push(
                SetActorData {
                    entity_runtime_id: id,
                    entity_metadata: self.metadata_for(viewer),
                    tick,
                    ..Default::default()
                }
                .to_packet()?,
            );
        }
        Ok(packets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::MobKind;
    #[test]
    fn projectile_owner_uses_local_runtime_id_only_for_thrower() {
        let actor = Actor {
            dimension: 0,
            kind: ActorKind::Projectile(Projectile::new(
                ProjectileKind::Egg,
                [0.; 3],
                [1.; 3],
                Some(8),
            )),
        };
        let view = actor.snapshot();
        for (viewer, expected) in [(8, 1), (9, 8)] {
            let packet = view.spawn(&actor, 7, viewer, 0).unwrap();
            let decoded = AddActor::decode(&packet.payload).unwrap();
            assert_eq!(
                decoded.entity_metadata[&(ENTITY_DATA_KEY_OWNER as u32)],
                Metadata::Long(expected)
            );
        }
    }
    #[test]
    fn movement_and_metadata_are_sent_once_per_change() {
        let mut actor = Actor {
            dimension: 0,
            kind: ActorKind::Mob(Box::new(Mob::new(MobKind::Sheep, [0.; 3]))),
        };
        let old = actor.snapshot();
        assert!(old.changes(&old, 2, &actor, 3, 0).unwrap().is_empty());
        if let ActorKind::Mob(mob) = &mut actor.kind {
            mob.body.position[0] = 2.;
            mob.body.velocity[2] = 1.;
            mob.sheared = true;
        }
        let changes = actor.snapshot().changes(&old, 2, &actor, 3, 1).unwrap();
        assert_eq!(
            changes.iter().map(|p| p.header.id).collect::<Vec<_>>(),
            [MoveActorAbsolute::ID, SetActorMotion::ID, SetActorData::ID]
        );
    }
}
