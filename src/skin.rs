use crate::{
    protocol::{self, SkinAnimation},
    resource::Texture,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelConfig {
    pub default: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub animated_face: String,
}

impl ModelConfig {
    pub fn decode(data: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Wrapper {
            geometry: Option<ModelConfig>,
        }
        let wrapper: Option<Wrapper> = serde_json::from_slice(data)?;
        Ok(wrapper.and_then(|v| v.geometry).unwrap_or_default())
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&serde_json::json!({"geometry":self}))?)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum AnimationType {
    Head = 1,
    Body32 = 2,
    Body128 = 3,
}

pub struct Animation {
    pub texture: Texture,
    pub kind: AnimationType,
    pub frames: u32,
    pub expression: u32,
}

pub struct Skin {
    pub texture: Texture,
    pub cape: Option<Texture>,
    pub persona: bool,
    pub full_id: String,
    pub model: Vec<u8>,
    pub model_config: ModelConfig,
    pub animations: Vec<Animation>,
}

impl Skin {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        Ok(Self {
            texture: Texture::new(width, height)?,
            cape: None,
            persona: false,
            full_id: Uuid::new_v4().to_string(),
            model: b"{}".to_vec(),
            model_config: ModelConfig::default(),
            animations: Vec::new(),
        })
    }
    pub fn from_protocol(data: protocol::Skin) -> Result<Self> {
        ensure!(!data.skin_id.is_empty(), "empty SkinID");
        let geometry: Value =
            serde_json::from_slice(&data.skin_geometry).context("invalid SkinGeometry")?;
        ensure!(
            geometry.is_object() || geometry.is_null(),
            "expected a skin geometry object"
        );
        let mut animations = Vec::with_capacity(data.animations.len());
        for anim in data.animations {
            let kind = match anim.animation_type {
                1 => AnimationType::Head,
                2 => AnimationType::Body32,
                3 => AnimationType::Body128,
                n => bail!("invalid animation type {n}"),
            };
            animations.push(Animation {
                kind,
                frames: anim.frame_count as u32,
                expression: anim.expression_type,
                texture: Texture::from_rgba(anim.image_width, anim.image_height, anim.image_data)?,
            });
        }
        Ok(Self {
            texture: Texture::from_rgba(
                data.skin_image_width,
                data.skin_image_height,
                data.skin_data,
            )?,
            cape: if data.cape_data.is_empty() {
                None
            } else {
                Some(Texture::from_rgba(
                    data.cape_image_width,
                    data.cape_image_height,
                    data.cape_data,
                )?)
            },
            model_config: ModelConfig::decode(&data.skin_resource_patch)?,
            model: data.skin_geometry,
            persona: data.persona_skin,
            full_id: data.full_id,
            animations,
        })
    }

    pub fn to_protocol(&self) -> Result<protocol::Skin> {
        let uuid = || Uuid::new_v4().to_string();
        Ok(protocol::Skin {
            skin_id: uuid(),
            full_id: if self.full_id.is_empty() {
                uuid()
            } else {
                self.full_id.clone()
            },
            skin_image_width: self.texture.width(),
            skin_image_height: self.texture.height(),
            skin_data: self.texture.pixels().to_vec(),
            skin_resource_patch: self.model_config.encode()?,
            skin_geometry: if self.model.is_empty() {
                b"{}".to_vec()
            } else {
                self.model.clone()
            },
            geometry_data_engine_version: protocol::CURRENT_VERSION.as_bytes().to_vec(),
            persona_skin: self.persona,
            animations: self
                .animations
                .iter()
                .map(|a| SkinAnimation {
                    image_width: a.texture.width(),
                    image_height: a.texture.height(),
                    image_data: a.texture.pixels().to_vec(),
                    frame_count: a.frames as f32,
                    expression_type: a.expression,
                    animation_type: a.kind as u32,
                })
                .collect(),
            cape_id: uuid(),
            cape_image_width: self.cape.as_ref().map_or(0, Texture::width),
            cape_image_height: self.cape.as_ref().map_or(0, Texture::height),
            cape_data: self
                .cape
                .as_ref()
                .map(|t| t.pixels().to_vec())
                .unwrap_or_default(),
            trusted: Some(true),
            override_appearance: true,
            ..Default::default()
        })
    }

    pub fn from_login(data: &Value) -> Result<Self> {
        let string = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        let size = |key: &str| data[key].as_u64().unwrap_or_default() as u32;
        let image = |key: &str| STANDARD.decode(string(key));
        let mut animations = Vec::new();
        if let Some(images) = data["AnimatedImageData"].as_array() {
            for anim in images {
                animations.push(SkinAnimation {
                    image_data: STANDARD
                        .decode(anim["Image"].as_str().context("missing animation image")?)?,
                    image_width: anim["ImageWidth"].as_u64().unwrap_or_default() as u32,
                    image_height: anim["ImageHeight"].as_u64().unwrap_or_default() as u32,
                    frame_count: anim["Frames"].as_f64().unwrap_or(1.) as f32,
                    animation_type: anim["Type"].as_u64().unwrap_or_default() as u32,
                    expression_type: anim["AnimationExpression"].as_u64().unwrap_or_default()
                        as u32,
                });
            }
        }
        let mut model = image("SkinGeometryData")?;
        if model.is_empty() {
            model = b"{}".to_vec();
        }
        Self::from_protocol(protocol::Skin {
            skin_id: string("SkinId"),
            full_id: string("SkinId"),
            persona_skin: data["PersonaSkin"].as_bool().unwrap_or_default(),
            skin_image_width: size("SkinImageWidth"),
            skin_image_height: size("SkinImageHeight"),
            skin_data: image("SkinData")?,
            cape_image_width: size("CapeImageWidth"),
            cape_image_height: size("CapeImageHeight"),
            cape_data: image("CapeData")?,
            skin_resource_patch: image("SkinResourcePatch")?,
            skin_geometry: model,
            animations,
            ..Default::default()
        })
    }
}

#[test]
fn skin_round_trip() -> Result<()> {
    let mut skin = Skin::new(64, 64)?;
    skin.texture.pixels_mut()[0..4].copy_from_slice(&[7, 5, 9, 255]);
    skin.cape = Some(Texture::new(64, 32)?);
    skin.model_config.default = "geometry.humanoid".to_owned();
    skin.animations.push(Animation {
        kind: AnimationType::Head,
        frames: 3,
        expression: 1,
        texture: Texture::new(8, 24)?,
    });
    let copy = Skin::from_protocol(skin.to_protocol()?)?;
    assert_eq!(copy.texture.pixel(0, 0), Some([7, 5, 9, 255]));
    assert_eq!(copy.texture.pixel(64, 64), None);
    assert_eq!(copy.model_config, skin.model_config);
    assert_eq!(copy.animations[0].frames, 3);
    assert!(copy.cape.is_some());
    assert!(ModelConfig::decode(b"{").is_err());
    Ok(())
}
