use super::Difficulty;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Definition {
    pub identifier: &'static str,
    pub width: f64,
    pub height: f64,
    pub eye_height: f64,
    pub health: f64,
    pub speed: f64,
    pub attack_damage: f64,
    pub follow_range: f64,
}

macro_rules! definitions {
    ($($kind:ident => ($name:literal, $w:literal,$h:literal,$eye:literal,$hp:literal,$speed:literal,$damage:literal,$range:literal)),+ $(,)?) => {
        #[derive(Debug,Clone,Copy,PartialEq,Eq,Hash,Serialize,Deserialize)]
        pub enum MobKind { $($kind,)+ }
        impl MobKind {
            pub const ALL:&'static [Self] = &[$(Self::$kind,)+];
            pub const fn definition(self) -> Definition {
                match self {
                    $(Self::$kind => Definition {
                       identifier:concat!("minecraft:",$name), width:$w, height:$h, eye_height:$eye, health:$hp, speed:$speed, attack_damage:$damage, follow_range:$range,
                    },)+
                }
            }
        }
    }
}
definitions! {
    Zombie => ("zombie",0.6,1.9,1.62,20.,0.23,3.,35.),
    Skeleton => ("skeleton",0.6,1.9,1.62,20.,0.25,2.,16.),
    Spider => ("spider",1.4,0.9,0.65,16.,0.3,2.,16.),
    CaveSpider => ("cave_spider",0.7,0.5,0.45,12.,0.3,2.,16.),
    Creeper => ("creeper",0.6,1.8,1.6,20.,0.2,0.,16.),
    Enderman => ("enderman",0.6,2.9,2.55,40.,0.3,7.,64.),
    Evoker => ("evocation_illager",0.6,1.95,1.62,24.,0.5,0.,12.),
    Blaze => ("blaze",0.5,1.8,1.5,20.,0.23,6.,48.),
    Ghast => ("ghast",4.0,4.0,2.6,10.,0.03,0.,64.),
    Slime => ("slime",2.08,2.08,1.3,16.,0.6,4.,16.),
    MagmaCube => ("magma_cube",2.08,2.08,1.3,16.,0.75,6.,16.),
    Cow => ("cow",0.9,1.3,1.3,10.,0.25,0.,16.),
    Pig => ("pig",0.9,0.9,0.8,10.,0.25,0.,16.),
    Chicken => ("chicken",0.6,0.8,0.7,4.,0.25,0.,16.),
    Sheep => ("sheep",0.9,1.3,1.2,8.,0.25,0.,16.),
}

impl MobKind {
    pub fn from_identifier(name: &str) -> Option<Self> {
        if name == "minecraft:evoker" {
            return Some(Self::Evoker);
        }
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.definition().identifier == name)
    }

    pub fn spawn_egg(self) -> String {
        if self == Self::Evoker {
            "minecraft:evoker_spawn_egg".into()
        } else {
            format!("{}_spawn_egg", self.definition().identifier)
        }
    }

    pub fn is_monster(self) -> bool {
        !matches!(self, Self::Cow | Self::Pig | Self::Chicken | Self::Sheep)
    }

    pub fn fire_immune(self) -> bool {
        matches!(self, Self::Blaze | Self::Ghast | Self::MagmaCube)
    }

    pub fn is_slime(self) -> bool {
        matches!(self, Self::Slime | Self::MagmaCube)
    }

    pub fn eats(self, item: &str) -> bool {
        let item = item.strip_prefix("minecraft:").unwrap_or(item);
        match self {
            Self::Cow | Self::Sheep => item == "wheat",
            Self::Pig => matches!(item, "beetroot" | "carrot" | "potato"),
            Self::Chicken => matches!(
                item,
                "wheat_seeds" | "beetroot_seeds" | "melon_seeds" | "pumpkin_seeds"
            ),
            _ => false,
        }
    }

    pub fn attack_damage(self, variant: u8, difficulty: Difficulty) -> f64 {
        let base = match (self, variant) {
            (Self::Slime, 1) => 0.,
            (Self::Slime, 2) => 2.,
            (Self::MagmaCube, 1) => 3.,
            (Self::MagmaCube, 2) => 4.,
            _ => self.definition().attack_damage,
        };
        match difficulty {
            Difficulty::Peaceful => 0.,
            Difficulty::Easy if base > 2. => base / 2. + 1.,
            Difficulty::Hard => base * 1.5,
            _ => base,
        }
    }
}
