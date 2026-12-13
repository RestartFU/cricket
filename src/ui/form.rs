use super::*;
use serde::Serialize;
use serde_json::Value;
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Form {
    Modal {
        title: String,
        content: String,
        button1: String,
        button2: String,
    },
    #[serde(rename = "form")]
    Menu {
        title: String,
        content: String,
        buttons: Vec<Button>,
    },
    #[serde(rename = "custom_form")]
    Custom {
        title: String,
        content: Vec<Element>,
    },
}
#[derive(Clone, Debug, Serialize)]
pub struct Button {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "lowercase")]
pub enum Image {
    Path(String),
    Url(String),
}
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Element {
    Label {
        text: String,
    },
    Header {
        text: String,
    },
    Divider,
    Input {
        text: String,
        default: String,
        placeholder: String,
    },
    Toggle {
        text: String,
        default: bool,
    },
    Slider {
        text: String,
        min: f64,
        max: f64,
        step: f64,
        default: f64,
    },
    Dropdown {
        text: String,
        options: Vec<String>,
        default: usize,
    },
    StepSlider {
        text: String,
        steps: Vec<String>,
        default: usize,
    },
}

impl Element {
    fn accepts(&self, value: &Value) -> bool {
        match self {
            Self::Label { .. } | Self::Header { .. } | Self::Divider => value.is_null(),
            Self::Input { .. } => value.is_string(),
            Self::Toggle { .. } => value.is_boolean(),
            Self::Slider { min, max, .. } => value.as_f64().is_some_and(|n| n >= *min && n <= *max),
            Self::Dropdown { options, .. } | Self::StepSlider { steps: options, .. } => {
                index(value, options.len())
            }
        }
    }
}
fn index(value: &Value, count: usize) -> bool {
    value.as_u64().is_some_and(|n| n < count as u64)
}
impl Form {
    pub fn request(&self, id: u32) -> Result<ModalFormRequest> {
        Ok(ModalFormRequest {
            form_id: id,
            form_data: serde_json::to_vec(self)?,
        })
    }
    pub fn validate(&self, response: &ModalFormResponse) -> Result<Option<Value>> {
        let Some(bytes) = &response.response_data else {
            return Ok(None);
        };
        let value: Value = serde_json::from_slice(bytes)?;
        if value.is_null() {
            return Ok(None);
        }
        let valid = match self {
            Self::Menu { buttons, .. } => index(&value, buttons.len()),
            Self::Modal { .. } => value.is_boolean(),
            Self::Custom { content, .. } => value.as_array().is_some_and(|v| {
                v.len() == content.len() && content.iter().zip(v).all(|(e, v)| e.accepts(v))
            }),
        };
        ensure!(valid, "invalid form submission");
        Ok(Some(value))
    }
}
