use anyhow::Result;
use cricket::{Config, Server, protocol::AnyPacket, rustytunnel::Dialer};
use std::{fs, net::UdpSocket, time::Duration};
use tokio::time::timeout;
use uuid::Uuid;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_saves_connected_player_and_world() -> Result<()> {
    let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let mut cfg = Config::offline_local();
    cfg.world.save_data = true;
    cfg.world.folder = path.join("world");
    cfg.players.save_data = true;
    cfg.players.maximum_chunk_radius = 1;
    cfg.players.folder = path.join("players");
    cfg.resources.folder = path.join("resources");
    let key = path.join("keys/server.pem");
    cfg.network.nethernet.key_file = key.clone();
    cfg.network.nethernet.include_loopback = true;
    cfg.network.nethernet.udp_ports = UdpSocket::bind("127.0.0.1:0")?
        .local_addr()?
        .port()
        .to_string();
    let dialer = Dialer::offline("Alex");
    timeout(Duration::from_secs(60), async {
        session(cfg.clone(), &dialer, false).await?;
        let identity = fs::read(&key)?;
        session(cfg, &dialer, true).await?;
        assert!(identity == fs::read(key)?);
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    fs::remove_dir_all(path)?;
    Ok(())
}

async fn session(cfg: Config, dialer: &Dialer, restarted: bool) -> Result<()> {
    let server = Server::bind(cfg).await?;
    let addr = server.local_addr()?;
    let handle = server.handle();
    let task = tokio::spawn(server.serve_until(std::future::pending()));
    let mut client = dialer.dial(&format!("http://{addr}")).await?;
    client.do_spawn().await?;
    while !matches!(client.read_packet().await?, AnyPacket::LevelChunk(_)) {}
    let player = handle.player(dialer.identity.identity).await?.unwrap();
    player
        .call(move |world, p| -> Result<()> {
            let pos = [2, 48, 2];
            let block = world.registry.block_id("minecraft:diamond_block").unwrap();
            if restarted {
                assert_eq!(world.block(pos)?, block);
                assert_eq!(p.data.persistent_data("demo:key"), Some(&[0, 255, 128][..]));
                assert_eq!(p.data.living.experience.total(), 400);
            } else {
                world.set_block(pos, block)?;
                p.data
                    .set_persistent_data("demo:key", Some(&[0, 255, 128]))?;
                p.data.living.experience.add(400);
            }
            Ok(())
        })
        .await??;
    handle.call(Server::stop).await?;
    task.await??;
    client.close().await?;
    Ok(())
}
