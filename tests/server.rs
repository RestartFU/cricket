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
        let bob_id = bob.identity.identity;
        for destination in [
            cricket::world::Dimension::Overworld,
            cricket::world::Dimension::Nether,
            cricket::world::Dimension::Overworld,
        ] {
            handle
                .call(move |s| -> Result<()> {
                    for id in [id, bob_id] {
                        s.player_mut(id)
                            .unwrap()
                            .change_dimension(destination, [0.5, 60., 0.5])?;
                    }
                    Ok(())
                })
                .await??;
            let mut changed = false;
            loop {
                match alice.read_packet().await? {
                    AnyPacket::ChangeDimension(c) => {
                        assert_eq!(c.dimension, destination.id());
                        changed = true;
                    }
                    AnyPacket::AddPlayer(p) if p.username == "Bob" => {
                        assert!(changed);
                        break;
                    }
                    _ => {}
                }
            }
            assert_eq!(player.call(|w, _| w.dimension).await?, destination);
        }
        let _ = tokio::join!(alice.close(), bob.close());
        let _ = stop.send(());
        task.await?
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inventory_and_diagnostic_packets_over_nethernet() -> Result<()> {
    use cricket::{item::Stack, rustytunnel::nbt::Value, world::block_pos};
    use packet::book_edit::constants::*;

    struct Monitor(Option<oneshot::Sender<f32>>);
    impl cricket::Handler for Monitor {
        fn diagnostics(&mut self, player: &mut cricket::Player, data: &ServerBoundDiagnostics) {
            assert_eq!(player.identity.display_name, "Alex");
            self.0
                .take()
                .unwrap()
                .send(data.average_frames_per_second)
                .unwrap();
        }
    }
    timeout(Duration::from_secs(45), async {
        let mut cfg = Config::offline_local();
        cfg.players.maximum_chunk_radius = 1;
        let mut server = Server::bind(cfg).await?;
        let (send, receive) = oneshot::channel();
        server.set_handler(Monitor(Some(send)));
        let handle = server.handle();
        let addr = server.local_addr()?;
        let task = tokio::spawn(server.serve_until(std::future::pending()));
        let client = client(addr, "Alex").await?;
        while !matches!(client.read_packet().await?, AnyPacket::LevelChunk(_)) {}
        let player = handle.player(client.identity.identity).await?.unwrap();
        client
            .write_packet(&ServerBoundDiagnostics {
                average_frames_per_second: 59.5,
                ..Default::default()
            })
            .await?;
        assert_eq!(receive.await?, 59.5);
        let position = player
            .call(|level, p| -> Result<_> {
                p.set_game_mode(1)?;
                p.data
                    .inventory
                    .main
                    .set_item(0, Stack::new(&level.registry, "writable_book", 1)?)?;
                p.sync_inventory()?;
                let [x, y, z] = block_pos(p.data.position);
                let pos = [x + 2, y, z];
                level.set_block(
                    pos,
                    level.registry.block_id("minecraft:diamond_block").unwrap(),
                )?;
                Ok(pos)
            })
            .await??;
        client
            .write_packet(&BookEdit {
                action_type: BOOK_ACTION_REPLACE_PAGE as u32,
                text: "Hello".into(),
                ..Default::default()
            })
            .await?;
        client
            .write_packet(&BookEdit {
                action_type: BOOK_ACTION_SIGN as u32,
                title: "Journal".into(),
                author: "Alex".into(),
                ..Default::default()
            })
            .await?;
        client
            .write_packet(&BlockPickRequest {
                position,
                ..Default::default()
            })
            .await?;
        let mut signed = false;
        loop {
            match client.read_packet().await? {
                AnyPacket::InventoryContent(inv) if inv.window_id == 0 => {
                    signed |= inv.content[0].stack.nbt_data.get("title")
                        == Some(&Value::String("Journal".into()));
                }
                AnyPacket::PlayerHotBar(bar)
                    if bar.select_hot_bar_slot && bar.selected_hot_bar_slot == 1 =>
                {
                    break;
                }
                _ => {}
            }
        }
        assert!(signed);
        player
            .call(|_, p| -> Result<()> {
                let inventory = &p.data.inventory;
                assert_eq!(inventory.held().name(), "minecraft:diamond_block");
                let book = inventory.main.item(0)?;
                assert_eq!(book.book_pages(), ["Hello"]);
                assert_eq!(book.name(), "minecraft:written_book");
                Ok(())
            })
            .await??;
        client.close().await?;
        handle.call(Server::stop).await?;
        task.await?
    })
    .await?
}

#[tokio::test]
async fn queued_actor_calls_follow_transfers_and_stop_on_removal() -> Result<()> {
    let mut server = Server::bind(Config::offline_local()).await?;
    let id = server.drop_item(
        0,
        [0.5, 64., 0.5],
        cricket::item::Stack::new(server.registry(), "stone", 1)?,
    );
    let handle = server.handle();
    let task = tokio::spawn(server.serve_until(std::future::pending()));
    let (before, after, removed, late) = tokio::join!(
        biased;
        handle.call_actor(id, |world, actor| {
            actor.dimension = 1;
            world.dimension.id()
        }),
        handle.call_actor(id, |world, _| world.dimension.id()),
        handle.call(move |s| s.actors.remove(id).is_some()),
        handle.call_actor(id, |_, _| ()),
    );
    assert_eq!(before?, 0);
    assert_eq!(after?, 1);
    assert!(removed?);
    assert_eq!(late.unwrap_err().to_string(), "actor removed");
    handle.call(Server::stop).await?;
    task.await?
}
