use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Config {
    pub network: Network,
    pub server: ServerSettings,
    pub world: WorldSettings,
    pub players: Players,
    pub resources: Resources,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Network {
    pub address: String,
    pub transport: Vec<String>,
    #[serde(rename = "NetherNet")]
    pub nethernet: NetherNet,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NetherNet {
    pub address: String,
    pub key_file: PathBuf,
    pub domain: String,
    #[serde(rename = "UDPPorts")]
    pub udp_ports: String,
    #[serde(rename = "PublicIP")]
    pub public_ip: String,
    pub include_loopback: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ServerSettings {
    pub name: String,
    pub auth_enabled: bool,
    pub disable_join_quit_messages: bool,
    pub mute_emote_chat: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct WorldSettings {
    pub folder: PathBuf,
    pub save_data: bool,
    pub relight_block_changes: bool,
    pub random_tick_speed: i32,
    pub game_mode: i32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Players {
    pub max_count: usize,
    pub maximum_chunk_radius: i32,
    pub save_data: bool,
    pub folder: PathBuf,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Resources {
    pub auto_build_pack: bool,
    pub folder: PathBuf,
    pub required: bool,
}
impl Default for Players {
    fn default() -> Self {
        Self {
            max_count: 0,
            maximum_chunk_radius: 32,
            save_data: true,
            folder: "players".into(),
        }
    }
}
impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: "Dragonfly Server".into(),
            auth_enabled: true,
            disable_join_quit_messages: false,
            mute_emote_chat: false,
        }
    }
}
impl Default for WorldSettings {
    fn default() -> Self {
        Self {
            folder: "world".into(),
            save_data: true,
            relight_block_changes: false,
            random_tick_speed: 3,
            game_mode: 1,
        }
    }
}
impl Default for Resources {
    fn default() -> Self {
        Self {
            folder: "resources".into(),
            auto_build_pack: true,
            required: true,
        }
    }
}
impl Default for Network {
    fn default() -> Self {
        Self {
            address: ":19132".into(),
            transport: vec!["nethernet".into()],
            nethernet: NetherNet::default(),
        }
    }
}
impl Default for NetherNet {
    fn default() -> Self {
        Self {
            address: String::new(),
            key_file: "keys/server_identity_key.pem".into(),
            domain: "self".into(),
            udp_ports: "19133".into(),
            public_ip: String::new(),
            include_loopback: false,
        }
    }
}
impl NetherNet {
    pub fn port_range(&self) -> Result<(u16, u16)> {
        let ports = self.udp_ports.as_str();
        let (min, max) = match ports.split_once('-') {
            Some((a, b)) => (a.parse()?, b.parse()?),
            None if ports.is_empty() => (0, 0),
            None => {
                let port = ports.parse()?;
                (port, port)
            }
        };
        ensure!(min <= max, "invalid UDP port range");
        ensure!(min != 0 || max == 0, "port range cannot start at zero");
        if self.include_loopback {
            ensure!(
                min != 0 && min == max,
                "IncludeLoopback requires a single nonzero IPv4 port"
            );
        }
        if !self.public_ip.is_empty() {
            let ip = self.public_ip.parse::<std::net::IpAddr>()?;
            ensure!(
                !self.include_loopback || ip.is_ipv4(),
                "IncludeLoopback requires IPv4"
            );
        }
        Ok((min, max))
    }
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if !path.try_exists()? {
            let config = Self::default();
            fs::write(path, toml::to_string_pretty(&config)?)?;
            return Ok(config);
        }
        let config: Self = toml::from_str(&fs::read_to_string(path)?)?;
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> Result<()> {
        self.network.nethernet.port_range()?;
        self.address()?;
        ensure!(
            self.network
                .transport
                .iter()
                .any(|s| s.eq_ignore_ascii_case("nethernet")),
            "enable nethernet in Network.Transport"
        );
        ensure!(
            (1..=128).contains(&self.players.maximum_chunk_radius),
            "invalid maximum chunk radius"
        );
        ensure!((0..=3).contains(&self.world.game_mode), "invalid game mode");
        Ok(())
    }
    pub fn address(&self) -> Result<SocketAddr> {
        let addr = if self.network.nethernet.address.is_empty() {
            &self.network.address
        } else {
            &self.network.nethernet.address
        };
        if addr.starts_with(':') {
            Ok(format!("0.0.0.0{addr}").parse()?)
        } else {
            Ok(addr.parse()?)
        }
    }
    pub fn offline_local() -> Self {
        let mut cfg = Self::default();
        cfg.server.auth_enabled = false;
        cfg.network.address = "127.0.0.1:0".into();
        cfg.network.nethernet.udp_ports.clear();
        cfg.network.nethernet.key_file.clear();
        cfg.players.save_data = false;
        cfg.world.save_data = false;
        cfg
    }
}
