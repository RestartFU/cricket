use super::{BlockPos, LightRegion};

pub fn blocks_within<'a>(
    region: &'a impl LightRegion,
    [x, _, z]: BlockPos,
    radius: i32,
    targets: &'a [u32],
) -> impl Iterator<Item = BlockPos> + 'a {
    let bounds = |center: i32| {
        (
            center.saturating_sub(radius),
            center.saturating_add(radius).saturating_sub(1),
        )
    };
    let (x0, x1) = bounds(x);
    let (z0, z1) = bounds(z);
    let chunks =
        (x0 >> 4..=x1 >> 4).flat_map(move |cx| (z0 >> 4..=z1 >> 4).map(move |cz| [cx, cz]));
    chunks
        .take_while(move |_| radius > 0 && !targets.is_empty())
        .filter_map(move |cp| region.get_chunk(cp).map(|chunk| (cp, chunk)))
        .flat_map(move |([cx, cz], chunk)| {
            let x = (cx << 4).max(x0)..=((cx << 4) + 15).min(x1);
            let z = (cz << 4).max(z0)..=((cz << 4) + 15).min(z1);
            chunk
                .sub_chunks()
                .iter()
                .enumerate()
                .filter_map(move |(i, sub)| {
                    if sub.empty(chunk.air()) {
                        return None;
                    }
                    let layer = sub.layers().first()?;
                    let y = chunk.sub_y(i)?;
                    layer
                        .palette()
                        .iter()
                        .any(|id| targets.contains(id))
                        .then_some((layer, y))
                })
                .flat_map(move |(layer, base)| {
                    let z = z.clone();
                    x.clone()
                        .flat_map(move |x| {
                            z.clone()
                                .flat_map(move |z| (base..base + 16).map(move |y| [x, y, z]))
                        })
                        .filter(move |&p| targets.contains(&layer.at(p)))
                })
        })
}
