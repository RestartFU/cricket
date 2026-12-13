use anyhow::Result;
use cricket::{
    Config, Server,
    item::Stack,
    protocol::{constants::*, *},
    rustytunnel::{Conn, Dialer},
    world::Face,
};
use std::{net::SocketAddr, time::Duration};
use tokio::time::timeout;

async fn connect(addr: SocketAddr, name: &str) -> Result<Conn> {
    let mut client = Dialer::offline(name)
        .dial(&format!("http://{addr}"))
        .await?;
    client.do_spawn().await?;
    while !matches!(client.read_packet().await?, AnyPacket::LevelChunk(_)) {}
    Ok(client)
}

fn action(pos: BlockPos) -> UseItemTransactionData {
    UseItemTransactionData {
        action_type: USE_ITEM_ACTION_CLICK_BLOCK as u32,
        block_position: Face::Down.side(pos),
        block_face: Face::Up as i32,
        ..Default::default()
    }
}

async fn place(client: &Conn, pos: BlockPos) -> Result<()> {
    client
        .write_packet(&InventoryTransaction {
            transaction_data: InventoryTransactionData::UseItemTransactionData(Box::new(action(
                pos,
            ))),
            ..Default::default()
        })
        .await
}

async fn placement_sounds(client: &Conn) -> Result<Vec<LevelSoundEvent>> {
    let mut sounds = vec![];
    client
        .write_packet(&NetworkStackLatency {
            timestamp: 12345,
            needs_response: true,
        })
        .await?;
    loop {
        match client.read_packet().await? {
            AnyPacket::LevelSoundEvent(sound) if sound.sound_type == SOUND_EVENT_PLACE => {
                sounds.push(*sound)
            }
            AnyPacket::NetworkStackLatency(reply)
                if reply.timestamp == 12345 && !reply.needs_response =>
            {
                return Ok(sounds);
            }
            _ => {}
        }
    }
}

fn placement(pos: BlockPos, id: u32) -> LevelSoundEvent {
    LevelSoundEvent {
        sound_type: "place".into(),
        position: pos.map(|v| v as f32),
        extra_data: id as i32,
        entity_type: ":".into(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn placement_respects_hitboxes_inventory_and_sound_visibility() -> Result<()> {
    timeout(Duration::from_secs(45), async {
        let mut cfg = Config::offline_local();
        cfg.players.maximum_chunk_radius = 1;
        let server = Server::bind(cfg).await?;
        let stone = server.registry().block_id("minecraft:stone").unwrap();
        let dirt = server.registry().block_id("minecraft:dirt").unwrap();
        let addr = server.local_addr()?;
        let handle = server.handle();
        let task = tokio::spawn(server.serve_until(std::future::pending()));
        let alice = connect(addr, "Alice").await?;
        let bob = connect(addr, "Bob").await?;
        let player = handle.player(alice.identity.identity).await?.unwrap();
        let other = handle.player(bob.identity.identity).await?.unwrap();
        other.call(|_, p| p.teleport([3.5, 60., 0.5])).await??;
        player
            .call(|world, p| -> Result<()> {
                p.teleport([0.5, 60., 0.5])?;
                p.set_game_mode(1)?;
                p.data
                    .inventory
                    .main
                    .set_item(0, Stack::new(&world.registry, "stone", 6)?)?;
                let support = world.registry.block_id("minecraft:dirt").unwrap();
                for x in -1..=4 {
                    world.set_block([x, 59, 0], support)?;
                }
                world.set_block([0, 61, -1], support)?;
                Ok(())
            })
            .await??;
        let mut head = action([0, 61, 0]);
        head.block_position = [0, 61, -1];
        head.block_face = Face::South as i32;
        alice
            .write_packet(&InventoryTransaction {
                transaction_data: InventoryTransactionData::UseItemTransactionData(Box::new(head)),
                ..Default::default()
            })
            .await?;
        place(&alice, [0, 60, 0]).await?;
        assert!(placement_sounds(&alice).await?.is_empty());
        assert!(placement_sounds(&bob).await?.is_empty());
        player
            .call(|world, p| -> Result<()> {
                assert_eq!(world.block([0, 61, 0])?, world.registry.air());
                assert_eq!(world.block([0, 60, 0])?, world.registry.air());
                p.set_game_mode(0)?;
                Ok(())
            })
            .await??;
        alice
            .write_packet(&PlayerAuthInput {
                tick: 1,
                position: [1.25, 61.62, 0.5],
                item_interaction_data: Some(action([1, 60, 0])),
                ..Default::default()
            })
            .await?;
        place(&alice, [0, 60, 0]).await?;
        place(&alice, [3, 60, 0]).await?;
        place(&alice, [2, 60, 0]).await?;
        let expected = [placement([2, 60, 0], stone)];
        assert_eq!(placement_sounds(&alice).await?, expected);
        assert_eq!(placement_sounds(&bob).await?, expected);
        player
            .call(|world, p| -> Result<()> {
                for x in [0, 1, 3] {
                    assert_eq!(world.block([x, 60, 0])?, world.registry.air());
                }
                assert_eq!(
                    world.block([2, 60, 0])?,
                    world.registry.block_id("minecraft:stone").unwrap()
                );
                assert_eq!(p.data.inventory.held().count(), 5);
                Ok(())
            })
            .await??;
        other.call(|_, p| p.set_game_mode(3)).await??;
        place(&alice, [3, 60, 0]).await?;
        let expected = [placement([3, 60, 0], stone)];
        assert_eq!(placement_sounds(&alice).await?, expected);
        assert_eq!(placement_sounds(&bob).await?, expected);
        player
            .call(|world, p| -> Result<()> {
                assert_eq!(
                    world.block([3, 60, 0])?,
                    world.registry.block_id("minecraft:stone").unwrap()
                );
                assert_eq!(p.data.inventory.held().count(), 4);
                Ok(())
            })
            .await??;
        player
            .call(|world, p| -> Result<()> {
                p.set_game_mode(1)?;
                p.data
                    .inventory
                    .main
                    .set_item(0, Stack::new(&world.registry, "dirt", 1)?)?;
                Ok(())
            })
            .await??;
        alice
            .write_packet(&PlayerAuthInput {
                tick: 2,
                position: [1.25, 61.62, 0.5],
                item_interaction_data: Some(action([4, 60, 0])),
                ..Default::default()
            })
            .await?;
        let expected = [placement([4, 60, 0], dirt)];
        assert_eq!(placement_sounds(&alice).await?, expected);
        assert_eq!(placement_sounds(&bob).await?, expected);
        other.call(|_,p| p.teleport([80.5,60.,0.5])).await??;
        while !matches!(bob.read_packet().await?, AnyPacket::LevelChunk(chunk) if chunk.position == [5,0]) {}
        place(&alice,[4,60,0]).await?;
        place(&alice,[-1,60,0]).await?;
        assert_eq!(placement_sounds(&alice).await?,[placement([-1,60,0],dirt)]);
        assert!(placement_sounds(&bob).await?.is_empty());
        let _ = tokio::join!(alice.close(), bob.close());
        handle.call(Server::stop).await?;
        task.await?
    })
    .await?
}
