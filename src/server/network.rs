use crate::Config;
use anyhow::{Context, Result};
use p384::{
    SecretKey,
    pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding},
};
use rustytunnel::{
    ListenConfig, Listener, login,
    nethernet::{
        Identity,
        webrtc::{
            api::setting_engine::SettingEngine,
            ice::{
                udp_mux::{UDPMux, UDPMuxDefault, UDPMuxParams},
                udp_network::{EphemeralUDP, UDPNetwork},
            },
            ice_transport::ice_candidate_type::RTCIceCandidateType,
        },
    },
    resource::Pack,
    service::Discovery,
};
use std::{fs, io::Write, path::Path, sync::Arc, time::Duration};
use tokio::net::UdpSocket;

fn key(path: &Path) -> Result<SecretKey> {
    if path.as_os_str().is_empty() {
        return Ok(login::generate_key());
    }
    if path.try_exists()? {
        return Ok(SecretKey::from_pkcs8_pem(&fs::read_to_string(path)?)?);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let key = login::generate_key();
    options
        .open(path)?
        .write_all(key.to_pkcs8_pem(LineEnding::LF)?.as_bytes())?;
    Ok(key)
}

#[derive(Default)]
pub(super) struct UdpPort(Option<Arc<UDPMuxDefault>>);

impl UdpPort {
    pub async fn close(&mut self) -> Result<()> {
        if let Some(mux) = &self.0 {
            mux.close().await?;
            self.0 = None;
        }
        Ok(())
    }
}

impl Drop for UdpPort {
    fn drop(&mut self) {
        if let Some(mux) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                let _ = mux.close().await;
            });
        }
    }
}

pub(super) async fn listen(config: &Config, mut packs: Vec<Pack>) -> Result<(Listener, UdpPort)> {
    let mut port = UdpPort::default();
    let mut options = if config.server.auth_enabled {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?;
        let authorization = Discovery::discover(&http).await?.authorization()?;
        ListenConfig::online(authorization.verifier(&http).await?)
    } else {
        ListenConfig::offline()
    };
    options.nethernet.accept_timeout = Some(options.timeout);
    options.motd = config.server.name.clone();
    options.require_packs = config.resources.required;
    if config.resources.folder.is_dir() {
        let mut files =
            fs::read_dir(&config.resources.folder)?.collect::<std::io::Result<Vec<_>>>()?;
        files.sort_by_key(|f| f.path());
        for file in files {
            let path = file.path();
            if path.join("manifest.json").is_file()
                || matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("mcpack" | "zip")
                )
            {
                packs.push(
                    Pack::read_path(&path)
                        .with_context(|| format!("resource pack {}", path.display()))?,
                );
            }
        }
    }
    options.packs = packs;
    let net = &config.network.nethernet;
    let key = key(&net.key_file)?;
    let domain = net.domain.clone();
    options.nethernet.issue_server_identity = Some(Arc::new(move |()| {
        let key = p384::ecdsa::SigningKey::from(&key);
        let domain = domain.clone();
        Box::pin(async move { Identity::server(key, domain) })
    }));
    let address = config.address()?;
    let (min, max) = net.port_range()?;
    if min != 0 || !net.public_ip.is_empty() {
        let mut settings = SettingEngine::default();
        if !net.public_ip.is_empty() {
            settings.set_nat_1to1_ips(vec![net.public_ip.clone()], RTCIceCandidateType::Host);
        }
        if net.include_loopback {
            settings.set_include_loopback_candidate(true);
            settings.set_ip_filter(Box::new(|ip| ip.is_loopback() && ip.is_ipv4()));
        } else if min != 0 && min == max && !address.ip().is_unspecified() {
            settings.set_ip_filter(Box::new(move |ip| ip == address.ip()));
        }
        if min != 0 && min == max {
            let mut addr = address;
            if net.include_loopback {
                addr = std::net::SocketAddr::from(([0; 4], min));
            }
            addr.set_port(min);
            let udp = UdpSocket::bind(addr).await?;
            let mux = UDPMuxDefault::new(UDPMuxParams::new(udp));
            settings.set_udp_network(UDPNetwork::Muxed(mux.clone()));
            port.0 = Some(mux);
        } else if min != 0 {
            settings.set_udp_network(UDPNetwork::Ephemeral(EphemeralUDP::new(min, max)?));
        }
        options.nethernet.transport.settings = Some(settings);
    }
    Ok((options.listen(address)?, port))
}
