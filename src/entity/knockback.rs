#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Knockback {
    pub horizontal: f64,
    pub vertical: f64,
    pub cap_y: f64,
    pub resistance: f64,
    pub retain_horizontal: f64,
    pub retain_vertical: f64,
    pub additional: [f64; 3],
    pub fallback_direction: [f64; 3],
}

impl Knockback {
    pub fn native(force: f64, height: f64, resistance: f64) -> Self {
        Self {
            horizontal: force,
            vertical: height,
            cap_y: height,
            resistance,
            ..Default::default()
        }
    }

    fn direction(self, target: [f64; 3], source: [f64; 3]) -> [f64; 3] {
        let (mut x, mut z) = (target[0] - source[0], target[2] - source[2]);
        if x == 0. && z == 0. {
            x = self.fallback_direction[0];
            z = self.fallback_direction[2];
        }
        let len = (x * x + z * z).sqrt();
        if len == 0. {
            [0.; 3]
        } else {
            [x / len, 0., z / len]
        }
    }

    pub fn apply(self, current: [f64; 3], target: [f64; 3], source: [f64; 3]) -> [f64; 3] {
        if !target
            .into_iter()
            .chain(source)
            .chain(current)
            .chain(self.additional)
            .chain(self.fallback_direction)
            .chain([
                self.horizontal,
                self.vertical,
                self.cap_y,
                self.resistance,
                self.retain_horizontal,
                self.retain_vertical,
            ])
            .all(f64::is_finite)
        {
            return current;
        }
        let direction = self.direction(target, source);
        let acceptance = 1. - self.resistance.clamp(0., 1.);
        let result = std::array::from_fn(|axis| {
            let candidate = if axis == 1 {
                (self.retain_vertical * current[1] + self.vertical + self.additional[1])
                    .min(self.cap_y)
            } else {
                self.retain_horizontal * current[axis]
                    + self.horizontal * direction[axis]
                    + self.additional[axis]
            };
            current[axis] + (candidate - current[axis]) * acceptance
        });
        if result.into_iter().all(f64::is_finite) {
            result
        } else {
            current
        }
    }

    fn sampled(self, current: [f64; 3], target: [f64; 3], source: [f64; 3], roll: f64) -> [f64; 3] {
        if !roll.is_finite()
            || !self.resistance.is_finite()
            || roll <= self.resistance
            || (target[0] == source[0] && target[2] == source[2])
        {
            return current;
        }
        Self {
            retain_horizontal: 0.5,
            retain_vertical: 0.5,
            ..Self::native(self.horizontal, self.vertical, 0.)
        }
        .with_cap(self.cap_y)
        .apply(current, target, source)
    }

    fn with_cap(mut self, cap_y: f64) -> Self {
        self.cap_y = cap_y;
        self
    }

    pub fn altay(
        self,
        current: [f64; 3],
        target: [f64; 3],
        source: [f64; 3],
        roll: f64,
    ) -> [f64; 3] {
        self.with_cap(self.vertical)
            .sampled(current, target, source, roll)
    }

    pub fn pocketmine(
        self,
        current: [f64; 3],
        target: [f64; 3],
        source: [f64; 3],
        roll: f64,
    ) -> [f64; 3] {
        Self {
            vertical: self.horizontal,
            ..self
        }
        .sampled(current, target, source, roll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_motion_and_resistance() {
        let motion = [0.2, 0.1, -0.1];
        let to = [1., 0., 0.];
        let kb = Knockback {
            retain_horizontal: 0.5,
            retain_vertical: 0.5,
            ..Knockback::native(0.4, 0.4, 0.5)
        };
        let v = kb.apply(motion, to, [0.; 3]);
        for (a, b) in v.into_iter().zip([0.35, 0.25, -0.075]) {
            assert!((a - b).abs() < 1e-12);
        }
        assert_eq!(kb.altay(motion, to, [0.; 3], 0.5), motion);
        let redir = Knockback::native(0.4, 0.3, 0.);
        assert!((redir.pocketmine([0., -0.6, 0.], to, [0.; 3], 1.)[1] - 0.1).abs() < 1e-12);
        assert_eq!(redir.altay([0., -0.6, 0.], to, [0.; 3], 1.)[1], 0.);
    }
}
