use serde::{Deserialize, Serialize};

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum Difficulty {
    Peaceful,
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Difficulty {
    pub fn starvation_limit(self) -> f64 {
        match self {
            Self::Peaceful => 20.,
            Self::Easy => 10.,
            Self::Normal => 2.,
            Self::Hard => -1.,
        }
    }
    pub fn fire_spread_increase(self) -> i32 {
        self as i32 * 7
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hunger {
    food: i32,
    saturation: f64,
    exhaustion: f64,
    pub(super) tick: u8,
    pub(super) pocketmine_tick: u8,
}

impl Default for Hunger {
    fn default() -> Self {
        Self {
            food: 20,
            saturation: 5.,
            exhaustion: 0.,
            tick: 1,
            pocketmine_tick: 0,
        }
    }
}

impl Hunger {
    pub fn from_saved(food: i32, saturation: f64, exhaustion: f64) -> Self {
        Self {
            food: food.clamp(0, 20),
            saturation,
            exhaustion,
            ..Self::default()
        }
    }
    pub fn food(self) -> i32 {
        self.food
    }
    pub fn saturation(self) -> f64 {
        self.saturation
    }
    pub fn exhaustion(self) -> f64 {
        self.exhaustion
    }
    pub fn set_food(&mut self, food: i32) {
        let new = food.clamp(0, 20);
        if [0, 6, 17]
            .into_iter()
            .any(|limit| (new > limit) != (self.food > limit))
        {
            self.pocketmine_tick = 0;
        }
        self.food = new;
    }
    pub fn add_food(&mut self, food: i32) {
        self.set_food(self.food.saturating_add(food));
    }
    pub fn can_sprint(self) -> bool {
        self.food > 6
    }
    pub fn can_regenerate(self) -> bool {
        self.food >= 18
    }
    pub fn can_quickly_regenerate(self) -> bool {
        self.food == 20 && self.saturation > 0.
    }
    pub fn starving(self) -> bool {
        self.food == 0
    }
    pub fn saturate(&mut self, food: i32, saturation: f64) {
        self.add_food(food);
        self.saturation = (self.saturation + saturation).clamp(0., f64::from(self.food));
    }
    pub fn saturate_pocketmine(&mut self, food: i32, saturation: f64) {
        self.add_food(food);
        self.saturation = (self.saturation + saturation).clamp(0., 20.);
    }
    pub fn exhaust(&mut self, points: f64) {
        if !points.is_finite() {
            return;
        }
        self.exhaustion += points;
        if self.exhaustion < 4. {
            return;
        }
        let spent = (self.exhaustion / 4.).floor();
        self.exhaustion %= 4.;
        let food_loss = (spent - self.saturation.ceil()).max(0.) as i32;
        self.saturation = (self.saturation - spent).max(0.);
        self.add_food(-food_loss);
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn reset_exhaustion(&mut self) {
        self.exhaustion = 0.;
        self.saturation = 0.;
        self.tick = 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pays_saturation_before_food_including_fraction() {
        let mut food = Hunger::default();
        food.saturate(0, 0.2);
        food.exhaust(25.);
        assert_eq!(
            (food.food(), food.saturation(), food.exhaustion()),
            (20, 0., 1.)
        );
        food.exhaust(7.);
        assert_eq!(food.food(), 18);
        food.exhaust(f64::MAX);
        assert!(food.starving());
        assert!(!food.can_sprint());
    }
}
