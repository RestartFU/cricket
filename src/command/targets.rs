use crate::{Player, Server};
use anyhow::{Context, Result};
use rand::seq::IndexedRandom;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Player {
        id: Uuid,
        name: String,
        position: [f64; 3],
    },
    Actor {
        runtime_id: u64,
        position: [f64; 3],
    },
}

impl Target {
    fn from_player(p: &Player) -> Self {
        Self::Player {
            id: p.identity.identity,
            name: p.identity.display_name.clone(),
            position: p.data.position,
        }
    }
    pub fn position(&self) -> [f64; 3] {
        match self {
            Self::Player { position, .. } | Self::Actor { position, .. } => *position,
        }
    }
}

impl Server {
    pub fn targets(&self, source: Uuid, selector: &str) -> Result<Vec<Target>> {
        let origin = self.player(source).context("command source disconnected")?;
        let dim = origin.data.dimension;
        let mut players = self.players().filter(|p| p.data.dimension == dim);
        Ok(match selector.as_bytes().get(..2) {
            Some(b"@s") => vec![Target::from_player(origin)],
            Some(b"@p") => players
                .min_by(|a, b| {
                    let distance = |p: &Player| {
                        origin
                            .data
                            .position
                            .iter()
                            .zip(p.data.position)
                            .map(|(x, y)| (x - y).powi(2))
                            .sum::<f64>()
                    };
                    distance(a).total_cmp(&distance(b))
                })
                .map(Target::from_player)
                .into_iter()
                .collect(),
            Some(b"@a") => players.map(Target::from_player).collect(),
            Some(b"@r") => players
                .collect::<Vec<_>>()
                .choose(&mut rand::rng())
                .map(|p| Target::from_player(p))
                .into_iter()
                .collect(),
            Some(b"@e") => players
                .map(Target::from_player)
                .chain(self.actors.iter().filter(|(_, a)| a.dimension == dim).map(
                    |(runtime_id, a)| Target::Actor {
                        runtime_id,
                        position: a.body().position,
                    },
                ))
                .collect(),
            _ => vec![Target::from_player(
                players
                    .find(|p| p.identity.display_name.to_lowercase() == selector.to_lowercase())
                    .context("player not found")?,
            )],
        })
    }
}
