use anyhow::Result;
use cricket::{
    Config, Server,
    item::Stack,
    protocol::{constants::*, *},
    rustytunnel::Dialer,
};
use std::time::Duration;
use tokio::time::{sleep, timeout};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_visible_hand_changes_reach_viewers() -> Result<()> {
    timeout(Duration::from_secs(45), check_hands()).await?
}

async fn check_hands() -> Result<()> {
    let mut cfg = Config::offline_local();
    cfg.players.maximum_chunk_radius = 1;
    let server = Server::bind(cfg).await?;
    let reg = server.registry();
    let sword = Stack::new(reg, "diamond_sword", 1)?;
    let worn = sword.clone().with_damage(1);
    let enchanted = worn.clone().with_forced_enchantment(9, 1)?;
    let named = enchanted.clone().with_custom_name("Edge");
    let apples = Stack::new(reg, "golden_apple", 8)?;
    let empty = Stack::default();
    let log = Stack::new(reg, "oak_log", 1)?;
    let mut rotated = log.item().clone();
    rotated.block_runtime_id = reg
        .states()
        .iter()
        .enumerate()
        .find(|(id, state)| state.name == log.name() && *id as i32 != rotated.block_runtime_id)
        .unwrap()
        .0 as i32;
    let rotated = Stack::from_item(reg, rotated)?;
    let addr = format!("http://{}", server.local_addr()?);
    let handle = server.handle();
    let task = tokio::spawn(server.serve_until(std::future::pending()));
    let mut holder = Dialer::offline("Holder").dial(&addr).await?;
    holder.do_spawn().await?;
    let mut viewer = Dialer::offline("Viewer").dial(&addr).await?;
    viewer.do_spawn().await?;
    while !matches!(viewer.read_packet().await?, AnyPacket::MobEquipment(p) if p.window_id == WINDOW_ID_OFF_HAND as u8)
    {
    }
    while !matches!(holder.read_packet().await?, AnyPacket::AddPlayer(_)) {}
    let id = holder.identity.identity;
    let main = WINDOW_ID_INVENTORY as u8;
    let off = WINDOW_ID_OFF_HAND as u8;
    for (right, left, expected) in [
        (sword, apples.clone(), vec![main, off]),
        (worn.clone(), apples.grow(-1), vec![]),
        (worn.with_count(1), apples.clone(), vec![]),
        (enchanted, apples.clone(), vec![main]),
        (named, empty.clone(), vec![main, off]),
        (apples.clone(), empty.clone(), vec![main]),
        (apples.grow(-1), empty.clone(), vec![]),
        (empty.clone(), empty.clone(), vec![main]),
        (log, empty.clone(), vec![main]),
        (rotated, empty, vec![main]),
    ] {
        let hands = [right.instance(), left.instance()];
        let tick = handle
            .call(move |server| -> Result<_> {
                let p = server.player_mut(id).unwrap();
                p.data.inventory.main.set_item(0, right)?;
                p.data.inventory.offhand.set_item(0, left)?;
                p.sync_inventory()?;
                Ok(server.current_tick())
            })
            .await??;
        while handle.call(|s| s.current_tick()).await? == tick {
            sleep(Duration::from_millis(5)).await;
        }
        handle
            .call(|s| s.player_by_name("Viewer").unwrap().message("synced"))
            .await?;
        let mut windows = vec![];
        loop {
            match viewer.read_packet().await? {
                AnyPacket::MobEquipment(p) => {
                    assert_eq!(p.new_item, hands[usize::from(p.window_id == off)]);
                    windows.push(p.window_id);
                }
                AnyPacket::Text(p) if p.message == "synced" => break,
                _ => {}
            }
        }
        assert_eq!(windows, expected);
        for (window, hand) in [main, off].into_iter().zip(hands) {
            loop {
                if let AnyPacket::InventoryContent(p) = holder.read_packet().await?
                    && p.window_id == u32::from(window)
                {
                    assert_eq!(p.content[0], hand);
                    break;
                }
            }
        }
    }
    let _ = tokio::join!(holder.close(), viewer.close());
    handle.call(Server::stop).await?;
    task.await?
}
