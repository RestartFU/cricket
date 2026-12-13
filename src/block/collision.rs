use super::*;
use crate::{
    entity::Bounds,
    level::Level,
    random::{Xoroshiro128PlusPlus, mix_stafford13},
    world::Face,
};
use rustytunnel::protocol::BlockPos;
use std::sync::LazyLock;

#[derive(Deserialize)]
enum Kind {
    Static,
    Pane,
    WoodFence,
    Fence,
    Bamboo,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Shape {
    boxes: Vec<Bounds>,
    kind: Kind,
    connections: [u8; 3],
}

static SHAPES: LazyLock<HashMap<u32, Shape>> = LazyLock::new(|| {
    serde_json::from_reader(GzDecoder::new(
        &include_bytes!("../../data/collision.json.gz")[..],
    ))
    .expect("invalid block collision models")
});

fn bamboo_offset([x, _, z]: BlockPos) -> [f64; 3] {
    let v = (i64::from(z) * 116129781) ^ (i64::from(x) * 0x2fc20f);
    let mixed = v.wrapping_mul(v.wrapping_mul(42317861).wrapping_add(11));
    let seed = ((mixed >> 16) as i32 as u64) ^ 0x6A09E667F3BCC909;
    let mut rng = Xoroshiro128PlusPlus::new(
        mix_stafford13(seed),
        mix_stafford13(seed.wrapping_add(0x9E3779B97F4A7C15)),
    );
    let offset = |value: u64| f64::from(-0.25 + (value >> 60) as f32 / 30.);
    let x = offset(rng.next_u64());
    rng.next_u64();
    [x, 0., offset(rng.next_u64())]
}

impl Level {
    fn shape(&self, id: u32) -> Option<&'static Shape> {
        SHAPES.get(&self.registry.network_hash(id)?)
    }

    pub fn placement_boxes(&mut self, pos: BlockPos, id: u32) -> Result<Vec<Bounds>> {
        let origin = pos.map(f64::from);
        let Some(shape) = self.shape(id) else {
            return Ok(vec![Bounds::UNIT.translated(origin)]);
        };
        let group = match shape.kind {
            Kind::Static => return Ok(shape.boxes.iter().map(|b| b.translated(origin)).collect()),
            Kind::Bamboo => {
                return Ok(vec![
                    shape.boxes[0]
                        .translated(bamboo_offset(pos))
                        .translated(origin),
                ]);
            }
            Kind::Pane => 0,
            Kind::WoodFence => 1,
            Kind::Fence => 2,
        };
        let post = shape.boxes[0];
        let mut boxes = Vec::with_capacity(2);
        for (axis, sides) in [
            (0, [Face::West, Face::East]),
            (2, [Face::North, Face::South]),
        ] {
            let mut arm = post;
            for side in sides {
                let neighbour = self.block(side.side(pos))?;
                let mask = 1 << (side as u8 - Face::North as u8);
                if self
                    .shape(neighbour)
                    .is_none_or(|s| s.connections[group] & mask != 0)
                {
                    if side == sides[0] {
                        arm.min[axis] = 0.;
                    } else {
                        arm.max[axis] = 1.;
                    }
                }
            }
            if arm != post {
                boxes.push(arm.translated(origin));
            }
        }
        if boxes.is_empty() {
            boxes.push(post.translated(origin));
        }
        Ok(boxes)
    }
}
