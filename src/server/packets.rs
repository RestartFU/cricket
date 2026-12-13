use super::*;
use rustytunnel::protocol::data::ability::constants::*;

pub(super) fn eye([x, y, z]: [f64; 3]) -> Vec3 {
    [x as f32, (y + 1.62) as f32, z as f32]
}

impl Player {
    pub(super) fn abilities(&self, id: u64) -> AbilityData {
        let mut values = ABILITY_ATTACK_PLAYERS
            | ABILITY_ATTACK_MOBS
            | ABILITY_OPEN_CONTAINERS
            | ABILITY_DOORS_AND_SWITCHES
            | ABILITY_FLY_SPEED
            | ABILITY_WALK_SPEED
            | ABILITY_VERTICAL_FLY_SPEED;
        if matches!(self.data.game_mode, 0 | 1) {
            values |= ABILITY_BUILD | ABILITY_MINE;
        }
        if self.data.game_mode == 1 {
            values |= ABILITY_MAY_FLY | ABILITY_INSTANT_BUILD | ABILITY_INVULNERABLE;
        }
        if self.data.game_mode == 3 {
            values = ABILITY_NO_CLIP | ABILITY_FLYING | ABILITY_MAY_FLY | ABILITY_INVULNERABLE;
        }
        if self.flying {
            values |= ABILITY_FLYING;
        }
        AbilityData {
            entity_unique_id: id as i64,
            player_permissions: 1,
            command_permissions: 0,
            layers: vec![AbilityLayer {
                kind: 1,
                abilities: ABILITY_COUNT - 1,
                values,
                fly_speed: ABILITY_BASE_FLY_SPEED,
                walk_speed: ABILITY_BASE_WALK_SPEED,
                vertical_fly_speed: ABILITY_BASE_VERTICAL_FLY_SPEED,
            }],
        }
    }
    pub(super) fn list_entry(&self, id: u64) -> PlayerListEntry {
        PlayerListEntry {
            uuid: self.identity.identity,
            entity_unique_id: id as i64,
            username: self.identity.display_name.clone(),
            xuid: self.identity.xuid.clone(),
            play_fab_id: self.identity.play_fab_id.clone(),
            skin: self.skin.clone(),
            build_platform: self.platform,
            ..Default::default()
        }
    }
    pub(super) fn add_player(&self, metadata: &EntityMetadata) -> AddPlayer {
        AddPlayer {
            uuid: self.identity.identity,
            username: self.identity.display_name.clone(),
            entity_runtime_id: self.runtime_id,
            position: eye(self.data.position),
            pitch: self.data.pitch,
            yaw: self.data.yaw,
            head_yaw: self.data.yaw,
            game_type: self.data.game_mode,
            held_item: self.data.inventory.held().instance(),
            entity_metadata: metadata.clone(),
            ability_data: self.abilities(self.runtime_id),
            build_platform: self.platform,
            ..Default::default()
        }
    }
    pub(super) fn attributes(&self) -> UpdateAttributes {
        let l = &self.data.living;
        let attributes = [
            ("health", l.health.current(), l.health.max(), 20.0),
            ("absorption", l.absorption, f64::from(f32::MAX), 0.),
            ("movement", l.movement_speed(), f64::from(f32::MAX), 0.1),
            ("player.hunger", l.hunger.food().into(), 20., 20.),
            ("player.saturation", l.hunger.saturation(), 20., 5.),
            ("player.exhaustion", l.hunger.exhaustion(), 5., 0.),
            ("player.level", l.experience.level().into(), 24791., 0.),
            ("player.experience", l.experience.progress(), 1., 0.),
        ]
        .into_iter()
        .map(|(name, value, max, default)| Attribute {
            attribute_value: AttributeValue {
                name: format!("minecraft:{name}"),
                value: value as f32,
                min: 0.,
                max: max as f32,
            },
            default_max: max as f32,
            default_value: default as f32,
            ..Default::default()
        })
        .collect();
        UpdateAttributes {
            entity_runtime_id: 1,
            attributes,
            tick: 0,
        }
    }
}
