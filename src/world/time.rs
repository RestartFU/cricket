use super::{Biome, Dimension};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const TICKS_PER_DAY: i64 = 24_000;
pub const TICK_DURATION: Duration = Duration::from_millis(50);
pub const SLEEP_START: i64 = 12_542;
pub const SLEEP_END: i64 = 23_459;
pub const RAIN_SLEEP_START: i64 = 12_010;
pub const RAIN_SLEEP_END: i64 = 23_991;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[repr(i32)]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl GameMode {
    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::Survival),
            1 => Some(Self::Creative),
            2 => Some(Self::Adventure),
            3 => Some(Self::Spectator),
            _ => None,
        }
    }
    pub const fn allows_editing(self) -> bool {
        matches!(self, Self::Survival | Self::Creative)
    }
    pub const fn allows_taking_damage(self) -> bool {
        matches!(self, Self::Survival | Self::Adventure)
    }
    pub const fn creative_inventory(self) -> bool {
        matches!(self, Self::Creative)
    }
    pub const fn has_collision(self) -> bool {
        !matches!(self, Self::Spectator)
    }
    pub const fn allows_flying(self) -> bool {
        matches!(self, Self::Creative | Self::Spectator)
    }
    pub const fn allows_interaction(self) -> bool {
        !matches!(self, Self::Spectator)
    }
    pub const fn visible(self) -> bool {
        !matches!(self, Self::Spectator)
    }
    pub const fn instant_portal_travel(self) -> bool {
        matches!(self, Self::Creative)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Precipitation {
    #[default]
    None,
    Rain,
    Snow,
    Thunder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Weather {
    pub raining: bool,
    pub rain_time: i64,
    pub thundering: bool,
    pub thunder_time: i64,
}
impl Default for Weather {
    fn default() -> Self {
        Self::clear(&mut rand::rng())
    }
}
fn dry_ticks(rng: &mut impl Rng) -> i64 {
    rng.random_range(600..9000) * 20
}
fn duration_ticks(duration: Duration) -> i64 {
    (duration.as_millis() / TICK_DURATION.as_millis()).min(i64::MAX as u128) as i64
}
impl Weather {
    pub fn clear(rng: &mut impl Rng) -> Self {
        Self {
            raining: false,
            rain_time: dry_ticks(rng),
            thundering: false,
            thunder_time: dry_ticks(rng),
        }
    }
    pub fn start_raining(&mut self, duration: Duration) {
        self.raining = true;
        self.rain_time = duration_ticks(duration);
    }
    pub fn start_thundering(&mut self, duration: Duration) {
        self.start_raining(duration);
        self.thundering = true;
        self.thunder_time = self.rain_time;
    }
    pub fn stop_raining(&mut self, rng: &mut impl Rng) {
        if self.raining {
            self.rain_time = dry_ticks(rng);
            self.stop_thundering(rng);
            self.raining = false;
        }
    }
    pub fn stop_thundering(&mut self, rng: &mut impl Rng) {
        if self.raining && self.thundering {
            self.thundering = false;
            self.thunder_time = dry_ticks(rng);
        }
    }
    pub fn precipitation_at(
        &self,
        dim: Dimension,
        biome: &Biome,
        y: i32,
        highest_obstruction: i32,
    ) -> Precipitation {
        if !self.raining || !dim.weather_cycle() || y <= highest_obstruction || biome.rainfall == 0.
        {
            return Precipitation::None;
        }
        if biome.temperature_at(y) <= 0.15 {
            Precipitation::Snow
        } else if self.thundering {
            Precipitation::Thunder
        } else {
            Precipitation::Rain
        }
    }
    pub fn tick(&mut self, rng: &mut impl Rng) {
        self.rain_time = self.rain_time.saturating_sub(1);
        self.thunder_time = self.thunder_time.saturating_sub(1);
        if self.rain_time <= 0 {
            self.raining = !self.raining;
            self.rain_time = if self.raining {
                rng.random_range(600..1200) * 20
            } else {
                dry_ticks(rng)
            };
        }
        if self.thunder_time <= 0 {
            self.thundering = !self.thundering;
            self.thunder_time = if self.thundering {
                rng.random_range(180..800) * 20
            } else {
                dry_ticks(rng)
            };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    pub current_tick: i64,
    pub time: i64,
    pub time_cycle: bool,
    pub weather_cycle: bool,
    pub weather: Weather,
}
impl Default for Clock {
    fn default() -> Self {
        Self {
            current_tick: 0,
            time: 0,
            time_cycle: true,
            weather_cycle: true,
            weather: Weather::default(),
        }
    }
}
impl Clock {
    pub fn tick(&mut self, rng: &mut impl Rng) {
        self.current_tick = self.current_tick.wrapping_add(1);
        if self.time_cycle {
            self.time = self.time.wrapping_add(1);
        }
        if self.weather_cycle {
            self.weather.tick(rng);
        }
    }
    pub fn advance(&mut self, viewers: usize, synchronous: bool, rng: &mut impl Rng) -> bool {
        if viewers == 0 && self.current_tick != 0 && !synchronous {
            return false;
        }
        self.tick(rng);
        true
    }
    pub fn can_sleep(&self, dim: Dimension) -> bool {
        let time = self.time % TICKS_PER_DAY;
        if dim.weather_cycle() && self.weather.thundering {
            return true;
        }
        if dim.weather_cycle() && self.weather.raining {
            time > RAIN_SLEEP_START && time < RAIN_SLEEP_END
        } else {
            time > SLEEP_START && time < SLEEP_END
        }
    }
    pub fn skip_night(
        &mut self,
        dim: Dimension,
        sleeping: usize,
        awake_non_spectators: usize,
        rng: &mut impl Rng,
    ) -> bool {
        if sleeping == 0 || awake_non_spectators != 0 || !self.can_sleep(dim) {
            return false;
        }
        if self.time_cycle {
            self.time = self
                .time
                .wrapping_add(TICKS_PER_DAY - self.time % TICKS_PER_DAY);
        }
        self.weather.stop_raining(rng);
        true
    }
}
