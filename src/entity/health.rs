use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Health {
    current: f64,
    max: f64,
}

impl Health {
    pub fn new(current: f64, max: f64) -> Self {
        Self {
            current: current.min(max),
            max,
        }
    }

    pub fn current(self) -> f64 {
        self.current
    }

    pub fn max(self) -> f64 {
        self.max
    }

    pub fn add(&mut self, delta: f64) {
        self.current = (self.current + delta).min(self.max).max(0.);
    }

    pub fn set_max(&mut self, max: f64) {
        self.max = if max <= 0. { 1. } else { max };
        self.current = self.current.min(self.max);
    }
}

impl Default for Health {
    fn default() -> Self {
        Self::new(20., 20.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clamps_damage_healing_and_lowered_maximum() {
        let mut health = Health::new(12., 8.);
        assert_eq!(health.current(), 8.);
        health.add(-70.);
        assert_eq!(health.current(), 0.);
        health.add(10.);
        health.set_max(0.);
        assert_eq!(health, Health::new(1., 1.));
    }
}
