use super::*;
use crate::{
    entity::{Effect, EffectKind, Health, Hunger, Living},
    item::{PlayerInventory, Stack},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustytunnel::login::IdentityData;
use serde_json::{Value as Json, json};
use uuid::Uuid;

pub struct PlayerDb(Db);

#[derive(Clone, Debug)]
pub struct PlayerData {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub game_mode: i32,
    pub dimension: i32,
    pub living: Living,
    pub inventory: PlayerInventory,
    pub extra: Json,
    pub name_tag: Option<String>,
    persistent: std::collections::BTreeMap<String, Vec<u8>>,
}

impl PlayerData {
    pub fn persistent_data(&self, key: &str) -> Option<&[u8]> {
        self.persistent.get(key).map(Vec::as_slice)
    }
    pub fn set_persistent_data(&mut self, key: &str, value: Option<&[u8]>) -> Result<()> {
        ensure!(!key.is_empty(), "empty persistent data key");
        match value {
            Some(bytes) => {
                self.persistent.insert(key.to_owned(), bytes.to_owned());
            }
            None => {
                self.persistent.remove(key);
            }
        }
        Ok(())
    }
    pub fn new(position: [f64; 3], game_mode: i32) -> Self {
        Self {
            position,
            velocity: [0.; 3],
            yaw: 0.,
            pitch: 0.,
            game_mode,
            dimension: 0,
            living: Living::default(),
            inventory: PlayerInventory::default(),
            extra: json!({}),
            name_tag: None,
            persistent: Default::default(),
        }
    }
}

fn read_stack(encoded: &Json, registry: &Registry) -> Result<Stack> {
    if encoded.is_null() || encoded == "" {
        return Ok(Stack::default());
    }
    let data = STANDARD.decode(encoded.as_str().context("expected base64 item")?)?;
    let Value::Compound(tag) = Tag::read(&mut data.as_slice(), Encoding::LittleEndian)?.value
    else {
        bail!("expected saved item")
    };
    Stack::from_disk_nbt(registry, tag)
}
fn write_stack(stack: &Stack, registry: &Registry) -> Result<Json> {
    if stack.is_empty() {
        return Ok(Json::Null);
    }
    let tag = stack.disk_nbt(registry)?;
    let mut bytes = vec![];
    Tag::new(Value::Compound(tag)).write(&mut bytes, Encoding::LittleEndian)?;
    Ok(STANDARD.encode(bytes).into())
}

const ARMOUR: [&str; 4] = ["Helmet", "Chestplate", "Leggings", "Boots"];

impl PlayerDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        fs::create_dir_all(&path)?;
        Ok(Self(Db::open(path, 1)?))
    }
    pub fn load(&self, id: Uuid, registry: &Registry) -> Result<Option<PlayerData>> {
        let Some(bytes) = self.0.get(id.as_bytes())? else {
            return Ok(None);
        };
        let v: Json = serde_json::from_slice(&bytes)?;
        let number = |key: &str| v[key].as_f64().unwrap_or(0.);
        let mut data = PlayerData::new(
            serde_json::from_value(v["Position"].clone())?,
            number("GameMode") as i32,
        );
        data.dimension = number("Dimension") as i32;
        data.yaw = number("Yaw") as f32;
        data.pitch = number("Pitch") as f32;
        data.velocity = serde_json::from_value(v["Velocity"].clone())?;
        if let Some(entries) = v["PersistentData"].as_object() {
            for (key, value) in entries {
                let decoded =
                    STANDARD.decode(value.as_str().context("persistent data must be base64")?)?;
                data.set_persistent_data(key, Some(&decoded))?;
            }
        }
        data.name_tag = v["NameTag"].as_str().map(String::from);
        if let Some(effects) = v["Effects"].as_array() {
            for entry in effects {
                let Some(kind) = entry["ID"]
                    .as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .and_then(EffectKind::by_id)
                else {
                    continue;
                };
                let level = u8::try_from(entry["Level"].as_u64().context("missing effect level")?)?;
                ensure!(level > 0, "zero effect level");
                let mut effect = if entry["Infinite"] == true {
                    Effect::infinite(kind, level)
                } else {
                    let ticks = entry["Duration"].as_u64().unwrap_or_default() / 50_000_000;
                    Effect::new(kind, level, u32::try_from(ticks)?)
                };
                effect.ambient = entry["Ambient"] == true;
                effect.hidden = entry["ParticlesHidden"] == true;
                data.living.add_effect(effect);
            }
        }
        data.living.health = Health::new(number("Health"), number("MaxHealth").max(1.));
        data.living.experience.add(number("Experience") as i64);
        data.living.hunger = Hunger::from_saved(
            number("Hunger") as i32,
            number("SaturationLevel"),
            number("ExhaustionLevel"),
        );
        data.living.air_ticks = number("AirSupply") as i32;
        data.living.max_air_ticks = number("MaxAirSupply") as i32;
        data.living.on_fire_ticks = number("FireTicks") as u32;
        let inv = &v["Inventory"];
        data.inventory.held_slot = inv["MainHandSlot"].as_u64().unwrap_or_default().min(8) as u8;
        for (entries, container) in [
            (&inv["Items"], &mut data.inventory.main),
            (&v["EnderChestInventory"], &mut data.inventory.ender_chest),
        ] {
            if let Some(items) = entries.as_array() {
                for entry in items {
                    let slot =
                        usize::try_from(entry["Slot"].as_u64().context("missing item slot")?)?;
                    container.set_item(slot, read_stack(&entry["Item"], registry)?)?;
                }
            }
        }
        for (i, key) in ARMOUR.iter().enumerate() {
            data.inventory
                .armour
                .set_item(i, read_stack(&inv[*key], registry)?)?;
        }
        data.inventory
            .offhand
            .set_item(0, read_stack(&inv["OffHand"], registry)?)?;
        data.extra = v;
        Ok(Some(data))
    }
    pub fn save(&self, id: &IdentityData, data: &PlayerData, registry: &Registry) -> Result<()> {
        let mut record = data.extra.as_object().cloned().unwrap_or_default();
        let slots = |stacks: &[Stack]| -> Result<Vec<Json>> {
            stacks
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.is_empty())
                .map(|(slot, stack)| Ok(json!({"Slot":slot,"Item":write_stack(stack,registry)?})))
                .collect()
        };
        let items = slots(data.inventory.main.slots())?;
        let ender = slots(data.inventory.ender_chest.slots())?;
        let mut inventory = json!({"Items":items,"MainHandSlot":data.inventory.held_slot,"OffHand":write_stack(data.inventory.offhand.item(0)?,registry)?});
        for (i, key) in ARMOUR.iter().enumerate() {
            inventory[*key] = write_stack(data.inventory.armour.item(i)?, registry)?;
        }
        let l = &data.living;
        if let Some(name) = &data.name_tag {
            record.insert("NameTag".into(), name.clone().into());
        } else {
            record.remove("NameTag");
        }
        let persistent = data
            .persistent
            .iter()
            .map(|(k, v)| (k.clone(), Json::from(STANDARD.encode(v))))
            .collect::<serde_json::Map<_, _>>();
        let effects=l.effects().iter().map(|e|json!({"ID":e.kind as u8,"Duration":u64::from(e.remaining.unwrap_or(0))*50_000_000,"Level":e.level,"Infinite":e.remaining.is_none(),"Ambient":e.ambient,"ParticlesHidden":e.hidden})).collect::<Vec<_>>();
        let Json::Object(fields) = json!({
            "PersistentData":persistent,"Effects":effects,"UUID":id.identity,"Username":id.display_name,"XUID":id.xuid,
            "Position":data.position,"Velocity":data.velocity,"Yaw":data.yaw,"Pitch":data.pitch,
            "GameMode":data.game_mode,"Dimension":data.dimension,"Health":l.health.current(),"MaxHealth":l.health.max(),
            "Experience":l.experience.total(),"Hunger":l.hunger.food(),"ExhaustionLevel":l.hunger.exhaustion(),
            "SaturationLevel":l.hunger.saturation(),"AirSupply":l.air_ticks,"MaxAirSupply":l.max_air_ticks,
            "FireTicks":l.on_fire_ticks,"Inventory":inventory,"EnderChestInventory":ender
        }) else {
            unreachable!()
        };
        record.extend(fields);
        self.0.put(
            id.identity.as_bytes().to_vec(),
            serde_json::to_vec(&record)?,
        )?;
        Ok(())
    }
}

impl PlayerDb {
    pub fn flush(&self) -> Result<()> {
        self.0.flush()?;
        Ok(())
    }
}

impl Drop for PlayerDb {
    fn drop(&mut self) {
        if let Err(err) = self.flush() {
            eprintln!("Player flush failed {err:#}");
        }
    }
}
