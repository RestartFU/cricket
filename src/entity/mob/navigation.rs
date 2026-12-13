use super::{Mob, MobKind, norm_sq, sub};
use crate::entity::Terrain;
use rand::Rng;
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
};

type Cell = [i32; 3];
const FACES: [Cell; 4] = [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]];

fn offset(p: Cell, step: Cell) -> Cell {
    std::array::from_fn(|i| p[i].saturating_add(step[i]))
}
fn height(p: Cell, y: i32) -> Cell {
    offset(p, [0, y, 0])
}
fn distance(a: Cell, b: Cell) -> f64 {
    norm_sq(sub(a.map(f64::from), b.map(f64::from))).sqrt()
}
fn feet(mut point: [f64; 3]) -> Cell {
    point[1] += 0.1;
    point.map(|v| v.floor() as i32)
}
fn centre([x, y, z]: Cell) -> [f64; 3] {
    [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
}

struct Pathfinder<'a, T> {
    terrain: &'a T,
    height: i32,
    avoids_water: bool,
    fire_immune: bool,
}
impl<T: Terrain> Pathfinder<'_, T> {
    fn top(&self, cell: Cell) -> f64 {
        self.terrain
            .collision_boxes(cell)
            .iter()
            .map(|b| b.max[1])
            .fold(0., f64::max)
    }
    fn dangerous(&self, cell: Cell) -> bool {
        self.terrain.hazardous(cell, self.fire_immune)
    }
    fn passable(&self, cell: Cell) -> bool {
        self.top(cell) <= 0. && !self.dangerous(cell)
    }
    fn standable(&self, cell: Cell) -> bool {
        let below = height(cell, -1);
        let top = self.top(cell);
        if top > 0.5 || self.dangerous(cell) || self.dangerous(below) {
            return false;
        }
        let clearance = self.height + i32::from(top > 0.);
        if !(1..clearance).all(|dy| self.passable(height(cell, dy))) {
            return false;
        }
        top > 0.
            || self.terrain.liquid(cell)
            || self.top(below) >= 0.9
            || (!self.avoids_water && self.terrain.liquid(below))
    }
    fn cost(&self, p: Cell, base: f64) -> (Cell, f64) {
        let extra = if !self.terrain.liquid(p) {
            0.
        } else if self.avoids_water {
            8.
        } else {
            2.
        };
        (p, base + extra)
    }
    fn reach(&self, from: Cell, p: Cell) -> Option<(Cell, f64)> {
        if self.standable(p) {
            return Some(self.cost(p, 1.));
        }
        let up = height(p, 1);
        if self.standable(up) && self.passable(height(from, self.height)) {
            return Some(self.cost(up, 2.));
        }
        if !(0..self.height).all(|dy| self.passable(height(p, dy))) {
            return None;
        }
        for depth in 1..=3 {
            let down = height(p, -depth);
            if self.standable(down) {
                return Some(self.cost(down, 1. + f64::from(depth) * 0.5));
            }
            if !self.passable(down) {
                break;
            }
        }
        None
    }
    fn neighbours(&self, p: Cell) -> impl Iterator<Item = (Cell, f64)> {
        let steps = FACES.map(|face| self.reach(p, offset(p, face)));
        let free = steps.map(|s| s.is_some_and(|(next, _)| next[1] == p[1]));
        let diagonals = (0..4).filter_map(move |i| {
            let j = (i + 1) % 4;
            let next = offset(offset(p, FACES[i]), FACES[j]);
            (free[i] && free[j] && self.standable(next)).then_some((next, std::f64::consts::SQRT_2))
        });
        steps.into_iter().flatten().chain(diagonals)
    }
    fn search(&self, mut start: Cell, goal: Cell, max_range: f64) -> Vec<Cell> {
        if start == goal {
            return Vec::new();
        }
        if !self.standable(start) && self.standable(height(start, -1)) {
            start = height(start, -1);
        }
        let mut best = start;
        let mut open = BinaryHeap::from([Reverse((distance(start, goal).to_bits(), start))]);
        let mut closed = HashSet::new();
        let mut costs = HashMap::from([(start, (0., start))]);
        while let Some(Reverse((_, current))) = open.pop() {
            if closed.len() >= 400 {
                break;
            }
            if !closed.insert(current) {
                continue;
            }
            if current == goal {
                best = current;
                break;
            }
            if distance(current, goal) < distance(best, goal) {
                best = current;
            }
            let current_cost = costs[&current].0;
            for (next, cost) in self.neighbours(current) {
                if closed.contains(&next) || distance(start, next) > max_range {
                    continue;
                }
                let g = current_cost + cost;
                if costs.get(&next).is_some_and(|&(other, _)| other <= g) {
                    continue;
                }
                costs.insert(next, (g, current));
                open.push(Reverse(((g + distance(next, goal)).to_bits(), next)));
            }
        }
        if best == start {
            return Vec::new();
        }
        let mut path = vec![best];
        while best != start {
            best = costs[&best].1;
            path.push(best);
        }
        path.reverse();
        path
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Navigation {
    path: Vec<Cell>,
    index: usize,
    goal: [f64; 3],
    cooldown: u8,
    progress: [f64; 3],
    stuck: u8,
}

impl Mob {
    pub fn find_path(&self, terrain: &impl Terrain, goal: [f64; 3]) -> Vec<Cell> {
        let definition = self.kind.definition();
        let search = Pathfinder {
            terrain,
            height: (definition.height * self.scale()).ceil() as i32,
            avoids_water: self.kind == MobKind::Cow,
            fire_immune: self.kind.fire_immune(),
        };
        search.search(
            feet(self.body.position),
            feet(goal),
            definition.follow_range + 8.,
        )
    }
    pub fn stop_navigation(&mut self) {
        self.navigation.path.clear();
        self.navigation.index = 0;
        self.navigation.stuck = 0;
    }
    pub fn navigating(&self) -> bool {
        self.navigation.index < self.navigation.path.len()
    }
    pub fn navigate(
        &mut self,
        terrain: &impl Terrain,
        goal: [f64; 3],
        rng: &mut impl Rng,
    ) -> Option<[f64; 3]> {
        if self.kind == MobKind::Ghast {
            return Some(goal);
        }
        let position = self.body.position;
        self.navigation.cooldown = self.navigation.cooldown.saturating_sub(1);
        if self.navigation.cooldown == 0
            && (!self.navigating() || norm_sq(sub(self.navigation.goal, goal)) > 2.25)
        {
            let path = self.find_path(terrain, goal);
            self.navigation = Navigation {
                index: usize::from(path.first() == Some(&feet(position))),
                path,
                goal,
                cooldown: rng.random_range(10..20),
                progress: position,
                stuck: 0,
            };
        }
        let nav = &mut self.navigation;
        let Some(&node) = nav.path.get(nav.index) else {
            return (nav.path.is_empty() && norm_sq(sub(nav.goal, position)) < 4.).then_some(goal);
        };
        let delta = sub(centre(node), position);
        let horizontal = delta[0].hypot(delta[2]);
        if horizontal < 0.35 && delta[1].abs() < 1.2 {
            nav.index += 1;
        }
        let Some(&next) = nav.path.get(nav.index) else {
            return Some(goal);
        };
        if f64::from(next[1]) > position[1] + 0.5 && self.body.on_ground && horizontal < 1.5 {
            self.jumped = true;
        }
        nav.stuck += 1;
        if nav.stuck >= 40 {
            if norm_sq(sub(position, nav.progress)) < 0.25 {
                nav.path.clear();
                nav.index = 0;
                nav.cooldown = 0;
            }
            nav.stuck = 0;
            nav.progress = position;
        }
        Some(centre(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stairs_drops_and_diagonal_obstacles() {
        let mob = Mob::new(MobKind::Zombie, [0.5, 0., 0.5]);
        let obstacle = |[x, y, z]: Cell| y < 0 || x == 1 && z == 0 && y < 3;
        let path = mob.find_path(&obstacle, [2.5, 0., 0.5]);
        assert_eq!(path.first(), Some(&[0, 0, 0]));
        assert_eq!(path.last(), Some(&[2, 0, 0]));
        assert_eq!(path.len(), 5);
        let step = |[x, y, _]: Cell| {
            if x == 1 {
                y < 1
            } else if x >= 2 {
                y < -2
            } else {
                y < 0
            }
        };
        assert_eq!(
            mob.find_path(&step, [2.5, -2., 0.5]),
            [[0, 0, 0], [1, 1, 0], [2, -2, 0]]
        );
    }
    #[test]
    fn unsupported_goals_return_the_nearest_reachable_tile() {
        let mob = Mob::new(MobKind::Cow, [0.5, 0., 0.5]);
        let floor = |[x, y, _]: Cell| x < 3 && y < 0;
        let path = mob.find_path(&floor, [12., 0., 0.]);
        assert_eq!(path.last(), Some(&[2, 0, 0]));
    }
}
