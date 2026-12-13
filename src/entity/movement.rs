use serde::{Deserialize, Serialize};

pub(super) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|axis| a[axis] + b[axis])
}
pub(super) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|axis| a[axis] - b[axis])
}
pub(super) fn norm_sq(v: [f64; 3]) -> f64 {
    v.into_iter().map(|x| x * x).sum()
}
pub(super) fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = norm_sq(v).sqrt();
    if length > 0. {
        v.map(|x| x / length)
    } else {
        [0.; 3]
    }
}

pub trait Terrain {
    fn solid(&self, block: [i32; 3]) -> bool;
    fn unobstructed(&self, start: [f64; 3], end: [f64; 3]) -> bool
    where
        Self: Sized,
    {
        super::trace::first_block(self, start, sub(end, start)).is_none()
    }
    fn liquid(&self, _block: [i32; 3]) -> bool {
        false
    }
    fn hazardous(&self, _block: [i32; 3], _fire_immune: bool) -> bool {
        false
    }
    fn friction(&self, _block: [i32; 3]) -> f64 {
        0.6
    }
    fn collision_boxes(&self, block: [i32; 3]) -> &[Bounds] {
        if self.solid(block) {
            &[Bounds::UNIT]
        } else {
            &[]
        }
    }
}

impl<F: Fn([i32; 3]) -> bool> Terrain for F {
    fn solid(&self, block: [i32; 3]) -> bool {
        self(block)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    pub const UNIT: Self = Self {
        min: [0.; 3],
        max: [1.; 3],
    };
    pub fn from_size(width: f64, height: f64) -> Self {
        let half = width / 2.;
        Self {
            min: [-half, 0., -half],
            max: [half, height, half],
        }
    }
    pub fn translated(self, v: [f64; 3]) -> Self {
        Self {
            min: add(self.min, v),
            max: add(self.max, v),
        }
    }
    pub fn grow(self, radius: f64) -> Self {
        Self {
            min: self.min.map(|v| v - radius),
            max: self.max.map(|v| v + radius),
        }
    }
    pub fn extend(self, velocity: [f64; 3]) -> Self {
        Self {
            min: add(self.min, velocity.map(|v| v.min(0.))),
            max: add(self.max, velocity.map(|v| v.max(0.))),
        }
    }
    pub fn contains(self, point: [f64; 3]) -> bool {
        (0..3).all(|i| self.min[i] <= point[i] && point[i] <= self.max[i])
    }
    pub fn intersects(self, other: Self) -> bool {
        (0..3).all(|i| self.min[i] < other.max[i] && self.max[i] > other.min[i])
    }
    pub fn offset(self, other: Self, axis: usize, delta: f64) -> f64 {
        for i in 0..3 {
            if i != axis && (self.min[i] >= other.max[i] || self.max[i] <= other.min[i]) {
                return delta;
            }
        }
        if delta > 0. && self.max[axis] <= other.min[axis] {
            delta.min(other.min[axis] - self.max[axis])
        } else if delta < 0. && self.min[axis] >= other.max[axis] {
            delta.max(other.max[axis] - self.min[axis])
        } else {
            delta
        }
    }
    pub fn ray_hit(self, start: [f64; 3], delta: [f64; 3]) -> Option<f64> {
        let mut t_min: f64 = 0.;
        let mut t_max: f64 = 1.;
        for i in 0..3 {
            if delta[i] == 0. {
                if !(self.min[i]..=self.max[i]).contains(&start[i]) {
                    return None;
                }
                continue;
            }
            let a = (self.min[i] - start[i]) / delta[i];
            let b = (self.max[i] - start[i]) / delta[i];
            t_min = t_min.max(a.min(b));
            t_max = t_max.min(a.max(b));
            if t_min > t_max {
                return None;
            }
        }
        Some(t_min)
    }
    pub(super) fn visit_blocks(self, terrain: &impl Terrain, mut f: impl FnMut([i32; 3], Self)) {
        let [x0, y0, z0] = self.min.map(|v| v.floor() as i32);
        let [x1, y1, z1] = self.max.map(|v| v.ceil() as i32);
        for y in y0..y1 {
            for x in x0..x1 {
                for z in z0..z1 {
                    let p = [x, y, z];
                    for b in terrain.collision_boxes(p) {
                        f(p, b.translated(p.map(f64::from)));
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub bounds: Bounds,
    pub on_ground: bool,
    pub fall_distance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub gravity: f64,
    pub drag: f64,
    pub drag_before_gravity: bool,
}

impl Motion {
    pub fn velocity(self, mut v: [f64; 3], ground_friction: Option<f64>) -> [f64; 3] {
        let drag = 1. - self.drag;
        let friction = drag * ground_friction.unwrap_or(1.);
        v[0] *= friction;
        v[2] *= friction;
        v[1] = if self.drag_before_gravity {
            v[1] * drag - self.gravity
        } else {
            (v[1] - self.gravity) * drag
        };
        v
    }
}

impl Body {
    pub fn new(position: [f64; 3], width: f64, height: f64) -> Self {
        Self {
            position,
            velocity: [0.; 3],
            bounds: Bounds::from_size(width, height),
            on_ground: false,
            fall_distance: 0.,
        }
    }
    pub fn player(position: [f64; 3]) -> Self {
        Self::new(position, 0.6, 1.8)
    }
    pub fn hit_box(&self) -> Bounds {
        self.bounds.translated(self.position)
    }
    pub fn below(&self) -> [i32; 3] {
        let mut p = self.position.map(|v| v.floor() as i32);
        p[1] = p[1].saturating_sub(1);
        p
    }

    pub fn tick(&mut self, terrain: &impl Terrain, motion: Motion) -> [f64; 3] {
        self.velocity = motion.velocity(
            self.velocity,
            self.on_ground.then(|| terrain.friction(self.below())),
        );
        self.move_and_collide(terrain)
    }

    pub fn move_and_collide(&mut self, terrain: &impl Terrain) -> [f64; 3] {
        let mut delta = self.velocity;
        let mut hit_box = self.hit_box();
        if !delta.into_iter().all(f64::is_finite) {
            self.velocity = [0.; 3];
            return self.velocity;
        }
        if self.velocity[1] != 0. {
            self.on_ground = false;
        }
        for axis in [1, 0, 2] {
            if delta[axis].abs() <= 0.001 {
                continue;
            }
            let mut sweep = [0.; 3];
            sweep[axis] = delta[axis];
            hit_box
                .extend(sweep)
                .grow(0.25)
                .visit_blocks(terrain, |_, obstacle| {
                    delta[axis] = hit_box.offset(obstacle, axis, delta[axis]);
                });
            hit_box.min[axis] += delta[axis];
            hit_box.max[axis] += delta[axis];
            if (delta[axis] - self.velocity[axis]).abs() > 1e-8 {
                if axis == 1 && self.velocity[axis] < 0. {
                    self.on_ground = true;
                }
                self.velocity[axis] = 0.;
            }
        }
        self.position = add(self.position, delta);
        delta
    }

    pub fn update_fall(&mut self, dy: f64, jump_boost: u8) -> f64 {
        if self.on_ground {
            let damage = self.fall_distance - dy - 3. - f64::from(jump_boost);
            self.fall_distance = 0.;
            if damage >= 0.5 {
                return damage.ceil();
            }
        } else if dy < 0. {
            self.fall_distance -= dy;
        } else {
            self.fall_distance = 0.;
        }
        0.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn y_before_x_and_wall_sliding() {
        let terrain = |[x, y, _]: [i32; 3]| y < 0 || (x == 1 && y == 0);
        let mut player = Body::player([0.5, 0.2, 0.5]);
        player.velocity = [0.5, -0.25, 0.1];
        player.move_and_collide(&terrain);
        assert_eq!(player.position, [0.7, 0., 0.6]);
        assert!(player.on_ground);
        assert_eq!(player.velocity, [0., 0., 0.1]);
    }
    #[test]
    fn projectile_and_living_drag_order() {
        let mut motion = Motion {
            gravity: 0.08,
            drag: 0.02,
            drag_before_gravity: false,
        };
        assert_eq!(
            motion.velocity([1., 0., 0.], Some(0.6)),
            [0.588, -0.0784, 0.]
        );
        motion.drag_before_gravity = true;
        assert_eq!(motion.velocity([0.; 3], None)[1], -0.08);
    }
    #[test]
    fn fall_rounding_and_boost() {
        let mut p = Body::player([0.; 3]);
        p.update_fall(-4., 0);
        p.on_ground = true;
        assert_eq!(p.update_fall(-0.49, 1), 0.);
        assert_eq!(p.update_fall(-3.5, 0), 1.);
        assert_eq!(p.fall_distance, 0.);
    }
}
