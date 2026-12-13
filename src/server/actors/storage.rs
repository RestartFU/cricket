use super::*;
use crate::storage::actors::Actor as SavedActor;
use rustytunnel::nbt::Compound;

type Location = (i32, ChunkPos);

#[derive(Default)]
pub(super) struct Persistence {
    loaded: HashSet<Location>,
    saved: HashMap<u64, (Location, SavedActor)>,
}

impl Server {
    pub(super) fn load_actors(&mut self) {
        let mut pending = Vec::new();
        let mut loaded = HashSet::with_capacity(self.actors.persistence.loaded.len());
        for player in self.players.values() {
            let dim = player.data.dimension;
            for &chunk in &player.loaded {
                if !loaded.insert((dim, chunk))
                    || self.actors.persistence.loaded.contains(&(dim, chunk))
                {
                    continue;
                }
                let Some(level) = self.worlds.get_mut(&dim) else {
                    continue;
                };
                let Ok(records) = level.actors(chunk) else {
                    loaded.remove(&(dim, chunk));
                    continue;
                };
                for record in records {
                    if let Some(actor) = decode(record, dim, &self.resources.registry) {
                        pending.push(((dim, chunk), actor, record.clone()));
                    }
                }
            }
        }
        self.actors.persistence.loaded = loaded;
        self.import_actors(pending);
    }
    fn import_actors(&mut self, pending: Vec<(Location, Actor, SavedActor)>) {
        if pending.is_empty() {
            return;
        }
        let mut known: HashSet<_> = self
            .actors
            .persistence
            .saved
            .values()
            .map(|(_, old)| old.id)
            .collect();
        for (location, actor, record) in pending {
            if !known.insert(record.id) {
                continue;
            }
            let id = self.spawn_actor(actor);
            if matches!(record.data.get("isCreative"), Some(Value::Byte(1)))
                || matches!(record.data.get("player"), Some(Value::Byte(0)))
            {
                self.actors.spent_arrows.insert(id);
            }
            self.actors.persistence.saved.insert(id, (location, record));
        }
    }
    pub(in crate::server) fn save_actors(&mut self) -> Result<()> {
        let Some(db) = &self.resources.world_db else {
            return Ok(());
        };
        let stored = &mut self.actors.persistence.saved;
        let removed: Vec<_> = stored
            .keys()
            .copied()
            .filter(|id| !self.actors.active.contains_key(id))
            .collect();
        for id in removed {
            let ((dimension, chunk), record) = &stored[&id];
            let level = self
                .worlds
                .get_mut(dimension)
                .context("missing actor dimension")?;
            level.actors_mut(*chunk)?.retain(|a| a.id != record.id);
            stored.remove(&id);
        }
        for (&runtime, actor) in &self.actors.active {
            if matches!(actor.kind, ActorKind::Fang { .. }) {
                continue;
            }
            let location = (actor.dimension, chunk_pos(block_pos(actor.body().position)));
            let (previous, mut record) = stored.get(&runtime).cloned().unwrap_or_else(|| {
                (
                    location,
                    SavedActor {
                        id: rand::random::<i64>() & i64::MAX,
                        data: Compound::new(),
                    },
                )
            });
            encode(
                &mut record.data,
                actor,
                &self.resources.registry,
                self.actors.spent_arrows.contains(&runtime),
            )?;
            if previous != location {
                let from = self
                    .worlds
                    .get(&previous.0)
                    .context("missing source dimension")?
                    .dimension;
                let to = self
                    .worlds
                    .get(&location.0)
                    .context("missing destination dimension")?
                    .dimension;
                if !db
                    .actors(previous.1, from)?
                    .iter()
                    .any(|a| a.id == record.id)
                {
                    self.worlds
                        .get_mut(&previous.0)
                        .context("missing actor source")?
                        .save()?;
                }
                db.move_actor((previous.1, from), (location.1, to), record.id)?;
                self.worlds
                    .get_mut(&previous.0)
                    .unwrap()
                    .actors_mut(previous.1)?
                    .retain(|a| a.id != record.id);
            } else if stored.get(&runtime).is_some_and(|(_, old)| old == &record) {
                continue;
            }
            let world = self
                .worlds
                .get_mut(&location.0)
                .context("missing actor dimension")?;
            let column = world.actors_mut(location.1)?;
            if let Some(saved) = column.iter_mut().find(|a| a.id == record.id) {
                saved.clone_from(&record);
            } else {
                column.push(record.clone());
            }
            stored.insert(runtime, (location, record));
        }
        if self.tick > 0 && self.tick % 1200 == 0 {
            let active = &mut self.actors.active;
            let arrows = &mut self.actors.spent_arrows;
            let loaded = &self.actors.persistence.loaded;
            stored.retain(|id, (location, _)| {
                if loaded.contains(location) {
                    return true;
                }
                active.remove(id);
                arrows.remove(id);
                false
            });
        }
        Ok(())
    }
}

fn vector(data: &Compound, name: &str) -> Option<[f64; 3]> {
    let Value::List(list) = data.get(name)? else {
        return None;
    };
    let mut result = [0.; 3];
    if list.len() != 3 {
        return None;
    }
    for (n, value) in result.iter_mut().zip(list) {
        *n = match value {
            Value::Float(v) => f64::from(*v),
            Value::Double(v) => *v,
            _ => return None,
        };
        if !n.is_finite() {
            return None;
        }
    }
    Some(result)
}
fn decode(saved: &SavedActor, dimension: i32, registry: &Registry) -> Option<Actor> {
    let data = &saved.data;
    let Value::String(identifier) = data.get("identifier")? else {
        return None;
    };
    let position = vector(data, "Pos")?;
    let velocity = vector(data, "Motion").unwrap_or_default();
    if position.iter().any(|v| v.abs() > 30_000_000.) || velocity.iter().any(|v| v.abs() > 1024.) {
        return None;
    }
    let integer = |name: &str| match data.get(name) {
        Some(Value::Byte(v)) => i32::from(*v),
        Some(Value::Short(v)) => i32::from(*v),
        Some(Value::Int(v)) => *v,
        Some(Value::Long(v)) => *v as i32,
        _ => 0,
    };
    let float = |name: &str, default: f64| match data.get(name) {
        Some(Value::Float(v)) if v.is_finite() => f64::from(*v),
        _ => default,
    };
    let age = integer("Age").max(0) as u32;
    let (yaw, pitch) = (float("Yaw", 0.), float("Pitch", 0.));
    let kind = if let Some(kind) = MobKind::from_identifier(identifier) {
        let mut m = Mob::new(kind, position);
        if kind.is_slime() {
            m.set_slime_size(integer("Variant") as u8);
        } else {
            m.variant = integer("Variant") as u8;
        }
        let max = m.living.health.max();
        m.living.health = crate::entity::Health::new(float("Health", max).max(0.), max);
        m.living.on_fire_ticks = integer("Fire").max(0) as u32;
        if data.contains_key("Air") {
            m.living.air_ticks = integer("Air");
        }
        m.persistent = integer("Persistent") != 0;
        m.from_spawner = integer("SpawnedByMobSpawner") != 0;
        m.charged = integer("IsPowered") != 0;
        m.sheared = integer("Sheared") != 0;
        m.colour = integer("Color") as u8;
        m.set_stack_size(integer("StackSize").max(1) as u32);
        m.love_ticks = integer("InLove") as u16;
        m.breed_cooldown = integer("BreedCooldown") as u16;
        m.egg_ticks = integer("EggLayTime") as u16;
        m.death_ticks = integer("DeathTime") as u8;
        m.body.fall_distance = float("FallDistance", 0.);
        if !kind.is_monster() {
            let age = integer("Age");
            m.set_baby(age < 0 || integer("IsBaby") != 0);
            if age != 0 {
                m.age = age;
            }
        }
        if let Some(Value::String(name)) = data.get("NameTag") {
            m.name.clone_from(name);
        }
        m.yaw = yaw;
        m.pitch = pitch;
        m.body.velocity = velocity;
        ActorKind::Mob(Box::new(m))
    } else {
        match identifier.as_str() {
            "minecraft:item" => {
                let Value::Compound(stack) = data.get("Item")? else {
                    return None;
                };
                let stack = Stack::from_disk_nbt(registry, stack.clone()).ok()?;
                if stack.is_empty() {
                    return None;
                }
                let mut item = ItemEntity::new(position, stack);
                item.body.velocity = velocity;
                item.age = age;
                if let Some(Value::String(id)) = data.get("dragonfly:owner") {
                    item.owner = Uuid::parse_str(id).ok();
                }
                if data.contains_key("PickupDelay") {
                    item.pickup_delay = integer("PickupDelay") as u16;
                }
                if integer("Health") > 0 {
                    item.health = integer("Health") as i16;
                }
                ActorKind::Item(item)
            }
            "minecraft:tnt" => {
                let mut tnt =
                    PrimedTnt::new(position, integer("Fuse").max(0) as u32, &mut rand::rng());
                tnt.body.velocity = velocity;
                ActorKind::Tnt(tnt)
            }
            "minecraft:xp_orb" => {
                let mut orb =
                    ExperienceOrb::new(position, integer("Value").max(1) as u32, &mut rand::rng());
                orb.body.velocity = velocity;
                orb.age = age;
                ActorKind::Orb(orb)
            }
            "minecraft:area_effect_cloud" => {
                let mut cloud =
                    AreaEffectCloud::new(position, potion_effects(integer("PotionId") as u8));
                cloud.age = age;
                cloud.radius = float("Radius", 3.);
                cloud.radius_per_tick = float("RadiusPerTick", -0.005);
                cloud.radius_on_use = float("RadiusOnUse", -0.5);
                cloud.duration = integer("Duration");
                cloud.duration_on_use = integer("DurationOnUse");
                cloud.reapplication_delay = integer("ReapplicationDelay").max(0) as u32;
                ActorKind::Cloud(cloud)
            }
            other => {
                let kind = match other {
                    "minecraft:arrow" => ProjectileKind::Arrow,
                    "minecraft:snowball" => ProjectileKind::Snowball,
                    "minecraft:egg" => ProjectileKind::Egg,
                    "minecraft:ender_pearl" => ProjectileKind::EnderPearl,
                    "minecraft:xp_bottle" => ProjectileKind::BottleOfEnchanting,
                    "minecraft:splash_potion" => ProjectileKind::SplashPotion,
                    "minecraft:lingering_potion" => ProjectileKind::LingeringPotion,
                    "minecraft:fireball" => ProjectileKind::Fireball,
                    "minecraft:small_fireball" => ProjectileKind::SmallFireball,
                    _ => return None,
                };
                let mut p = Projectile::new(kind, position, velocity, None);
                p.yaw = yaw;
                p.pitch = pitch;
                p.age = age;
                p.base_damage = float("Damage", p.base_damage);
                p.critical = integer("crit") != 0;
                p.piercing = integer("PierceLevel") as u8;
                p.potion_id = if kind == ProjectileKind::Arrow {
                    integer("auxValue").saturating_sub(1).max(0) as u8
                } else {
                    integer("PotionId") as u8
                };
                if let Some(Value::IntArray(v)) = data.get("StuckToBlockPos") {
                    p.attached = v.as_slice().try_into().ok();
                }
                ActorKind::Projectile(p)
            }
        }
    };
    Some(Actor { dimension, kind })
}

fn encode(data: &mut Compound, actor: &Actor, registry: &Registry, spent: bool) -> Result<()> {
    let vec = |v: [f64; 3]| Value::List(v.map(|n| Value::Float(n as f32)).to_vec());
    let body = actor.body();
    data.insert(
        "identifier".into(),
        Value::String(actor.identifier().into()),
    );
    data.insert("Pos".into(), vec(body.position));
    data.insert("Motion".into(), vec(body.velocity));
    let mut age = 0;
    match &actor.kind {
        ActorKind::Mob(m) => {
            let current = Value::Float(m.living.health.current() as f32);
            let max = Value::Float(m.living.health.max() as f32);
            let attributes = data
                .entry("Attributes".into())
                .or_insert_with(|| Value::List(Vec::new()));
            if let Value::List(attrs) = attributes {
                attrs.retain(|a|!matches!(a,Value::Compound(c) if matches!(c.get("Name"),Some(Value::String(name)) if name=="minecraft:health")));
                attrs.push(Value::Compound(Compound::from([
                    ("Name".into(), Value::String("minecraft:health".into())),
                    ("Base".into(), max.clone()),
                    ("Max".into(), max),
                    ("Current".into(), current.clone()),
                    ("Min".into(), Value::Float(0.)),
                ])));
            }
            data.insert("Health".into(), current);
            data.insert("NameTag".into(), Value::String(m.name.clone()));
            data.insert("Yaw".into(), Value::Float(m.yaw as f32));
            data.insert("Pitch".into(), Value::Float(m.pitch as f32));
            data.insert("Air".into(), Value::Short(m.living.air_ticks as i16));
            data.insert("Fire".into(), Value::Short(m.living.on_fire_ticks as i16));
            data.insert(
                "FallDistance".into(),
                Value::Float(m.body.fall_distance as f32),
            );
            data.insert("DeathTime".into(), Value::Short(m.death_ticks.into()));
            data.insert("Variant".into(), Value::Int(m.variant.into()));
            data.insert("Color".into(), Value::Byte(m.colour));
            data.insert("Persistent".into(), Value::Byte(m.persistent.into()));
            data.insert("IsPowered".into(), Value::Byte(m.charged.into()));
            data.insert(
                "SpawnedByMobSpawner".into(),
                Value::Byte(m.from_spawner.into()),
            );
            data.insert("Sheared".into(), Value::Byte(m.sheared.into()));
            data.insert("StackSize".into(), Value::Int(m.stack_size() as i32));
            if !m.kind.is_monster() {
                data.insert("Age".into(), Value::Int(m.age));
                data.insert("IsBaby".into(), Value::Byte(m.baby().into()));
                data.insert("InLove".into(), Value::Int(m.love_ticks.into()));
                data.insert("BreedCooldown".into(), Value::Int(m.breed_cooldown.into()));
                data.insert("EggLayTime".into(), Value::Int(m.egg_ticks.into()));
            }
            return Ok(());
        }
        ActorKind::Item(i) => {
            data.insert("Item".into(), Value::Compound(i.stack.disk_nbt(registry)?));
            data.insert("Health".into(), Value::Short(i.health));
            data.insert("PickupDelay".into(), Value::Long(i64::from(i.pickup_delay)));
            if let Some(owner) = i.owner {
                data.insert("dragonfly:owner".into(), Value::String(owner.to_string()));
            } else {
                data.remove("dragonfly:owner");
            }
            age = i.age;
        }
        ActorKind::Orb(o) => {
            data.insert("Value".into(), Value::Int(o.value as i32));
            age = o.age;
        }
        ActorKind::Tnt(t) => {
            data.insert(
                "Fuse".into(),
                Value::Short(t.fuse.min(i16::MAX as u32) as i16),
            );
        }
        ActorKind::Fang { warmup, .. } => {
            data.insert("Warmup".into(), Value::Int((*warmup).into()));
        }
        ActorKind::Cloud(c) => {
            let potion = (0..=42)
                .find(|&id| potion_effects(id) == c.effects)
                .unwrap_or_default();
            data.insert("PotionId".into(), Value::Int(potion.into()));
            data.insert("Radius".into(), Value::Float(c.radius as f32));
            data.insert(
                "RadiusPerTick".into(),
                Value::Float(c.radius_per_tick as f32),
            );
            data.insert("RadiusOnUse".into(), Value::Float(c.radius_on_use as f32));
            data.insert("Duration".into(), Value::Int(c.duration));
            data.insert("DurationOnUse".into(), Value::Int(c.duration_on_use));
            data.insert(
                "ReapplicationDelay".into(),
                Value::Int(c.reapplication_delay as i32),
            );
            age = c.age;
        }
        ActorKind::Projectile(p) => {
            data.insert("Yaw".into(), Value::Float(p.yaw as f32));
            data.insert("Pitch".into(), Value::Float(p.pitch as f32));
            data.insert("PotionId".into(), Value::Int(p.potion_id.into()));
            if p.kind == ProjectileKind::Arrow {
                data.insert("Damage".into(), Value::Float(p.base_damage as f32));
                data.insert("player".into(), Value::Byte(u8::from(!spent)));
                data.insert("auxValue".into(), Value::Int(i32::from(p.potion_id) + 1));
                data.insert("crit".into(), Value::Byte(p.critical.into()));
                data.insert("PierceLevel".into(), Value::Byte(p.piercing));
                if let Some(cell) = p.attached() {
                    data.insert("StuckToBlockPos".into(), Value::IntArray(cell.to_vec()));
                } else {
                    data.remove("StuckToBlockPos");
                }
            }
            age = p.age;
        }
    }
    data.insert("Age".into(), Value::Short(age.min(i16::MAX as u32) as i16));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustytunnel::nbt::{Encoding, Tag};
    #[tokio::test]
    async fn saved_actor_loaded_once_and_moved_before_first_flush() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("cricket-actors-{}", Uuid::new_v4()));
        let mut cfg = Config::offline_local();
        cfg.world.folder = folder.clone();
        cfg.world.save_data = true;
        let mut server = Server::bind(cfg).await?;
        let id = server
            .spawn_mob(0, MobKind::Sheep, [1.5, 12., 1.5], SpawnRoute::SpawnEgg)
            .unwrap();
        server.save_actors()?;
        let original = server.worlds.get_mut(&0).unwrap().actors([0, 0])?[0].clone();
        let restored = decode(&original, 0, server.registry()).unwrap();
        server.import_actors(vec![((0, [0, 0]), restored, original.clone())]);
        assert_eq!(server.actors.len(), 1);
        let ActorKind::Mob(mob) = &mut server.actors.get_mut(id).unwrap().kind else {
            panic!()
        };
        mob.body.position[0] = 18.5;
        server.tick = 1200;
        server.save_actors()?;
        assert!(server.actors.is_empty());
        server.worlds.get_mut(&0).unwrap().save()?;
        let db = server.resources.world_db.as_ref().unwrap();
        assert!(db.actors([0, 0], Dimension::Overworld)?.is_empty());
        let records = db.actors([1, 0], Dimension::Overworld)?;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id, original.id);
        assert_eq!(vector(&records[0].data, "Pos"), Some([18.5, 12., 1.5]));
        server.listener.close();
        drop(server);
        std::fs::remove_dir_all(folder)?;
        Ok(())
    }

    #[test]
    fn entity_records_round_trip_through_little_endian_nbt() -> Result<()> {
        let registry = Registry::vanilla()?;
        let pos = [-24.25, 66.5, 7.125];
        let mut mob = Mob::new(MobKind::Sheep, pos);
        mob.colour = 9;
        mob.set_baby(true);
        mob.name = "Jasper".into();
        mob.living.health.add(-3.);
        let mut item = ItemEntity::new(pos, Stack::new(&registry, "stone", 6)?);
        item.owner = Some(Uuid::from_u128(13));
        let mut arrow = Projectile::new(ProjectileKind::Arrow, pos, [0.; 3], None);
        arrow.attached = Some([-25, 66, 7]);
        for kind in [
            ActorKind::Mob(Box::new(mob)),
            ActorKind::Item(item),
            ActorKind::Projectile(arrow),
        ] {
            let actor = Actor { dimension: 0, kind };
            let mut data = Compound::new();
            data.insert("extra".into(), Value::Long(19));
            encode(&mut data, &actor, &registry, false)?;
            let mut bytes = Vec::new();
            Tag::new(Value::Compound(data)).write(&mut bytes, Encoding::LittleEndian)?;
            let Value::Compound(data) =
                Tag::read(&mut bytes.as_slice(), Encoding::LittleEndian)?.value
            else {
                panic!()
            };
            let record = SavedActor { id: 41, data };
            let restored = decode(&record, 0, &registry).unwrap();
            assert_eq!(restored.identifier(), actor.identifier());
            assert_eq!(restored.body().position, pos);
            assert_eq!(record.data["extra"], Value::Long(19));
            match restored.kind {
                ActorKind::Mob(m) => {
                    assert_eq!(m.name, "Jasper");
                    assert!(m.baby());
                    assert_eq!(m.living.health.current(), 5.);
                    assert_eq!(m.colour, 9);
                }
                ActorKind::Item(i) => {
                    assert_eq!(i.stack.count(), 6);
                    assert_eq!(i.owner, Some(Uuid::from_u128(13)));
                }
                ActorKind::Projectile(p) => assert_eq!(p.attached(), Some([-25, 66, 7])),
                _ => panic!(),
            }
        }
        Ok(())
    }
}
