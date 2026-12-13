pub use crate::server::VirtualWindow;
use crate::{Player, protocol::*};
use anyhow::{Result, ensure};
pub mod debug;
mod form;
mod input;
pub use input::InputLock;
mod scoreboard;
pub use form::{Button, Element, Form, Image};
pub use scoreboard::Scoreboard;

pub struct Title {
    pub text: String,
    pub subtitle: String,
    pub action_bar: String,
    pub fade_in: i32,
    pub duration: i32,
    pub fade_out: i32,
}
impl Title {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            subtitle: String::new(),
            action_bar: String::new(),
            fade_in: 1,
            duration: 40,
            fade_out: 1,
        }
    }
    pub fn packets(&self) -> Result<Vec<RawPacket>> {
        let mut packets = vec![
            SetTitle {
                action_type: 5,
                fade_in_duration: self.fade_in,
                remain_duration: self.duration,
                fade_out_duration: self.fade_out,
                ..Default::default()
            }
            .to_packet()?,
        ];
        for (action_type, text) in [(3, &self.subtitle), (4, &self.action_bar), (2, &self.text)] {
            if !text.is_empty() {
                packets.push(
                    SetTitle {
                        action_type,
                        text: text.clone(),
                        ..Default::default()
                    }
                    .to_packet()?,
                );
            }
        }
        Ok(packets)
    }
}
impl Player {
    pub fn title(&self, title: &Title) -> Result<()> {
        self.send_batch(title.packets()?)
    }
    pub fn boss_bar(&self, title: &str, progress: f32, colour: u8, overlay: u8) -> Result<()> {
        ensure!(
            (0.0..=1.0).contains(&progress) && colour <= 7 && overlay <= 4,
            "invalid boss bar"
        );
        self.send(&BossEvent {
            boss_entity_unique_id: 1,
            event_type: 0,
            boss_bar_title: title.into(),
            health_percentage: progress,
            colour,
            overlay,
            ..Default::default()
        })
    }
    pub fn hide_boss_bar(&self) -> Result<()> {
        self.send(&BossEvent {
            boss_entity_unique_id: 1,
            event_type: 2,
            ..Default::default()
        })
    }
    pub fn transfer(&self, address: impl Into<String>, port: u16) -> Result<()> {
        self.send(&Transfer {
            address: address.into(),
            port,
            ..Default::default()
        })
    }
}
