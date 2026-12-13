use super::{
    Category, Texture, identifier_path,
    item::{group_name, object},
};
use crate::registry::{BlockState, RegistryBuilder};
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::{BlockEntry, constants::ITEM_ENTRY_VERSION_NONE},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderMethod {
    Opaque,
    AlphaTest,
    Blend,
    DoubleSided,
}

impl RenderMethod {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::AlphaTest => "alpha_test",
            Self::Blend => "blend",
            Self::DoubleSided => "double_sided",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Material {
    pub texture: String,
    pub render_method: RenderMethod,
    pub face_dimming: bool,
    pub ambient_occlusion: f32,
}

impl Material {
    pub fn new(texture: impl Into<String>, render_method: RenderMethod) -> Self {
        Self {
            texture: texture.into(),
            render_method,
            face_dimming: true,
            ambient_occlusion: if matches!(
                render_method,
                RenderMethod::AlphaTest | RenderMethod::Blend
            ) {
                0.
            } else {
                1.
            },
        }
    }

    pub fn encode(&self) -> Value {
        object([
            ("texture", Value::String(self.texture.clone())),
            (
                "render_method",
                Value::String(self.render_method.name().into()),
            ),
            ("face_dimming", Value::Byte(self.face_dimming.into())),
            ("ambient_occlusion", Value::Float(self.ambient_occlusion)),
        ])
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BlockBox {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl BlockBox {
    fn collision(self) -> Value {
        let [x, y, z] = self.min.map(|v| Value::Float(v * 16.));
        let [a, b, c] = self.max.map(|v| Value::Float(v * 16.));
        let dimensions = object([
            ("minX", x),
            ("minY", y),
            ("minZ", z),
            ("maxX", a),
            ("maxY", b),
            ("maxZ", c),
        ]);
        object([
            ("enabled", Value::Byte(1)),
            ("boxes", Value::List(vec![dimensions])),
        ])
    }

    fn selection(self) -> Value {
        let [x, y, z] = self.min.map(|v| v * 16.);
        let size = self
            .max
            .into_iter()
            .zip(self.min)
            .map(|(max, min)| Value::Float(16. * (max - min)))
            .collect();
        let origin = [x - 8., y, z - 8.].map(Value::Float).to_vec();
        object([
            ("enabled", Value::Byte(1)),
            ("origin", Value::List(origin)),
            ("size", Value::List(size)),
        ])
    }
}

#[derive(Clone, Debug, Default)]
pub struct BlockProperties {
    pub collision_box: Option<BlockBox>,
    pub selection_box: Option<BlockBox>,
    pub cube: bool,
    pub geometry: String,
    pub map_colour: String,
    pub materials: BTreeMap<String, Material>,
    pub rotation: [i32; 3],
    pub translation: [f32; 3],
    pub scale: [f32; 3],
    pub components: Compound,
}

impl BlockProperties {
    pub fn encode(&self) -> Compound {
        let mut fields = self.components.clone();
        if let Some(bounds) = self.collision_box {
            fields.insert("minecraft:collision_box".into(), bounds.collision());
        }
        if let Some(bounds) = self.selection_box {
            fields.insert("minecraft:selection_box".into(), bounds.selection());
        }
        if !self.geometry.is_empty() || self.cube {
            let name = if self.geometry.is_empty() {
                "minecraft:geometry.full_block"
            } else {
                &self.geometry
            };
            fields.insert(
                "minecraft:geometry".into(),
                object([("identifier", Value::String(name.into()))]),
            );
        }
        if !self.map_colour.is_empty() {
            fields.insert(
                "minecraft:map_color".into(),
                object([("value", Value::String(self.map_colour.clone()))]),
            );
        }
        if !self.materials.is_empty() {
            let materials = self
                .materials
                .iter()
                .map(|(k, v)| (k.clone(), v.encode()))
                .collect();
            fields.insert(
                "minecraft:material_instances".into(),
                object([
                    ("mappings", Value::Compound(Compound::new())),
                    ("materials", Value::Compound(materials)),
                ]),
            );
        }
        let mut transform = Compound::new();
        if self.rotation != [0; 3] {
            for (key, value) in ["RX", "RY", "RZ"].into_iter().zip(self.rotation) {
                transform.insert(key.into(), Value::Int(value));
            }
        }
        if self.translation != [0.; 3] {
            for (key, value) in ["TX", "TY", "TZ"].into_iter().zip(self.translation) {
                transform.insert(key.into(), Value::Float(value));
            }
        }
        if !transform.is_empty() || self.scale != [0.; 3] {
            let scale = if self.scale == [0.; 3] {
                [1.; 3]
            } else {
                self.scale
            };
            for (key, value) in ["SX", "SY", "SZ"].into_iter().zip(scale) {
                transform.insert(key.into(), Value::Float(value));
            }
            fields.insert(
                "minecraft:transformation".into(),
                Value::Compound(transform),
            );
        }
        fields
    }

    pub fn light(&mut self, emission: u8, dampening: u8) -> &mut Self {
        self.components.insert(
            "minecraft:light_emission".into(),
            object([("emission", Value::Int(emission.into()))]),
        );
        self.components.insert(
            "minecraft:light_dampening".into(),
            object([("lightLevel", Value::Int(dampening.into()))]),
        );
        self
    }

    pub fn mining_seconds(&mut self, seconds: f32) -> &mut Self {
        self.components.insert(
            "minecraft:destructible_by_mining".into(),
            object([("value", Value::Float(seconds))]),
        );
        self
    }

    pub fn friction(&mut self, coefficient: f32) -> &mut Self {
        self.components.insert(
            "minecraft:friction".into(),
            object([("value", Value::Float(coefficient))]),
        );
        self
    }

    pub fn flammability(&mut self, encouragement: i32, flammability: i32) -> &mut Self {
        self.components.insert(
            "minecraft:flammable".into(),
            object([
                ("flame_odds", Value::Int(encouragement)),
                ("burn_odds", Value::Int(flammability)),
            ]),
        );
        self
    }
}

#[derive(Clone, Debug)]
pub struct CustomBlock {
    pub identifier: String,
    pub name: String,
    pub textures: BTreeMap<String, Texture>,
    pub geometry: Option<Vec<u8>>,
    pub category: Category,
    pub group: String,
    pub properties: BlockProperties,
    pub states: BTreeMap<String, Vec<Value>>,
    pub permutations: BTreeMap<String, BlockProperties>,
}

pub(super) fn menu_category(category: Category, group: &str) -> Value {
    object([
        ("category", Value::String(category.name().into())),
        ("group", Value::String(group_name(group))),
    ])
}

impl CustomBlock {
    pub fn new(identifier: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            identifier: identifier.into(),
            name: name.into(),
            category: Category::Construction,
            group: String::new(),
            textures: BTreeMap::new(),
            geometry: None,
            properties: BlockProperties::default(),
            states: BTreeMap::new(),
            permutations: BTreeMap::new(),
        }
    }

    pub fn data(&self, id: i32) -> Result<Compound> {
        identifier_path(&self.identifier)?;
        let mut components = self.properties.encode();
        let mut root = Compound::from([
            ("molangVersion".into(), Value::Int(10)),
            (
                "menu_category".into(),
                menu_category(self.category, &self.group),
            ),
            (
                "vanilla_block_data".into(),
                object([("block_id", Value::Int(id))]),
            ),
        ]);
        if !self.states.is_empty() {
            let mut definitions = Vec::new();
            for (name, values) in &self.states {
                let first = values
                    .first()
                    .context("missing custom block property values")?;
                ensure!(
                    !name.is_empty()
                        && matches!(
                            first,
                            Value::Int(_) | Value::String(_) | Value::Byte(_) | Value::Bool(_)
                        ),
                    "invalid block property {name}"
                );
                for (i, value) in values.iter().enumerate() {
                    ensure!(
                        std::mem::discriminant(value) == std::mem::discriminant(first)
                            && !values[..i].contains(value),
                        "mixed or duplicate values for {name}"
                    );
                }
                definitions.push(object([
                    ("name", Value::String(name.clone())),
                    ("enum", Value::List(values.clone())),
                ]));
            }
            root.insert("properties".into(), Value::List(definitions));
        }
        if !self.permutations.is_empty() {
            components.insert(
                "minecraft:on_player_placing".into(),
                object([("triggerType", Value::String("placement_trigger".into()))]),
            );
            let permutations = self
                .permutations
                .iter()
                .map(|(condition, properties)| {
                    object([
                        ("condition", Value::String(condition.clone())),
                        ("components", Value::Compound(properties.encode())),
                    ])
                })
                .collect();
            root.insert("permutations".into(), Value::List(permutations));
        }
        root.insert("components".into(), Value::Compound(components));
        Ok(root)
    }

    fn palette(&self) -> Result<Vec<BlockState>> {
        let mut states = vec![Compound::new()];
        for (key, values) in &self.states {
            let size = states
                .len()
                .checked_mul(values.len())
                .context("too many block permutations")?;
            ensure!(size <= 65536, "too many block permutations");
            let mut next = Vec::with_capacity(size);
            for state in states {
                for value in values {
                    let mut cell = state.clone();
                    cell.insert(
                        key.clone(),
                        match value {
                            Value::Bool(v) => Value::Byte((*v).into()),
                            other => other.clone(),
                        },
                    );
                    next.push(cell);
                }
            }
            states = next;
        }
        Ok(states
            .into_iter()
            .map(|properties| BlockState {
                name: self.identifier.clone(),
                properties,
                version: 18168865,
            })
            .collect())
    }
}

impl RegistryBuilder {
    pub fn register_block(&mut self, block: CustomBlock) -> Result<i32> {
        ensure!(
            !self.states.iter().any(|v| v.name == block.identifier)
                && !self.blocks.iter().any(|v| v.name == block.identifier),
            "duplicate block {}",
            block.identifier
        );
        let id = self
            .resources
            .next_block_id
            .checked_add(10000)
            .context("block IDs exhausted")?;
        let mut properties = block.data(id)?;
        if let Some(item) = self.resources.registered.get(&block.identifier) {
            properties.insert(
                "menu_category".into(),
                menu_category(item.category, &item.group),
            );
        }
        let states = block.palette()?;
        self.resources.add_block(
            &block.identifier,
            block.name,
            block.textures,
            block.geometry,
        )?;
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|entry| entry.name == block.identifier)
        {
            item.version = ITEM_ENTRY_VERSION_NONE;
            item.component_based = false;
        }
        self.resources.next_block_id += 1;
        self.blocks.push(BlockEntry {
            name: block.identifier,
            properties,
        });
        self.states.extend(states);
        Ok(id)
    }
}
