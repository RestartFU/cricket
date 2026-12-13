use anyhow::Result;
use cricket::{
    entity::{Effect, EffectKind},
    item::Stack,
    registry::Registry,
    rustytunnel::{
        login::IdentityData,
        nbt::{Compound, Value},
    },
    storage::{
        WorldDb,
        player::{PlayerData, PlayerDb},
    },
    world::{Chunk, Dimension},
};
use uuid::Uuid;

#[test]
fn reopen_world_and_players() -> Result<()> {
    let path = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let reg = Registry::vanilla()?;
    let pos = [-33, -64, 17];
    let block = reg.block_id("minecraft:stone").unwrap();
    let user = IdentityData::offline("Alex");
    let dim = Dimension::Overworld;
    let cp = [-3, 1];
    {
        let mut chunk = Chunk::new(dim, reg.air());
        chunk.set_block(pos, 0, block);
        chunk.set_biome(pos, 9);
        let db = WorldDb::open(&path)?;
        db.save(cp, dim, &chunk, &reg)?;
        db.save_block_entities(
            cp,
            dim,
            &[Compound::from([(
                "id".into(),
                Value::String("Chest".into()),
            )])],
        )?;
        let mut settings = db.level()?;
        settings.insert("Time".into(), Value::Long(123));
        db.save_level(&settings)?;
        let mut data = PlayerData::new([1., 76., -30.], 1);
        data.inventory.main.add(Stack::new(&reg, "stone", 19)?);
        data.inventory
            .ender_chest
            .set_item(26, Stack::new(&reg, "diamond", 7)?)?;
        data.living.experience.add(400);
        data.set_persistent_data("demo:key", Some(&[0, 255, 128]))?;
        data.set_persistent_data("demo:empty", Some(&[]))?;
        assert!(data.set_persistent_data("", Some(&[])).is_err());
        data.living
            .add_effect(Effect::new(EffectKind::Speed, 2, 120));
        data.name_tag = Some("Alex the miner".into());
        PlayerDb::open(path.join("players"))?.save(&user, &data, &reg)?;
    }
    let oracle = std::env::var_os("CRICKET_SAVES");
    if let Some(binary) = &oracle {
        let status = std::process::Command::new(binary)
            .arg(&path)
            .arg(user.identity.to_string())
            .status()?;
        anyhow::ensure!(status.success(), "Dragonfly could not round trip the save");
    }
    {
        let db = WorldDb::open(&path)?;
        assert_eq!(db.level()?["Time"], Value::Long(123));
        let chunk = db.load(cp, dim, &reg)?.unwrap();
        assert_eq!(chunk.block(pos, 0), block);
        assert_eq!(chunk.biome(pos), if oracle.is_some() { 12 } else { 9 });
        assert_eq!(db.block_entities(cp, dim)?.len(), 1);
        let player = PlayerDb::open(path.join("players"))?
            .load(user.identity, &reg)?
            .unwrap();
        assert_eq!(player.inventory.ender_chest.item(26)?.count(), 7);
        assert_eq!(
            player.persistent_data("demo:key"),
            Some([0, 255, 128].as_slice())
        );
        assert_eq!(player.persistent_data("demo:empty"), Some([].as_slice()));
        assert_eq!(
            player.living.effect(EffectKind::Speed).unwrap().remaining,
            Some(120)
        );
        assert_eq!(player.name_tag.as_deref(), Some("Alex the miner"));
        assert_eq!(player.inventory.main.item(0)?.count(), 19);
        assert_eq!(
            player.living.experience.total(),
            if oracle.is_some() { 401 } else { 400 }
        );
    }
    std::fs::remove_dir_all(path)?;
    Ok(())
}
