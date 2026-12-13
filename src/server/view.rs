use super::*;
use crate::{entity::EffectKind, item::Stack};
use rustytunnel::protocol::{
    data::entity_metadata::constants::*, packet::player_auth_input::constants::*,
};

#[derive(Default)]
pub(super) struct Viewer {
    visible: HashSet<u64>,
    metadata: EntityMetadata,
    armour: MobArmourEquipment,
    main: Hand,
    off: Hand,
}

#[derive(Default)]
struct Hand {
    stack: Stack,
    changed: bool,
}

impl Hand {
    fn update(&self, stack: &Stack) -> Self {
        Self {
            changed: self.stack.is_empty() != stack.is_empty() || !self.stack.comparable(stack),
            stack: stack.clone(),
        }
    }
}

impl Player {
    pub fn name_tag(&self) -> &str {
        self.data
            .name_tag
            .as_deref()
            .unwrap_or(&self.identity.display_name)
    }

    pub(super) fn input_flags(&mut self, flags: &[i32]) {
        for flag in flags {
            match *flag {
                INPUT_FLAG_START_SPRINTING => self.data.living.sprinting = true,
                INPUT_FLAG_STOP_SPRINTING => self.data.living.sprinting = false,
                INPUT_FLAG_START_SNEAKING => self.sneaking = true,
                INPUT_FLAG_STOP_SNEAKING => self.sneaking = false,
                INPUT_FLAG_START_SWIMMING => self.swimming = true,
                INPUT_FLAG_STOP_SWIMMING => self.swimming = false,
                INPUT_FLAG_START_CRAWLING => self.crawling = true,
                INPUT_FLAG_STOP_CRAWLING => self.crawling = false,
                INPUT_FLAG_START_GLIDING => self.gliding = true,
                INPUT_FLAG_STOP_GLIDING => self.gliding = false,
                _ => {}
            }
        }
    }

    pub(super) fn metadata(&self) -> EntityMetadata {
        let living = &self.data.living;
        let invisible = self.data.game_mode == 3 || living.level(EffectKind::Invisibility) > 0;
        let mut flags = 0i64;
        for (key, enabled) in [
            (ENTITY_DATA_FLAG_ON_FIRE, living.on_fire_ticks > 0),
            (ENTITY_DATA_FLAG_SNEAKING, self.sneaking),
            (ENTITY_DATA_FLAG_SPRINTING, living.sprinting),
            (ENTITY_DATA_FLAG_SWIMMING, self.swimming),
            (ENTITY_DATA_FLAG_GLIDING, self.gliding),
            (ENTITY_DATA_FLAG_INVISIBLE, invisible),
            (ENTITY_DATA_FLAG_SHOW_NAME, !invisible),
            (ENTITY_DATA_FLAG_ALWAYS_SHOW_NAME, !invisible),
            (ENTITY_DATA_FLAG_HAS_COLLISION, self.data.game_mode != 3),
            (ENTITY_DATA_FLAG_HAS_GRAVITY, !self.flying),
            (ENTITY_DATA_FLAG_CLIMB, true),
        ] {
            if enabled {
                flags |= 1i64 << key;
            }
        }
        let ([r, g, b], ambient) = living.particle_colour();
        EntityMetadata::from([
            (ENTITY_DATA_KEY_FLAGS as u32, Metadata::Long(flags)),
            (
                ENTITY_DATA_KEY_NAME as u32,
                Metadata::String(self.name_tag().to_owned()),
            ),
            (ENTITY_DATA_KEY_WIDTH as u32, Metadata::Float(0.6)),
            (
                ENTITY_DATA_KEY_HEIGHT as u32,
                Metadata::Float(if self.swimming || self.gliding || self.crawling {
                    0.6
                } else if self.sneaking {
                    1.5
                } else {
                    1.8
                }),
            ),
            (
                ENTITY_DATA_KEY_AIR_SUPPLY as u32,
                Metadata::Short(living.air_ticks as i16),
            ),
            (
                ENTITY_DATA_KEY_AIR_SUPPLY_MAX as u32,
                Metadata::Short(living.max_air_ticks as i16),
            ),
            (
                ENTITY_DATA_KEY_EFFECT_COLOR as u32,
                Metadata::Int(i32::from_be_bytes([0, r, g, b])),
            ),
            (
                ENTITY_DATA_KEY_EFFECT_AMBIENCE as u32,
                Metadata::Byte(u8::from(ambient)),
            ),
        ])
    }
    fn armour(&self) -> MobArmourEquipment {
        let slots = self.data.inventory.armour.slots();
        MobArmourEquipment {
            entity_runtime_id: self.runtime_id,
            helmet: slots[0].instance(),
            chestplate: slots[1].instance(),
            leggings: slots[2].instance(),
            boots: slots[3].instance(),
            body: Default::default(),
        }
    }
    pub(super) fn sees_player(&self, other: &Player) -> bool {
        self.view.visible.contains(&other.runtime_id)
    }
}

impl Server {
    pub(super) fn sync_players(&mut self) {
        let snapshots: HashMap<_, _> = self
            .players
            .iter()
            .map(|(&id, p)| {
                let state = Viewer {
                    metadata: p.metadata(),
                    armour: p.armour(),
                    main: p.view.main.update(p.data.inventory.held()),
                    off: p.view.off.update(&p.data.inventory.offhand.slots()[0]),
                    visible: HashSet::new(),
                };
                (id, state)
            })
            .collect();
        let mut visibility = HashMap::new();
        for (&id, source) in &self.players {
            let mut visible = HashSet::new();
            let metadata = &snapshots[&id].metadata;
            if &source.view.metadata != metadata {
                let _ = source.send(&SetActorData {
                    entity_runtime_id: 1,
                    entity_metadata: metadata.clone(),
                    tick: self.tick as u64,
                    ..Default::default()
                });
            }
            for (&other_id, other) in &self.players {
                if id == other_id
                    || source.data.dimension != other.data.dimension
                    || !source.loaded.contains(&other.chunk())
                {
                    continue;
                }
                let state = &snapshots[&other_id];
                let new = !source.sees_player(other);
                if new && source.send(&other.add_player(&state.metadata)).is_err() {
                    continue;
                }
                visible.insert(other.runtime_id);
                if !new && other.view.metadata != state.metadata {
                    let _ = source.send(&SetActorData {
                        entity_runtime_id: other.runtime_id,
                        entity_metadata: state.metadata.clone(),
                        tick: self.tick as u64,
                        ..Default::default()
                    });
                }
                if new || other.view.armour != state.armour {
                    let _ = source.send(&state.armour);
                }
                for (window, hand) in [
                    (constants::WINDOW_ID_INVENTORY, &state.main),
                    (constants::WINDOW_ID_OFF_HAND, &state.off),
                ] {
                    if new && window == constants::WINDOW_ID_INVENTORY {
                        continue;
                    }
                    if new || hand.changed {
                        let _ = source.send(&MobEquipment {
                            entity_runtime_id: other.runtime_id,
                            window_id: window as u8,
                            new_item: hand.stack.instance(),
                            ..Default::default()
                        });
                    }
                }
            }
            for &runtime in source.view.visible.difference(&visible) {
                let _ = source.send(&RemoveActor {
                    entity_unique_id: runtime as i64,
                });
            }
            visibility.insert(id, visible);
        }
        for (id, mut update) in snapshots {
            update.visible = visibility.remove(&id).unwrap_or_default();
            if let Some(p) = self.players.get_mut(&id) {
                p.view = update;
            }
        }
    }
}
