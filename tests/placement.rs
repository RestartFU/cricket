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

async fn flush(client: &Conn) -> Result<()> {
    client
        .write_packet(&NetworkStackLatency {
            timestamp: 12345,
            needs_response: true,
        })
        .await?;
    loop {
        if let AnyPacket::NetworkStackLatency(reply) = client.read_packet().await?
            && reply.timestamp == 12345
            && !reply.needs_response
        {
            return Ok(());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn placement_respects_live_hitboxes_and_inventory() -> Result<()> {
    timeout(Duration::from_secs(45), async {
        let mut cfg = Config::offline_local();
        cfg.players.maximum_chunk_radius = 1;
        let server = Server::bind(cfg).await?;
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
        flush(&alice).await?;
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
        flush(&alice).await?;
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
        flush(&alice).await?;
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
        let _ = tokio::join!(alice.close(), bob.close());
        handle.call(Server::stop).await?;
        task.await?
    })
    .await?
}
