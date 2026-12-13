use anyhow::Result;
use cricket::{
    Config, Server,
    protocol::AnyPacket,
    registry::RegistryBuilder,
    resource::{CustomItem, Texture},
    rustytunnel::Dialer,
};
use std::time::Duration;
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn custom_pack_over_nethernet() -> Result<()> {
    timeout(Duration::from_secs(50), async {
        let mut cfg = Config::offline_local();
        cfg.players.maximum_chunk_radius = 1;
        let mut registry = RegistryBuilder::vanilla()?;
        let mut icon = Texture::new(16, 16)?;
        icon.set_pixel(8, 8, [25, 190, 75, 255])?;
        let mut item = CustomItem::new("test:token", "Test token", icon);
        item.max_count = 12;
        let runtime = registry.register_item(item)?;
        let server = Server::with_registry(cfg, registry.build()?, Vec::new()).await?;
        let addr = server.local_addr()?;
        let handle = server.handle();
        let task = tokio::spawn(server.serve_until(std::future::pending()));
        let mut client = Dialer::offline("Tester")
            .dial(&format!("http://{addr}"))
            .await?;
        client.do_spawn().await?;
        assert!(
            client
                .game
                .items
                .items
                .iter()
                .any(|i| i.name == "test:token" && i.runtime_id == runtime)
        );
        assert_eq!(client.packs.len(), 1);
        assert!(client.packs[0].has_module("resources"));
        loop {
            if let AnyPacket::CreativeContent(c) = client.read_packet().await?
                && !c.items.is_empty()
            {
                assert!(
                    c.items
                        .iter()
                        .any(|i| i.item.item_type.network_id == i32::from(runtime))
                );
                break;
            }
        }
        client.close().await?;
        handle.call(Server::stop).await?;
        task.await??;
        assert!(handle.is_closed());
        Ok(())
    })
    .await?
}
