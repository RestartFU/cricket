use super::{BlockPos, Dimension};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Face {
    Down,
    Up,
    North,
    South,
    West,
    East,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Axis {
    Y,
    Z,
    X,
}

impl Face {
    pub const ALL: [Self; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];
    pub const fn opposite(self) -> Self {
        Self::ALL[(self as usize) ^ 1]
    }
    pub const fn axis(self) -> Axis {
        match self {
            Self::Up | Self::Down => Axis::Y,
            Self::North | Self::South => Axis::Z,
            Self::East | Self::West => Axis::X,
        }
    }
    pub const fn rotate_right(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
            _ => self,
        }
    }
    pub const fn rotate_left(self) -> Self {
        self.rotate_right().rotate_right().rotate_right()
    }
    pub const fn offset(self) -> BlockPos {
        match self {
            Self::Down => [0, -1, 0],
            Self::Up => [0, 1, 0],
            Self::North => [0, 0, -1],
            Self::South => [0, 0, 1],
            Self::East => [1, 0, 0],
            Self::West => [-1, 0, 0],
        }
    }
    pub fn side(self, pos: BlockPos) -> BlockPos {
        let delta = self.offset();
        std::array::from_fn(|i| pos[i].wrapping_add(delta[i]))
    }
    pub fn between(from: BlockPos, to: BlockPos) -> Option<Self> {
        Self::ALL.into_iter().find(|face| face.side(from) == to)
    }
    pub fn from_yaw(yaw: f64) -> Self {
        let yaw = wrap_degrees(yaw, 180.);
        if yaw > 45. && yaw <= 135. {
            Self::West
        } else if yaw > -45. && yaw <= 45. {
            Self::South
        } else if yaw > -135. && yaw <= -45. {
            Self::East
        } else {
            Self::North
        }
    }
}

fn wrap_degrees(angle: f64, half: f64) -> f64 {
    let sign = half.copysign(angle);
    (angle + sign) % (half * 2.) - sign
}

pub fn direction_vector(yaw: f64, pitch: f64) -> [f64; 3] {
    let (ys, yc) = wrap_degrees(yaw, 180.).to_radians().sin_cos();
    let (ps, pc) = wrap_degrees(pitch, 90.).to_radians().sin_cos();
    [-pc * ys, -ps, pc * yc]
}
pub fn neighbours(pos: BlockPos, dim: Dimension) -> impl Iterator<Item = BlockPos> {
    [
        Face::East,
        Face::West,
        Face::Up,
        Face::Down,
        Face::South,
        Face::North,
    ]
    .into_iter()
    .map(move |face| face.side(pos))
    .filter(move |p| dim.contains_y(pos[1]) && dim.contains_y(p[1]))
}
pub fn range_3d(a: BlockPos, b: BlockPos) -> impl Iterator<Item = BlockPos> {
    let range = move |i: usize| a[i].min(b[i])..=a[i].max(b[i]);
    range(0).flat_map(move |x| range(1).flat_map(move |y| range(2).map(move |z| [x, y, z])))
}
