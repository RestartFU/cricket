use super::*;
use crate::item::Stack;
use rand::Rng;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DropItem {
    name: String,
    meta: i16,
    count: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Rule {
    #[serde(rename = "XP")]
    xp: [u32; 2],
    kind: String,
    normal: Vec<DropItem>,
    silk: Vec<DropItem>,
}

#[derive(Default, Debug)]
pub struct Drops {
    pub stacks: Vec<Stack>,
    pub experience: u32,
}

static TABLE: LazyLock<HashMap<u32, Rule>> = LazyLock::new(|| {
    serde_json::from_reader(GzDecoder::new(
        &include_bytes!("../../data/drops.json.gz")[..],
    ))
    .expect("invalid block drops")
});

impl DropItem {
    fn stack(&self, registry: &Registry, count: u16) -> Result<Stack> {
        Ok(Stack::new(registry, &self.name, count)?.with_metadata(self.meta as u32))
    }
}
fn binomial(fortune: u16, rng: &mut impl Rng) -> u16 {
    (0..3 + fortune)
        .map(|_| u16::from(rng.random_range(0..15) < 8))
        .sum()
}

impl Properties {
    pub fn drops(&self, registry: &Registry, held: &Stack, rng: &mut impl Rng) -> Result<Drops> {
        let tool = Tool::named(held.name());
        if !self.harvestable(tool) {
            return Ok(Drops::default());
        }
        let Some(rule) = TABLE.get(&self.network_hash) else {
            return Ok(Drops::default());
        };
        let silk = held.enchantment(16) > 0;
        let fortune = held.enchantment(18).min(255);
        let shears = held.name() == "minecraft:shears";
        let [min, max] = rule.xp;
        let xp = if silk || max == 0 {
            0
        } else {
            rng.random_range(min..=max)
        };
        let mut stacks = Vec::new();
        let mut add = |name: &str, n: u16| -> Result<()> {
            if n > 0 {
                stacks.push(Stack::new(registry, name, n)?)
            }
            Ok(())
        };
        let f = usize::from(fortune.min(3));
        let first = || rule.normal.first().context("drop entry missing");
        match rule.kind.as_str() {
            "web" => {
                if shears {
                    stacks.push(first()?.stack(registry, 1)?)
                } else if held.name().ends_with("_sword") {
                    add("string", 1)?;
                }
            }
            "dead_bush" if !shears => add("stick", rng.random_range(0..=2))?,
            "grass" if !silk && !shears => {
                if rng.random_bool(0.125) {
                    add("wheat_seeds", rng.random_range(1..=1 + 2 * fortune))?;
                }
            }
            "leaves" if !silk && !shears => {
                let name = first()?.name.as_str();
                let chance = if name == "minecraft:jungle_leaves" {
                    [0.025, 0.027777778, 0.03125, 0.041666668]
                } else {
                    [0.05, 0.0625, 0.083333336, 0.1]
                };
                if rng.random_bool([0.02, 0.022222222, 0.025, 0.033333333][f]) {
                    add("stick", rng.random_range(1..=2))?;
                }
                if matches!(name, "minecraft:oak_leaves" | "minecraft:dark_oak_leaves")
                    && rng.random_bool([0.005, 0.005555556, 0.00625, 0.008333333][f])
                {
                    add("apple", 1)?;
                }
                if let Some(sapling) = rule.normal.get(1)
                    && rng.random_bool(chance[f])
                {
                    stacks.insert(0, sapling.stack(registry, 1)?);
                }
            }
            "leaves" => stacks.push(first()?.stack(registry, 1)?),
            "gravel" | "blackstone"
                if !silk
                    && matches!(
                        first()?.name.as_str(),
                        "minecraft:gravel" | "minecraft:gilded_blackstone"
                    )
                    && rng.random_bool([0.1, 1. / 7., 0.25, 1.][f]) =>
            {
                if rule.kind == "gravel" {
                    add("flint", 1)?
                } else {
                    add("gold_nugget", rng.random_range(2..=5))?
                }
            }
            "cocoa" => stacks.push(first()?.stack(registry, rng.random_range(2..=3))?),
            "wart" => {
                stacks.push(first()?.stack(registry, rng.random_range(2..=4 + fortune).min(7))?)
            }
            "potato" | "carrot" => {
                let count = 1 + rng.random_range(0..=fortune) + binomial(fortune, rng);
                add(&first()?.name, count)?;
                if rule.kind == "potato" && rng.random_bool(0.02) {
                    add("poisonous_potato", 1)?;
                }
            }
            "wheat" | "beetroot" => {
                add(&rule.kind, 1)?;
                add(&first()?.name, binomial(fortune, rng))?;
            }
            "ore" | "copper" | "lapis" | "gold" if !silk => {
                let base = match rule.kind.as_str() {
                    "copper" => rng.random_range(2..=5),
                    "lapis" => rng.random_range(4..=9),
                    "gold" => rng.random_range(2..=6),
                    _ => 1,
                };
                let bonus = if fortune > 0 && rng.random_range(0..fortune + 2) >= 2 {
                    rng.random_range(2..=fortune + 1)
                } else {
                    1
                };
                stacks.push(first()?.stack(registry, base * bonus)?);
            }
            "melon" | "redstone" | "glowstone" if !silk => {
                let (lo, hi, cap) = match rule.kind.as_str() {
                    "melon" => (3, 7, 9),
                    "glowstone" => (2, 4, 4),
                    _ => (4, 5, 8),
                };
                stacks
                    .push(first()?.stack(registry, rng.random_range(lo..=hi + fortune).min(cap))?);
            }
            _ => {
                for entry in if silk { &rule.silk } else { &rule.normal } {
                    stacks.push(entry.stack(registry, entry.count)?);
                }
            }
        }
        Ok(Drops {
            stacks,
            experience: xp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Enchantment;
    use rand::{SeedableRng, rngs::StdRng};
    #[test]
    fn tools_silk_and_fortune() -> Result<()> {
        let registry = Registry::vanilla()?;
        let blocks = Blocks::vanilla(&registry)?;
        let lookup = |name: &str| blocks.get(registry.block_id(name).unwrap()).unwrap();
        let ore = lookup("minecraft:diamond_ore");
        let pick = Stack::new(&registry, "diamond_pickaxe", 1)?;
        let mut rng = StdRng::seed_from_u64(21);
        assert!(
            ore.drops(&registry, &Stack::default(), &mut rng)?
                .stacks
                .is_empty()
        );
        let silk = pick
            .clone()
            .with_enchantment(&registry, *Enchantment::by_id(16).unwrap(), 1)?;
        let drop = ore.drops(&registry, &silk, &mut rng)?;
        assert_eq!(drop.experience, 0);
        assert_eq!(drop.stacks[0].name(), "minecraft:diamond_ore");
        assert_eq!(
            lookup("minecraft:stone")
                .drops(&registry, &pick, &mut rng)?
                .stacks[0]
                .name(),
            "minecraft:cobblestone"
        );
        let fortune = pick.with_enchantment(&registry, *Enchantment::by_id(18).unwrap(), 3)?;
        let mut counts = [false; 4];
        for _ in 0..100 {
            let drop = ore.drops(&registry, &fortune, &mut rng)?;
            assert!((3..=7).contains(&drop.experience));
            counts[usize::from(drop.stacks[0].count() - 1)] = true;
        }
        assert!(counts.into_iter().all(|x| x));
        Ok(())
    }
}
