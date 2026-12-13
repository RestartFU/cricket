use anyhow::{Result, ensure};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dimension {
    #[default]
    Overworld,
    Nether,
    End,
    Custom(CustomDimension),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CustomDimension {
    id: u16,
    min_y: i16,
    max_y: i16,
    pub water_evaporates: bool,
    pub lava_spread: Duration,
    pub weather_cycle: bool,
    pub time_cycle: bool,
}

impl Dimension {
    pub const fn id(self) -> i32 {
        match self {
            Self::Overworld => 0,
            Self::Nether => 1,
            Self::End => 2,
            Self::Custom(c) => c.id as i32,
        }
    }
    pub const fn min_y(self) -> i32 {
        match self {
            Self::Overworld => -64,
            Self::Custom(c) => c.min_y as i32,
            _ => 0,
        }
    }
    pub const fn max_y(self) -> i32 {
        match self {
            Self::Overworld => 319,
            Self::Nether => 127,
            Self::End => 255,
            Self::Custom(c) => c.max_y as i32,
        }
    }
    pub const fn height(self) -> usize {
        (self.max_y() - self.min_y() + 1) as usize
    }
    pub const fn contains_y(self, y: i32) -> bool {
        y >= self.min_y() && y <= self.max_y()
    }
    pub const fn water_evaporates(self) -> bool {
        match self {
            Self::Nether => true,
            Self::Custom(c) => c.water_evaporates,
            _ => false,
        }
    }
    pub const fn lava_spread(self) -> Duration {
        match self {
            Self::Nether => Duration::from_millis(250),
            Self::Custom(c) => c.lava_spread,
            _ => Duration::from_millis(1500),
        }
    }
    pub const fn weather_cycle(self) -> bool {
        match self {
            Self::Overworld => true,
            Self::Custom(c) => c.weather_cycle,
            _ => false,
        }
    }
    pub const fn time_cycle(self) -> bool {
        match self {
            Self::Overworld => true,
            Self::Custom(c) => c.time_cycle,
            _ => false,
        }
    }
    pub fn custom(id: u16, min_y: i16, max_y: i16) -> Result<Self> {
        ensure!(id >= 1000, "custom dimension IDs must be at least 1000");
        ensure!(
            min_y <= max_y && min_y & 15 == 0 && max_y & 15 == 15,
            "invalid custom dimension height range"
        );
        Ok(Self::Custom(CustomDimension {
            id,
            min_y,
            max_y,
            water_evaporates: false,
            lava_spread: Duration::from_millis(1500),
            weather_cycle: true,
            time_cycle: true,
        }))
    }
}

#[derive(Debug, Default, Clone)]
pub struct Dimensions(BTreeMap<i32, (String, Dimension)>);
impl Dimensions {
    pub fn register(&mut self, name: impl Into<String>, dim: Dimension) -> Result<()> {
        let name = name.into();
        ensure!(!name.is_empty(), "empty dimension name");
        ensure!(self.get(dim.id()).is_none(), "duplicate dimension ID");
        ensure!(
            !self.0.values().any(|(n, _)| *n == name),
            "duplicate dimension name"
        );
        self.0.insert(dim.id(), (name, dim));
        Ok(())
    }
    pub fn get(&self, id: i32) -> Option<Dimension> {
        match id {
            0 => Some(Dimension::Overworld),
            1 => Some(Dimension::Nether),
            2 => Some(Dimension::End),
            _ => self.0.get(&id).map(|v| v.1),
        }
    }
    pub fn custom(&self) -> impl Iterator<Item = (&str, Dimension)> {
        self.0.values().map(|(name, dim)| (name.as_str(), *dim))
    }
}
