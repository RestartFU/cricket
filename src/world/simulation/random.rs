use super::*;

impl Simulation {
    pub fn random_tick(
        &mut self,
        world: &mut impl BlockAccess,
        pos: BlockPos,
        rng: &mut impl rand::Rng,
    ) {
        let id = world.get(pos);
        let Some(block) = world.registry().state(id) else {
            return;
        };
        let material = block.name.clone();
        let replacement = match material.as_str() {
            "minecraft:lit_redstone_ore" => world.registry().block_id("minecraft:redstone_ore"),
            "minecraft:lit_deepslate_redstone_ore" => world
                .registry()
                .block_id("minecraft:deepslate_redstone_ore"),
            "minecraft:ice" if neighbours(pos, self.dim).any(|p| world.block_light(p) > 11) => {
                if self.dim.water_evaporates() {
                    Some(world.registry().air())
                } else {
                    Liquid::source(LiquidKind::Water).id(world.registry())
                }
            }
            "minecraft:nether_wart" if integer(block, "age") < 3 && rng.random_bool(0.1) => {
                increment(world, pos, "age")
            }
            "minecraft:cocoa" if integer(block, "age") < 2 && rng.random_range(0..5) == 0 => {
                increment(world, pos, "age")
            }
            "minecraft:farmland" => farmland(world, pos),
            "minecraft:grass_block" | "minecraft:grass" | "minecraft:mycelium" => {
                let min = if material == "minecraft:mycelium" {
                    -2
                } else {
                    -3
                };
                self.spread_dirt(world, pos, id, min, rng);
                None
            }
            "minecraft:wheat" | "minecraft:carrots" | "minecraft:potatoes"
            | "minecraft:beetroot" => {
                if world.light(pos) < 8 {
                    Some(world.registry().air())
                } else if integer(block, "growth") < 7
                    && (material != "minecraft:beetroot" || rng.random_range(0..3) > 0)
                    && rng.random::<f64>() <= growth_chance(world, pos, &material)
                {
                    increment(world, pos, "growth")
                } else {
                    None
                }
            }
            "minecraft:kelp"
                if rng.random_range(0..100) < 15 && integer(block, "kelp_age") < 25 =>
            {
                let above = Face::Up.side(pos);
                let next = integer(block, "kelp_age") + 1;
                let above_id = world.get(above);
                if Liquid::from_id(world.registry(), above_id)
                    .is_some_and(|l| l.kind == LiquidKind::Water)
                    && let Some(kelp) = with_value(world, pos, "kelp_age", next)
                    && let Some(water) = Liquid::source(LiquidKind::Water).id(world.registry())
                {
                    self.replace(world, above, kelp);
                    world.set_secondary(above, water);
                    self.invalidate(world, above);
                }
                None
            }
            "minecraft:reeds" | "minecraft:cactus" => self.grow_column(world, pos, &material),
            _ => None,
        };
        if let Some(id) = replacement {
            self.replace(world, pos, id);
        }
    }

    fn grow_column(
        &mut self,
        world: &mut impl BlockAccess,
        pos: BlockPos,
        material: &str,
    ) -> Option<u32> {
        let mut base = pos;
        while base[1] > self.dim.min_y() && name(world, Face::Down.side(base)) == material {
            base = Face::Down.side(base);
        }
        let soil = Face::Down.side(base);
        if material == "minecraft:reeds"
            && (!matches!(
                name(world, soil),
                "minecraft:grass_block"
                    | "minecraft:grass"
                    | "minecraft:dirt"
                    | "minecraft:coarse_dirt"
                    | "minecraft:sand"
                    | "minecraft:red_sand"
                    | "minecraft:podzol"
                    | "minecraft:mud"
                    | "minecraft:moss_block"
            ) || !HORIZONTAL
                .into_iter()
                .any(|face| is_water(world, face.side(soil))))
        {
            return Some(world.registry().air());
        }
        if integer(state(world, pos)?, "age") < 15 {
            return increment(world, pos, "age");
        }
        let fresh = with_value(world, pos, "age", 0)?;
        if base == pos
            && (material != "minecraft:cactus"
                || matches!(name(world, soil), "minecraft:sand" | "minecraft:red_sand"))
        {
            let mut p = pos;
            for _ in 0..2 {
                p = Face::Up.side(p);
                if world.get(p) == world.registry().air() {
                    self.replace(world, p, fresh);
                    break;
                }
                if name(world, p) != material {
                    break;
                }
            }
        }
        Some(fresh)
    }

    fn spread_dirt(
        &mut self,
        world: &mut impl BlockAccess,
        pos: BlockPos,
        block: u32,
        min_y: i32,
        rng: &mut impl rand::Rng,
    ) {
        let Some(dirt) = world.registry().block_id("minecraft:dirt") else {
            return;
        };
        let light = world.light(Face::Up.side(pos));
        if light < 4 {
            self.replace(world, pos, dirt);
        }
        if light < 9 {
            return;
        }
        let mut bits = rng.next_u32();
        for _ in 0..4 {
            let dx = (bits % 3) as i32 - 1;
            let dy = ((bits >> 2) % 5) as i32 + min_y;
            let dz = ((bits >> 5) % 3) as i32 - 1;
            bits >>= 7;
            let p = [
                pos[0].wrapping_add(dx),
                pos[1] + dy,
                pos[2].wrapping_add(dz),
            ];
            if world.light(Face::Up.side(p)) >= 4 && world.get(p) == dirt {
                self.replace(world, p, block);
            }
        }
    }
}

fn is_water(world: &mut impl BlockAccess, pos: BlockPos) -> bool {
    Liquid::at(world, pos).is_some_and(|l| l.kind == LiquidKind::Water)
}

fn farmland(world: &mut impl BlockAccess, [x, y, z]: BlockPos) -> Option<u32> {
    let pos = [x, y, z];
    let current = integer(state(world, pos)?, "moisturized_amount");
    let wet = super::super::range_3d(
        [x.saturating_sub(4), y, z.saturating_sub(4)],
        [x.saturating_add(4), y + 1, z.saturating_add(4)],
    )
    .any(|p| is_water(world, p));
    if wet || current > 0 {
        return with_value(
            world,
            pos,
            "moisturized_amount",
            if wet { 7 } else { current - 1 },
        );
    }
    if matches!(
        name(world, Face::Up.side(pos)),
        "minecraft:wheat"
            | "minecraft:carrots"
            | "minecraft:potatoes"
            | "minecraft:beetroot"
            | "minecraft:melon_stem"
            | "minecraft:pumpkin_stem"
    ) {
        return None;
    }
    world.registry().block_id("minecraft:dirt")
}

fn growth_chance(world: &mut impl BlockAccess, [x, y, z]: BlockPos, crop: &str) -> f64 {
    let mut score = 0.;
    let mut east_west = false;
    let mut north_south = false;
    let mut diagonal = false;
    for dx in -1..=1 {
        for dz in -1..=1 {
            let p = [x.wrapping_add(dx), y, z.wrapping_add(dz)];
            if let Some(soil) =
                state(world, Face::Down.side(p)).filter(|s| s.name == "minecraft:farmland")
            {
                let points = if integer(soil, "moisturized_amount") > 0 {
                    4.
                } else {
                    2.
                };
                score += if dx == 0 && dz == 0 {
                    points
                } else {
                    (points - 1.) / 4.
                };
            }
            if name(world, p) == crop {
                east_west |= dx != 0 && dz == 0;
                north_south |= dz != 0 && dx == 0;
                diagonal |= dx != 0 && dz != 0;
            }
        }
    }
    if diagonal || (east_west && north_south) {
        score /= 2.;
    }
    1. / (25. / score + 1.)
}

fn with_value(world: &mut impl BlockAccess, pos: BlockPos, key: &str, n: i32) -> Option<u32> {
    updated_id(world, pos, |s| {
        s.properties.insert(key.into(), Value::Int(n));
    })
}
fn increment(world: &mut impl BlockAccess, pos: BlockPos, key: &str) -> Option<u32> {
    let n = integer(state(world, pos)?, key);
    with_value(world, pos, key, n + 1)
}
