use super::*;
use std::sync::LazyLock;
static BIOMES: LazyLock<Option<Biomes>> = LazyLock::new(|| Biomes::vanilla().ok());

pub(super) fn effective_light(level: &Level, pos: BlockPos) -> u8 {
    let Some(chunk) = level.get_chunk(chunk_pos(pos)) else {
        return 0;
    };
    let mut sky = chunk.sky_light(pos);
    if level.dimension == Dimension::Overworld {
        let mut angle = (level.clock.time.rem_euclid(24000) as f64 / 24000. - 0.25).rem_euclid(1.);
        angle += (1. - ((angle * std::f64::consts::PI).cos() + 1.) / 2. - angle) / 3.;
        let mut brightness = ((angle * std::f64::consts::TAU).cos() * 2. + 0.5).clamp(0., 1.);
        if level.clock.weather.raining {
            brightness *= 11. / 16.;
        }
        if level.clock.weather.thundering {
            brightness *= 11. / 16.;
        }
        sky = sky.saturating_sub(((1. - brightness) * 11.) as u8);
    }
    sky.max(chunk.block_light(pos))
}

impl Server {
    pub(super) fn natural_spawns(&mut self) {
        if self.actors.natural_spawner.is_none() || self.actors.policy.disable_natural_spawning {
            return;
        }
        let mut seen = HashSet::new();
        let mut rng = rand::rng();
        let mut candidates = Vec::new();
        for p in self.players.values() {
            let dim = p.data.dimension;
            let [cx, cz] = p.chunk();
            for x in cx - 4..=cx + 4 {
                for z in cz - 4..=cz + 4 {
                    if seen.insert((dim, x, z))
                        && rng.random_ratio(11, 2000)
                        && p.loaded.contains(&[x, z])
                    {
                        candidates.push((
                            dim,
                            x * 16 + rng.random_range(0..16),
                            z * 16 + rng.random_range(0..16),
                        ));
                    }
                }
            }
        }
        for (dim, x, z) in candidates {
            let mut surface = dim == 0;
            let Some(level) = self.worlds.get(&dim) else {
                continue;
            };
            let Some(chunk) = level.get_chunk(chunk_pos([x, 0, z])) else {
                continue;
            };
            let top = (chunk.highest_block(x, z) + i32::from(surface)).min(level.dimension.max_y());
            let mut locations = Vec::new();
            for y in (level.dimension.min_y() + 1..=top).rev() {
                let cell = [x, y, z];
                if !level.solid(Face::Down.side(cell))
                    || level.solid(cell)
                    || level.solid(Face::Up.side(cell))
                    || level.hazardous(cell, false)
                {
                    continue;
                }
                if !level.liquid(cell) {
                    locations.push((cell, surface));
                }
                surface = false;
            }
            for (cell, surface) in locations {
                self.attempt_spawn(dim, cell, surface, &mut rng);
            }
        }
    }
    fn attempt_spawn(&mut self, dimension: i32, cell: BlockPos, surface: bool, rng: &mut impl Rng) {
        let Some(spawner) = self.actors.natural_spawner.as_ref() else {
            return;
        };
        let level = &self.worlds[&dimension];
        let [cx, cz] = chunk_pos(cell);
        let Some(chunk) = level.get_chunk([cx, cz]) else {
            return;
        };
        let Some(biome) = BIOMES.as_ref().and_then(|b| b.get(chunk.biome(cell))) else {
            return;
        };
        let tags: Vec<_> = biome.tags.iter().map(String::as_str).collect();
        let position = middle(cell);
        let nearest_distance = self
            .players
            .values()
            .filter(|p| p.data.dimension == dimension)
            .map(|p| distance2(p.data.position, position))
            .fold(f64::INFINITY, f64::min)
            .sqrt();
        let site = SpawnSite {
            pos: cell,
            dimension,
            surface,
            light: effective_light(level, cell),
            tags: &tags,
            below: block_name(level, Face::Down.side(cell)).unwrap_or(""),
            difficulty: Difficulty::Normal,
            nearest_distance,
        };
        let mobs = self
            .actors
            .active
            .values()
            .filter_map(|actor| match &actor.kind {
                ActorKind::Mob(mob) if actor.dimension == dimension => Some(mob),
                _ => None,
            });
        let count = mobs
            .clone()
            .filter(|m| !m.persistent)
            .map(|m| m.stack_size() as usize)
            .sum();
        let local = |kind: MobKind| {
            let mut category = 0;
            let mut same = 0;
            for mob in mobs.clone() {
                let [x, z] = chunk_pos(block_pos(mob.body.position));
                if x.abs_diff(cx) > 4 || z.abs_diff(cz) > 4 {
                    continue;
                }
                if mob.kind.is_monster() == kind.is_monster() {
                    category += mob.stack_size() as usize;
                }
                if mob.kind == kind {
                    same += mob.stack_size() as usize;
                }
            }
            (category, same)
        };
        let Some((kind, size)) = spawner.select(site, &self.actors.policy, count, local, rng)
        else {
            return;
        };
        for i in 0..size {
            let mut p = cell;
            if i > 0 {
                p[0] += rng.random_range(-4..=4);
                p[2] += rng.random_range(-4..=4);
            }
            let level = &self.worlds[&dimension];
            if level.solid(p)
                || !level.solid(Face::Down.side(p))
                || level.liquid(p)
                || level.solid(Face::Up.side(p))
            {
                continue;
            }
            let position = middle(p);
            let def = kind.definition();
            let bounds = Body::new(position, def.width, def.height).hit_box();
            if self
                .actors
                .active
                .values()
                .any(|a| a.dimension == dimension && bounds.intersects(a.body().hit_box()))
            {
                continue;
            }
            self.spawn_mob(dimension, kind, position, SpawnRoute::Natural);
        }
    }
}
