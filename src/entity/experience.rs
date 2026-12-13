use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Experience {
    points: i64,
    fraction: f64,
}

impl Experience {
    pub fn total(self) -> i64 {
        self.points
    }
    pub fn add(&mut self, amount: i64) -> (i32, f64) {
        self.points = self.points.saturating_add(amount);
        if self.points < 0 {
            self.reset();
        }
        self.level_and_progress()
    }
    pub fn level(self) -> i32 {
        self.level_and_progress().0
    }
    pub fn progress(self) -> f64 {
        self.level_and_progress().1
    }
    fn level_and_progress(self) -> (i32, f64) {
        progress_from_experience(self.points as f64 + self.fraction)
    }

    pub fn set_level(&mut self, level: i32) {
        assert!(level >= 0);
        self.points = experience_for_levels(level)
            .saturating_add((experience_for_level(level) as f64 * self.progress()) as i64);
    }

    pub fn set_progress(&mut self, progress: f64) {
        assert!((0.0..=1.0).contains(&progress));
        let level = self.level();
        let amount = experience_for_level(level) as f64 * progress;
        self.points = experience_for_levels(level).saturating_add(amount as i64);
        self.fraction = amount.fract();
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

pub fn experience_for_levels(level: i32) -> i64 {
    let l = i64::from(level);
    match level {
        ..=16 => l * l + 6 * l,
        17..=31 => ((l * l) as f64 * 2.5 - 40.5 * l as f64 + 360.) as i64,
        _ => ((l * l) as f64 * 4.5 - 162.5 * l as f64 + 2220.) as i64,
    }
}

pub fn experience_for_level(level: i32) -> i64 {
    let l = i64::from(level);
    match level {
        ..=15 => 2 * l + 7,
        16..=30 => 5 * l - 38,
        _ => 9 * l - 158,
    }
}

pub fn progress_from_experience(points: f64) -> (i32, f64) {
    let (a, b, c) = if points <= 352. {
        (1., 6., 0.)
    } else if points <= 1507. {
        (2.5, -40.5, 360.)
    } else {
        (4.5, -162.5, 2220.)
    };
    let d = b * b - 4. * a * (c - points);
    let level = if d >= 0. {
        (-b + d.sqrt()) / (2. * a)
    } else {
        0.
    };
    (level as i32, level.fract())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds_and_level_costs() {
        for level in 0..1000 {
            let points = experience_for_levels(level);
            assert_eq!(progress_from_experience(points as f64), (level, 0.));
            assert_eq!(
                experience_for_levels(level + 1) - points,
                experience_for_level(level)
            );
        }
    }

    #[test]
    fn fractional_progress_survives_an_addition_then_resets() {
        let mut xp = Experience::default();
        xp.set_progress(0.5);
        assert_eq!(xp.total(), 3);
        assert_eq!(xp.add(1), progress_from_experience(4.5));
        xp.set_level(30);
        assert_eq!(xp.level(), 30);
        assert_eq!(xp.add(-2000), (0, 0.));
    }
}
