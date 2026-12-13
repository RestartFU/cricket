use super::*;
use rustytunnel::Dialer;
use tokio::sync::oneshot;

struct Prepare(Stack);
impl Handler for Prepare {
    fn join(&mut self, p: &mut Player) {
        p.data.position[1] -= 1.;
        p.data.inventory.main.set_item(0, self.0.clone()).unwrap();
        p.sync_inventory().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actor_replication_attack_throw_and_collect() -> Result<()> {
    timeout(Duration::from_secs(60), async {
        let mut cfg = Config::offline_local();
        cfg.world.game_mode = 0;
        cfg.players.maximum_chunk_radius = 2;
        let mut server = Server::bind(cfg).await?;
        let addr = server.local_addr()?;
        let mut pos = middle(server.worlds[&0].spawn);
        pos[1] -= 1.;
        let item = Stack::new(server.registry(), "stone", 3)?;
        let snowball = Stack::new(server.registry(), "snowball", 1)?;
        server.set_handler(Prepare(snowball));
        let drop = server.drop_item(0, pos, item);
        let sheep = server
            .spawn_mob(
                0,
                MobKind::Sheep,
                [pos[0] + 2., pos[1], pos[2]],
                SpawnRoute::SpawnEgg,
            )
            .unwrap();
        let hidden = server
            .spawn_mob(1, MobKind::Cow, [pos[0], 50., pos[2]], SpawnRoute::SpawnEgg)
            .unwrap();
        let (stop, done) = oneshot::channel();
        let serving = tokio::spawn(server.serve_until(async {
            let _ = done.await;
        }));
        let mut client = Dialer::offline("ActorTest")
            .dial(&format!("http://{addr}"))
            .await?;
        client.do_spawn().await?;
        let (mut added, mut hit, mut picked, mut removed, mut thrown) =
            (false, false, false, false, false);
        while !(added && hit && picked && removed && thrown) {
            match client.read_packet().await? {
                AnyPacket::AddActor(actor) => {
                    assert_ne!(actor.entity_runtime_id, hidden);
                    if actor.entity_runtime_id == sheep {
                        assert_eq!(actor.entity_type, "minecraft:sheep");
                        client
                            .write_packet(&InventoryTransaction {
                                transaction_data:
                                    InventoryTransactionData::UseItemOnEntityTransactionData(
                                        Box::new(UseItemOnEntityTransactionData {
                                            target_entity_runtime_id: sheep,
                                            action_type: USE_ITEM_ON_ENTITY_ACTION_ATTACK,
                                            ..Default::default()
                                        }),
                                    ),
                                ..Default::default()
                            })
                            .await?;
                        client
                            .write_packet(&InventoryTransaction {
                                transaction_data: InventoryTransactionData::UseItemTransactionData(
                                    Box::new(UseItemTransactionData {
                                        action_type: USE_ITEM_ACTION_CLICK_AIR as u32,
                                        ..Default::default()
                                    }),
                                ),
                                ..Default::default()
                            })
                            .await?;
                    }
                    if actor.entity_type == "minecraft:snowball" {
                        thrown = true;
                    }
                }
                AnyPacket::AddItemActor(item) if item.entity_runtime_id == drop => added = true,
                AnyPacket::TakeItemActor(take) if take.item_entity_runtime_id == drop => {
                    assert_eq!(take.taker_entity_runtime_id, 1);
                    picked = true;
                }
                AnyPacket::RemoveActor(actor) if actor.entity_unique_id == drop as i64 => {
                    removed = true
                }
                AnyPacket::ActorEvent(event)
                    if event.entity_runtime_id == sheep
                        && event.event_type == ACTOR_EVENT_HURT as u8 =>
                {
                    hit = true
                }
                _ => {}
            }
        }
        let _ = client.close().await;
        let _ = stop.send(());
        serving.await?
    })
    .await?
}

#[test]
fn server_terrain_handles_loaded_blocks_light_and_unloaded_edges() -> Result<()> {
    let registry = Arc::new(Registry::vanilla()?);
    let blocks = Arc::new(Blocks::vanilla(&registry)?);
    let dim = Dimension::Overworld;
    let mut level = Level::new(
        dim,
        registry.clone(),
        blocks,
        Box::new(flat(dim, &registry)?),
        None,
    );
    let ground = dim.min_y() + 3;
    level.chunk([0, 0])?;
    assert!(level.solid([1, ground, 1]));
    assert!(!level.solid([1, ground + 1, 1]));
    assert!(level.solid([16, ground + 1, 1]));
    assert!(level.unobstructed(
        [1.5, f64::from(ground + 2), 1.5],
        [3.5, f64::from(ground + 2), 1.5]
    ));
    let rock = registry.block_id("minecraft:stone").unwrap();
    level.set_block([2, ground + 2, 1], rock)?;
    assert!(!level.unobstructed(
        [1.5, f64::from(ground + 2), 1.5],
        [3.5, f64::from(ground + 2), 1.5]
    ));
    level.clock.time = 6000;
    let day = spawn::effective_light(&level, [5, ground + 2, 5]);
    level.clock.time = 18000;
    let night = spawn::effective_light(&level, [5, ground + 2, 5]);
    assert!(day > night);
    Ok(())
}
