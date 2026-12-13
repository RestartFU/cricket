use super::Stack;
use rustytunnel::nbt::Value;

#[derive(Clone, Copy, Debug)]
pub struct Armour {
    pub points: f64,
    pub toughness: f64,
    pub knockback_resistance: f64,
    pub durability: i32,
    pub enchantment_value: u8,
}

impl Armour {
    fn lookup(key: &str) -> Option<Self> {
        if key == "turtle_helmet" {
            return Some(Self {
                points: 2.,
                toughness: 0.,
                knockback_resistance: 0.,
                durability: 276,
                enchantment_value: 9,
            });
        }
        let (tier, piece) = key.split_once('_')?;
        let slot = match piece {
            "helmet" => 0,
            "chestplate" => 1,
            "leggings" => 2,
            "boots" => 3,
            _ => return None,
        };
        let (points, base_durability, enchantment_value) = match tier {
            "leather" => ([1, 3, 2, 1], 5, 15),
            "copper" => ([2, 4, 3, 1], 11, 8),
            "golden" => ([2, 5, 3, 1], 7, 25),
            "chainmail" => ([2, 5, 4, 1], 15, 12),
            "iron" => ([2, 6, 5, 2], 15, 9),
            "diamond" => ([3, 8, 6, 3], 33, 10),
            "netherite" => ([3, 8, 6, 3], 37, 15),
            _ => return None,
        };
        Some(Self {
            points: f64::from(points[slot]),
            toughness: match tier {
                "diamond" => 2.,
                "netherite" => 3.,
                _ => 0.,
            },
            knockback_resistance: if tier == "netherite" { 0.1 } else { 0. },
            durability: base_durability * [11, 16, 15, 13][slot],
            enchantment_value,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ToolProperties {
    pub durability: i32,
    pub enchantment_value: u8,
    pub attack_damage: f64,
    pub harvest_level: u8,
    pub efficiency: f64,
}

impl ToolProperties {
    fn lookup(key: &str) -> Option<Self> {
        let (tier, kind) = key.split_once('_')?;
        let (harvest_level, durability, speed, damage, enchantment_value) = match tier {
            "wooden" => (1, 59, 2., 1., 15),
            "golden" => (1, 32, 12., 1., 22),
            "stone" => (2, 131, 4., 2., 5),
            "copper" => (2, 190, 5., 2., 13),
            "iron" => (3, 250, 6., 3., 14),
            "diamond" => (4, 1561, 8., 4., 10),
            "netherite" => (4, 2031, 9., 5., 15),
            _ => return None,
        };
        let bonus = match kind {
            "sword" => 3.,
            "axe" => 2.,
            "pickaxe" | "hoe" => 1.,
            "shovel" => 0.,
            _ => return None,
        };
        Some(Self {
            durability,
            enchantment_value,
            attack_damage: damage + bonus + 1.,
            harvest_level,
            efficiency: if kind == "sword" { 1.5 } else { speed },
        })
    }
}

impl Stack {
    pub(super) fn vanilla_key(&self) -> &str {
        self.name().strip_prefix("minecraft:").unwrap_or_default()
    }

    pub fn armour(&self) -> Option<Armour> {
        Armour::lookup(self.vanilla_key())
    }
    pub fn tool(&self) -> Option<ToolProperties> {
        ToolProperties::lookup(self.vanilla_key())
    }

    pub fn attack_damage(&self) -> f64 {
        self.tool().map_or(1., |t| t.attack_damage)
    }
    pub fn defence_points(&self) -> f64 {
        self.armour().map_or(0., |a| a.points)
    }
    pub fn toughness(&self) -> f64 {
        self.armour().map_or(0., |a| a.toughness)
    }
    pub fn knockback_resistance(&self) -> f64 {
        self.armour().map_or(0., |a| a.knockback_resistance)
    }

    pub fn max_durability(&self) -> Option<i32> {
        match self.vanilla_key() {
            "bow" => Some(385),
            "crossbow" => Some(464),
            "elytra" => Some(433),
            "fishing_rod" => Some(384),
            "flint_and_steel" => Some(65),
            "shears" => Some(238),
            "shield" => Some(336),
            _ => self
                .tool()
                .map(|t| t.durability)
                .or_else(|| self.armour().map(|a| a.durability)),
        }
    }

    pub fn durability(&self) -> Option<i32> {
        self.max_durability()
            .map(|max| max.saturating_sub(self.damage()).clamp(0, max))
    }

    pub fn unbreakable(&self) -> bool {
        matches!(
            self.nbt().get("Unbreakable"),
            Some(Value::Byte(1) | Value::Bool(true))
        )
    }

    pub fn with_unbreakable(mut self, value: bool) -> Self {
        if value && self.max_durability().is_some() {
            self.item
                .nbt_data
                .insert("Unbreakable".into(), Value::Byte(1));
        } else {
            self.item.nbt_data.remove("Unbreakable");
        }
        self
    }

    pub fn apply_damage(&mut self, amount: i32) {
        let Some(max) = self.max_durability() else {
            return;
        };
        if self.unbreakable() {
            return;
        }
        let damage = self.damage().saturating_add(amount).max(0);
        if damage >= max {
            if self.vanilla_key() != "elytra" {
                *self = Self::default();
            }
        } else if damage == 0 {
            self.item.nbt_data.remove("Damage");
        } else {
            self.item
                .nbt_data
                .insert("Damage".into(), Value::Int(damage));
        }
    }
}
