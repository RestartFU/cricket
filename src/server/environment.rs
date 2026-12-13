use super::*;
use rand::Rng;
use rustytunnel::nbt::Compound;

pub(super) fn load(level: &mut Level, settings: &Compound) {
    let clock = &mut level.clock;
    if let Some(Value::Long(time)) = settings.get("Time") {
        clock.time = *time;
    }
    if let Some(Value::Long(tick)) = settings.get("currentTick") {
        clock.current_tick = *tick;
    }
    let enabled = |key| !matches!(settings.get(key), Some(Value::Byte(0) | Value::Bool(false)));
    clock.time_cycle = level.dimension.time_cycle() && enabled("dodaylightcycle");
    clock.weather_cycle = level.dimension.weather_cycle() && enabled("doweathercycle");
    if level.dimension != Dimension::Overworld {
        return;
    }
    let weather = &mut clock.weather;
    weather.raining = matches!(settings.get("rainLevel"),Some(Value::Float(n)) if *n>0.);
    weather.thundering = matches!(settings.get("lightningLevel"),Some(Value::Float(n)) if *n>0.);
    if let Some(Value::Int(time)) = settings.get("rainTime") {
        weather.rain_time = (*time).into();
    }
    if let Some(Value::Int(time)) = settings.get("lightningTime") {
        weather.thunder_time = (*time).into();
    }
    for (v, key) in level.spawn.iter_mut().zip(["SpawnX", "SpawnY", "SpawnZ"]) {
        if let Some(Value::Int(n)) = settings.get(key) {
            *v = *n;
        }
    }
}

pub(super) fn store(level: &Level, settings: &mut Compound) {
    let clock = &level.clock;
    let weather = &clock.weather;
    settings.extend([
        ("Time".into(), Value::Long(clock.time)),
        ("currentTick".into(), Value::Long(clock.current_tick)),
        (
            "dodaylightcycle".into(),
            Value::Byte(u8::from(clock.time_cycle)),
        ),
        (
            "doweathercycle".into(),
            Value::Byte(u8::from(clock.weather_cycle)),
        ),
        (
            "rainLevel".into(),
            Value::Float(u8::from(weather.raining).into()),
        ),
        (
            "lightningLevel".into(),
            Value::Float(u8::from(weather.thundering).into()),
        ),
        ("rainTime".into(), Value::Int(weather.rain_time as i32)),
        (
            "lightningTime".into(),
            Value::Int(weather.thunder_time as i32),
        ),
    ]);
    for (key, n) in ["SpawnX", "SpawnY", "SpawnZ"].into_iter().zip(level.spawn) {
        settings.insert(key.into(), Value::Int(n));
    }
}

impl Player {
    pub(super) fn sync_weather(&mut self, world: &Level) -> Result<()> {
        use constants::*;
        let weather = world.clock.weather;
        let enabled = world.dimension.weather_cycle();
        let flags = (enabled && weather.raining, enabled && weather.thundering);
        if self.weather == Some(flags) {
            return Ok(());
        }
        for (active, start, stop) in [
            (flags.0, LEVEL_EVENT_START_RAINING, LEVEL_EVENT_STOP_RAINING),
            (
                flags.1,
                LEVEL_EVENT_START_THUNDERSTORM,
                LEVEL_EVENT_STOP_THUNDERSTORM,
            ),
        ] {
            self.send(&LevelEvent {
                event_type: if active { start } else { stop },
                event_data: if active {
                    rand::rng().random_range(10000..60000)
                } else {
                    0
                },
                ..Default::default()
            })?;
        }
        self.weather = Some(flags);
        Ok(())
    }

    pub fn play_sound(
        &self,
        name: impl Into<String>,
        position: [f64; 3],
        volume: f32,
        pitch: f32,
    ) -> Result<()> {
        self.send(&PlaySound {
            sound_name: name.into(),
            position: position.map(|v| v as f32),
            volume,
            pitch,
            ..Default::default()
        })
    }

    pub fn particle(&self, name: impl Into<String>, position: [f64; 3]) -> Result<()> {
        self.send(&SpawnParticleEffect {
            dimension: self.data.dimension.try_into()?,
            entity_unique_id: -1,
            position: position.map(|v| v as f32),
            particle_name: name.into(),
            mo_lang_variables: None,
        })
    }
}
