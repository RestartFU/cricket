use anyhow::Result;
use cricket::{
    Config, Server,
    protocol::*,
    rustytunnel::{Dialer, ping},
};
use std::{net::SocketAddr, time::Duration};
use tokio::{sync::oneshot, time::timeout};

async fn client(addr: SocketAddr, name: &str) -> Result<cricket::rustytunnel::Conn> {
    let mut conn = Dialer::offline(name)
        .dial(&format!("http://{addr}"))
        .await?;
    conn.do_spawn().await?;
    assert_eq!(conn.game.items.items.len(), 2109);
    assert_eq!(conn.game.shapes.shapes.len(), 287);
    assert_eq!(conn.game.start.blocks.len(), 125);
    Ok(conn)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_player_server() -> Result<()> {
    timeout(Duration::from_secs(60), async {
        let mut cfg = Config::offline_local();
        cfg.players.maximum_chunk_radius = 2;
        let server = Server::bind(cfg).await?;
        let addr = server.local_addr()?;
        let handle = server.handle();
        let (stop, wait) = oneshot::channel();
        let task = tokio::spawn(server.serve_until(async {
            let _ = wait.await;
        }));
        let alice = client(addr, "Alice").await?;
        let bob = tokio::spawn(client(addr, "Bob"));
        let mut chunk = false;
        let mut creative = false;
        let mut recipes = false;
        let mut player = false;
        while !(chunk && creative && recipes && player) {
            match alice.read_packet().await? {
                AnyPacket::LevelChunk(c) => {
                    assert_eq!(c.sub_chunk_count, 24);
                    chunk = true;
                }
                AnyPacket::CreativeContent(c) => creative = !c.items.is_empty(),
                AnyPacket::CraftingData(c) => recipes |= !c.shaped_recipes.is_empty(),
                AnyPacket::AddPlayer(p) => player = p.username == "Bob",
                _ => {}
            }
        }
        let bob = bob.await??;
        assert_eq!(ping(&format!("http://{addr}")).await?.player_count, 2);
        bob.write_packet(&Text {
            text_type: 1,
            message: "hello".into(),
            source_name: "forged".into(),
            ..Default::default()
        })
        .await?;
        loop {
            if let AnyPacket::Text(text) = alice.read_packet().await?
                && text.message == "hello"
            {
                assert_eq!(text.source_name, "Bob");
                break;
            }
        }
        let id = handle
            .call(|s| {
                s.players()
                    .find(|p| p.identity.display_name == "Alice")
                    .unwrap()
                    .identity
                    .identity
            })
            .await?;
        handle
            .call(move |s| -> Result<()> {
                assert_eq!(s.max_player_count(), 3);
                assert_eq!(s.targets(id, "@a")?.len(), 2);
                assert_eq!(s.targets(id, "@e")?.len(), 2);
                assert_eq!(s.targets(id, "@r")?.len(), 1);
                assert_eq!(s.targets(id, "@s")?, s.targets(id, "aLiCe")?);
                assert_eq!(s.player_by_name("ALICE").unwrap().identity.identity, id);
                assert!(s.targets(id, "nobody").is_err());
                Ok(())
            })
            .await??;
        let player = handle.player(id).await?.unwrap();
        let pos = player
            .call(|world, p| -> Result<_> {
                let [x, y, z] = cricket::world::block_pos(p.data.position);
                let at = [x + 1, y, z];
                let chest = world.registry.block_id("minecraft:chest").unwrap();
                world.set_block(at, chest)?;
                assert!(p.open_block_window(world, at)?);
                Ok(at)
            })
            .await??;
        let window = loop {
            if let AnyPacket::ContainerOpen(open) = alice.read_packet().await? {
                assert_eq!(open.container_position, pos);
                break open.window_id;
            }
        };
        player
            .call(|_, p| p.change_dimension(cricket::world::Dimension::Nether, [0.5, 5., 0.5]))
            .await??;
        let mut closed = false;
        let screen = loop {
            match alice.read_packet().await? {
                AnyPacket::ContainerClose(close) => {
                    closed = close.window_id == window && close.server_side
                }
                AnyPacket::ChangeDimension(change) => {
                    assert!(closed);
                    assert_eq!(change.dimension, 1);
                    break change.loading_screen_id;
                }
                _ => {}
            }
        };
        alice
            .write_packet(&ServerBoundLoadingScreen {
                kind: 2,
                loading_screen_id: screen,
            })
            .await?;
        loop {
            if let AnyPacket::LevelChunk(chunk) = alice.read_packet().await?
                && chunk.dimension == 1
            {
                assert_eq!(chunk.sub_chunk_count, 8);
                break;
            }
        }
        let dim = player
            .after(Duration::from_millis(50), |world, p| {
                (world.dimension.id(), p.changing_dimension())
            })
            .await?;
        assert_eq!(dim, (1, false));
        let _ = tokio::join!(alice.close(), bob.close());
        let _ = stop.send(());
        task.await?
    })
    .await?
}
