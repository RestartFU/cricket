use anyhow::Result;
use cricket::{
    Config, Server,
    item::{Inventory, Stack},
    protocol::{constants::*, *},
    rustytunnel::{Conn, Dialer},
    ui::{Form, VirtualWindow},
};
use std::time::Duration;
use tokio::time::timeout;

fn slot(container: i32, slot: u8, stack_network_id: i32) -> StackRequestSlotInfo {
    StackRequestSlotInfo {
        container: FullContainerName {
            container_id: container as u8,
            ..Default::default()
        },
        slot,
        stack_network_id,
    }
}

fn take(request_id: i32, container: i32, id: i32) -> ItemStackRequestData {
    ItemStackRequestData {
        request_id,
        actions: vec![StackRequestAction::TakeStackRequestAction(Box::new(
            TakeStackRequestAction {
                transfer_stack_request_action: TransferStackRequestAction {
                    source: slot(container, 1, id),
                    destination: slot(CONTAINER_CURSOR, 0, 0),
                    count: 1,
                },
            },
        ))],
        ..Default::default()
    }
}

async fn next(client: &Conn) -> Result<AnyPacket> {
    loop {
        let packet = client.read_packet().await?;
        match &packet {
            AnyPacket::VirtualContainerOpen(_)
            | AnyPacket::VirtualContainerClose(_)
            | AnyPacket::InventorySlot(_)
            | AnyPacket::ItemStackResponse(_)
            | AnyPacket::ContainerOpen(_)
            | AnyPacket::ModalFormRequest(_) => return Ok(packet),
            AnyPacket::InventoryContent(p) if (1..100).contains(&p.window_id) => return Ok(packet),
            _ => {}
        }
    }
}

async fn acknowledge(client: &Conn, session_id: u64) -> Result<()> {
    client
        .write_packet(&VirtualContainerClose {
            session_id,
            kind: VIRTUAL_CONTAINER_CLOSE_KIND_CLOSED as u8,
            ..Default::default()
        })
        .await?;
    assert!(
        matches!(next(client).await?, AnyPacket::VirtualContainerClose(p)
        if p.session_id == session_id && i32::from(p.kind) == VIRTUAL_CONTAINER_CLOSE_KIND_CONFIRMED)
    );
    Ok(())
}

#[test]
fn virtual_window_slot_limit() {
    assert!(VirtualWindow::new("", Inventory::new(1)).is_ok());
    assert!(VirtualWindow::new("", Inventory::new(54)).is_ok());
    assert!(VirtualWindow::new("", Inventory::new(55)).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn virtual_window_session_over_nethernet() -> Result<()> {
    timeout(Duration::from_secs(45), exercise_windows()).await?
}

async fn exercise_windows() -> Result<()> {
    let mut config = Config::offline_local();
    config.players.maximum_chunk_radius = 1;
    let server = Server::bind(config).await?;
    let addr = server.local_addr()?;
    let handle = server.handle();
    let diamond = Stack::new(server.registry(), "diamond", 1)?;
    let id = diamond.id();
    let mut inventory = Inventory::new(9);
    inventory.set_item(1, diamond)?;
    let task = tokio::spawn(server.serve_until(std::future::pending()));
    let mut client = Dialer::offline("Alex")
        .dial(&format!("http://{addr}"))
        .await?;
    client.do_spawn().await?;
    while !matches!(client.read_packet().await?, AnyPacket::LevelChunk(_)) {}
    let player = handle.player(client.identity.identity).await?.unwrap();
    let menu = VirtualWindow::new(format!("{}é", "a".repeat(255)), inventory.clone())?
        .on_click(|p, world, index| {
            assert_eq!(index, 1);
            p.set_virtual_item(2, Stack::new(&world.registry, "emerald", 1)?)
        })
        .on_close(|_, _, _| panic!("in-place replacement closed the menu"));
    player
        .call(move |_, p| p.open_virtual_window(menu))
        .await??;
    let AnyPacket::VirtualContainerOpen(first) = next(&client).await? else {
        anyhow::bail!("expected menu")
    };
    assert_eq!(first.title, "a".repeat(255));
    assert_eq!(first.content, vec![ItemInstance::default(); 9]);
    assert!(
        matches!(next(&client).await?, AnyPacket::InventoryContent(p) if p.content[1].stack_network_id == id)
    );
    client
        .write_packet(&ItemStackRequest {
            requests: vec![
                take(1, CONTAINER_VIRTUAL_CONTAINER, id + 1),
                take(2, CONTAINER_LEVEL_ENTITY, id),
                ItemStackRequestData {
                    request_id: 3,
                    actions: vec![StackRequestAction::DropStackRequestAction(Box::new(
                        DropStackRequestAction {
                            source: slot(CONTAINER_VIRTUAL_CONTAINER, 1, id),
                            count: 1,
                            ..Default::default()
                        },
                    ))],
                    ..Default::default()
                },
                take(4, CONTAINER_VIRTUAL_CONTAINER, id),
            ],
        })
        .await?;
    for request in 1..=4 {
        assert!(
            matches!(next(&client).await?, AnyPacket::ItemStackResponse(p)
            if p.responses[0].request_id == request && p.responses[0].status != 0)
        );
    }
    assert!(
        matches!(next(&client).await?, AnyPacket::InventorySlot(p) if p.window_id == u32::from(first.window_id) && p.slot == 2)
    );
    let editable = VirtualWindow::new("Storage", inventory)?.on_changed(|p, _, slots| {
        assert_eq!(slots, [1]);
        assert_eq!(p.data.inventory.ui().item(0)?.count(), 1);
        p.open_virtual_window(VirtualWindow::new("Next", Inventory::new(9))?)
    });
    player
        .call(move |_, p| {
            assert!(p.data.inventory.ui().is_empty());
            assert_eq!(p.virtual_window().unwrap().inventory().item(1)?.id(), id);
            p.open_virtual_window(editable)
        })
        .await??;
    assert!(
        matches!(next(&client).await?, AnyPacket::InventoryContent(p) if p.window_id == u32::from(first.window_id))
    );
    client
        .write_packet(&ItemStackRequest {
            requests: vec![
                take(5, CONTAINER_VIRTUAL_CONTAINER, id),
                ItemStackRequestData {
                    request_id: 6,
                    ..Default::default()
                },
            ],
        })
        .await?;
    assert!(
        matches!(next(&client).await?, AnyPacket::ItemStackResponse(p) if p.responses[0].status == 0)
    );
    assert!(matches!(next(&client).await?, AnyPacket::InventoryContent(p) if p.content.len() == 9));
    assert!(
        matches!(next(&client).await?, AnyPacket::ItemStackResponse(p) if p.responses[0].request_id == 6 && p.responses[0].status != 0)
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    player
        .call(move |_, p| {
            p.open_virtual_window(VirtualWindow::new("Large", Inventory::new(54))?.on_close(
                move |_, _, by_client| {
                    tx.send(by_client).unwrap();
                    Ok(())
                },
            ))
        })
        .await??;
    assert!(
        matches!(next(&client).await?, AnyPacket::VirtualContainerClose(p) if p.session_id == first.session_id && i32::from(p.kind)==VIRTUAL_CONTAINER_CLOSE_KIND_REQUEST)
    );
    client
        .write_packet(&ItemStackRequest {
            requests: vec![take(7, CONTAINER_VIRTUAL_CONTAINER, id)],
        })
        .await?;
    assert!(
        matches!(next(&client).await?, AnyPacket::ItemStackResponse(p) if p.responses[0].status != 0)
    );
    acknowledge(&client, first.session_id - 1).await?;
    acknowledge(&client, first.session_id).await?;
    let AnyPacket::VirtualContainerOpen(second) = next(&client).await? else {
        anyhow::bail!("expected large window")
    };
    assert!(second.session_id > first.session_id);
    assert_eq!(second.content.len(), 54);
    assert!(matches!(
        next(&client).await?,
        AnyPacket::InventoryContent(_)
    ));
    acknowledge(&client, first.session_id).await?;
    acknowledge(&client, second.session_id).await?;
    assert!(rx.await?);
    player
        .call(|_, p| {
            assert!(p.virtual_window().is_none());
            assert!(p.data.inventory.ui().is_empty());
            assert_eq!(p.data.inventory.main.item(0)?.name(), "minecraft:diamond");
            p.open_virtual_window(VirtualWindow::new("Last", Inventory::new(1))?)?;
            p.show_form(Form::Menu {
                title: "Menu".into(),
                content: String::new(),
                buttons: vec![],
            })
        })
        .await??;
    let AnyPacket::VirtualContainerOpen(last) = next(&client).await? else {
        anyhow::bail!("expected last window")
    };
    assert!(matches!(
        next(&client).await?,
        AnyPacket::InventoryContent(_)
    ));
    assert!(matches!(
        next(&client).await?,
        AnyPacket::VirtualContainerClose(_)
    ));
    acknowledge(&client, last.session_id).await?;
    assert!(matches!(
        next(&client).await?,
        AnyPacket::ModalFormRequest(_)
    ));
    for spectator in [true, false] {
        player
            .call(move |world, p| -> Result<()> {
                p.close_form()?;
                p.set_game_mode(0)?;
                p.teleport([0.5, 64., 0.5])?;
                let chest = world.registry.block_id("minecraft:chest").unwrap();
                world.set_block([1, 64, 0], chest)?;
                p.open_virtual_window(VirtualWindow::new("Choose", Inventory::new(9))?.on_close(
                    |p, _, by_client| {
                        assert!(!by_client);
                        p.open_virtual_window(VirtualWindow::new("Replaced", Inventory::new(1))?)
                    },
                ))?;
                assert!(p.open_block_window(world, [1, 64, 0])?);
                p.close_form()?;
                if spectator {
                    p.set_game_mode(3)?;
                }
                Ok(())
            })
            .await??;
        let AnyPacket::VirtualContainerOpen(menu) = next(&client).await? else {
            anyhow::bail!("expected menu before chest")
        };
        assert!(matches!(
            next(&client).await?,
            AnyPacket::InventoryContent(_)
        ));
        assert!(matches!(
            next(&client).await?,
            AnyPacket::VirtualContainerClose(_)
        ));
        acknowledge(&client, menu.session_id).await?;
    }
    assert!(
        matches!(next(&client).await?, AnyPacket::ContainerOpen(p) if p.container_position == [1,64,0])
    );
    client.close().await?;
    handle.call(Server::stop).await?;
    task.await?
}
