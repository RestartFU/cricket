use super::{Terrain, movement::add};

pub(super) fn first_block(
    terrain: &impl Terrain,
    start: [f64; 3],
    delta: [f64; 3],
) -> Option<([i32; 3], f64)> {
    let mut cell = start.map(|v| v.floor() as i32);
    let end = add(start, delta).map(|v| v.floor() as i32);
    let step = delta.map(|v| if v < 0. { -1 } else { 1 });
    let interval = delta.map(|v| 1. / v.abs());
    let mut next: [f64; 3] = std::array::from_fn(|i| {
        if delta[i] == 0. {
            return f64::INFINITY;
        }
        let boundary = f64::from(cell[i]) + if step[i] > 0 { 1. } else { 0. };
        (boundary - start[i]) / delta[i]
    });
    loop {
        if let Some(time) = terrain
            .collision_boxes(cell)
            .iter()
            .filter_map(|b| b.translated(cell.map(f64::from)).ray_hit(start, delta))
            .min_by(f64::total_cmp)
        {
            return Some((cell, time));
        }
        let axis = (0..3)
            .filter(|&i| cell[i] != end[i])
            .min_by(|&a, &b| next[a].total_cmp(&next[b]))?;
        if next[axis] > 1. || !next[axis].is_finite() {
            return None;
        }
        cell[axis] = cell[axis].checked_add(step[axis])?;
        next[axis] += interval[axis];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traverses_negative_rays_and_exact_edges() {
        let terrain = |cell| cell == [-3, 0, 0];
        assert_eq!(
            first_block(&terrain, [0.; 3], [-4., 0., 0.]),
            Some(([-3, 0, 0], 0.5))
        );
        assert!(first_block(&terrain, [0.; 3], [-1., 0., 0.]).is_none());
        assert!(first_block(&terrain, [0.; 3], [0.; 3]).is_none());
    }
}
