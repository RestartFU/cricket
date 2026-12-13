use super::MobKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnRoute {
    Natural,
    Spawner,
    SpawnEgg,
    Breeding,
    Split,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stacking {
    pub radius: f64,
    pub max_size: u32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MobPolicy {
    pub disabled: bool,
    pub disable_monsters: bool,
    pub disable_creatures: bool,
    pub disable_natural_spawning: bool,
    pub disable_spawner_spawning: bool,
    pub disable_spawn_eggs: bool,
    pub disable_breeding: bool,
    pub disable_drops: bool,
    pub disable_griefing: bool,
    pub stacking: Option<Stacking>,
}

impl MobPolicy {
    pub fn dormant(&self, kind: MobKind) -> bool {
        self.disabled
            || if kind.is_monster() {
                self.disable_monsters
            } else {
                self.disable_creatures
            }
    }

    pub fn allows(&self, kind: MobKind, route: SpawnRoute) -> bool {
        !self.dormant(kind)
            && match route {
                SpawnRoute::Natural => !self.disable_natural_spawning,
                SpawnRoute::Spawner => !self.disable_spawner_spawning,
                SpawnRoute::SpawnEgg => !self.disable_spawn_eggs,
                SpawnRoute::Breeding => !self.disable_breeding,
                SpawnRoute::Split => true,
            }
    }
}
