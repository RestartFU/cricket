use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Arrow(Vec3),
    Box(Vec3),
    Circle,
    Line(Vec3),
    Sphere,
    Text(String),
    Cylinder {
        base: Vec2,
        top: Vec2,
        height: f32,
    },
    Pyramid {
        width: f32,
        depth: Option<f32>,
        height: f32,
    },
    Ellipsoid(Vec3),
    Cone {
        radii: Vec2,
        height: f32,
    },
}

impl Shape {
    pub fn at(self, location: Vec3) -> PrimitiveShape {
        use ShapeData::*;
        let (kind, data) = match self {
            Self::Line(end) => (
                0,
                LineShape(Box::new(protocol::LineShape {
                    line_end_location: end,
                })),
            ),
            Self::Box(bounds) => (
                1,
                BoxShape(Box::new(protocol::BoxShape { box_bound: bounds })),
            ),
            Self::Sphere => (
                2,
                SphereShape(Box::new(protocol::SphereShape { segments: 20 })),
            ),
            Self::Circle => (
                3,
                SphereShape(Box::new(protocol::SphereShape { segments: 20 })),
            ),
            Self::Text(text) => (
                4,
                TextShape(Box::new(protocol::TextShape {
                    text,
                    depth_test: true,
                    show_backface: true,
                    show_backface_text: true,
                    ..Default::default()
                })),
            ),
            Self::Arrow(end) => (
                5,
                ArrowShape(Box::new(protocol::ArrowShape {
                    arrow_end_location: Some(end),
                    arrow_head_length: Some(1.),
                    arrow_head_radius: Some(0.5),
                    segments: Some(4),
                })),
            ),
            Self::Cylinder { base, top, height } => (
                6,
                CylinderShape(Box::new(protocol::CylinderShape {
                    radius_x: [base[0], top[0]],
                    radius_z: [base[1], top[1]],
                    height,
                    num_segments: 20,
                })),
            ),
            Self::Pyramid {
                width,
                depth,
                height,
            } => (
                7,
                PyramidShape(Box::new(protocol::PyramidShape {
                    width,
                    depth,
                    height,
                })),
            ),
            Self::Ellipsoid(radii) => (
                8,
                EllipsoidShape(Box::new(protocol::EllipsoidShape {
                    radii,
                    segments_per_axis: 20,
                })),
            ),
            Self::Cone { radii, height } => (
                9,
                ConeShape(Box::new(protocol::ConeShape {
                    radii,
                    height,
                    num_segments: 20,
                })),
            ),
        };
        PrimitiveShape {
            kind: Some(kind),
            location: Some(location),
            scale: (!matches!(kind, 0 | 5)).then_some(1.),
            colour: Some([255; 4]),
            extra_shape_data: data,
            ..Default::default()
        }
    }
}
use crate::protocol;
#[derive(Default)]
pub struct Renderer {
    next_id: u64,
    visible: BTreeMap<u64, PrimitiveShape>,
    pending: BTreeMap<u64, PrimitiveShape>,
}

impl Renderer {
    pub fn add(&mut self, mut shape: PrimitiveShape) -> u64 {
        if shape.network_id == 0 {
            loop {
                self.next_id = self.next_id.wrapping_add(1).max(1);
                if !self.visible.contains_key(&self.next_id) {
                    break;
                }
            }
            shape.network_id = self.next_id;
        }
        let id = shape.network_id;
        self.visible.insert(id, shape.clone());
        self.pending.insert(id, shape);
        id
    }
    pub fn remove(&mut self, id: u64) -> bool {
        if self.visible.remove(&id).is_none() {
            return false;
        }
        self.pending.insert(
            id,
            PrimitiveShape {
                network_id: id,
                ..Default::default()
            },
        );
        true
    }
    pub fn clear(&mut self) {
        for id in std::mem::take(&mut self.visible).into_keys() {
            self.pending.insert(
                id,
                PrimitiveShape {
                    network_id: id,
                    ..Default::default()
                },
            );
        }
    }
    pub fn visible(&self) -> impl Iterator<Item = &PrimitiveShape> {
        self.visible.values()
    }
    pub(crate) fn updates(&mut self, dimension: i32, own_id: u64) -> Option<PrimitiveShapes> {
        if self.pending.is_empty() {
            return None;
        }
        Some(PrimitiveShapes {
            shapes: std::mem::take(&mut self.pending)
                .into_values()
                .map(|mut shape| {
                    shape.dimension_id = Some(dimension);
                    if shape.attached_to_entity_id == Some(own_id as i64) {
                        shape.attached_to_entity_id = Some(1);
                    }
                    shape
                })
                .collect(),
        })
    }
}

#[test]
fn all_primitives_encode_and_clear() -> Result<()> {
    let mut r = Renderer::default();
    for shape in [
        Shape::Arrow([1.; 3]),
        Shape::Box([2.; 3]),
        Shape::Circle,
        Shape::Line([1.; 3]),
        Shape::Sphere,
        Shape::Text("Test".into()),
        Shape::Cylinder {
            base: [1.; 2],
            top: [1.; 2],
            height: 2.,
        },
        Shape::Pyramid {
            width: 1.,
            depth: None,
            height: 1.,
        },
        Shape::Ellipsoid([1.; 3]),
        Shape::Cone {
            radii: [1.; 2],
            height: 2.,
        },
    ] {
        r.add(shape.at([0.; 3]));
    }
    let shapes = r.updates(2, 23).unwrap();
    assert_eq!(shapes.shapes.len(), 10);
    let wire = shapes.to_packet()?;
    let decoded = AnyPacket::decode(wire.header.id, &wire.payload)?;
    assert!(matches!(decoded,AnyPacket::PrimitiveShapes(p) if *p==shapes));
    assert!(r.updates(2, 23).is_none());
    r.clear();
    assert_eq!(r.visible().count(), 0);
    assert!(
        r.updates(2, 23)
            .unwrap()
            .shapes
            .iter()
            .all(|s| s.kind.is_none())
    );
    Ok(())
}
