use super::*;
use crate::{
    item::{Catalog, Stack},
    registry::RegistryBuilder,
};
use rustytunnel::{
    nbt::{Compound, Value as Tag},
    protocol::{BlockEntry, ItemEntry, Wire, constants::ITEM_ENTRY_VERSION_NONE},
};

fn texture() -> Result<Texture> {
    Texture::from_rgba(2, 1, vec![32, 64, 128, 255, 255, 255, 255, 0])
}

#[test]
fn texture_pixels_and_png() -> Result<()> {
    let mut image = texture()?;
    assert_eq!(image.pixel(1, 0), Some([255, 255, 255, 0]));
    assert_eq!(image.pixel(2, 0), None);
    assert!(image.set_pixel(0, 1, [0; 4]).is_err());
    image.set_pixel(1, 0, [1, 2, 3, 4])?;
    assert_eq!(Texture::from_png(&image.png()?)?, image);
    assert!(Texture::from_rgba(1, 1, vec![0; 3]).is_err());
    assert!(Texture::new(u32::MAX, u32::MAX).is_err());
    assert!(Texture::default().png().is_err());
    Ok(())
}

#[test]
fn generated_pack_files_and_content_identity() -> Result<()> {
    let geometry = br#"{"format_version":"1.12.0","minecraft:geometry":[]}"#;
    let mut a = PackBuilder::default();
    assert!(a.build()?.is_none());
    let mut b = PackBuilder::default();
    for (builder, ids) in [
        (&mut a, ["demo:blue", "demo:red"]),
        (&mut b, ["demo:red", "demo:blue"]),
    ] {
        for id in ids {
            builder.add_item(id, "Gem", texture()?)?;
        }
        builder.add_block(
            "demo:lamp",
            "Lamp",
            BTreeMap::from([("lamp/side".into(), texture()?)]),
            Some(geometry.to_vec()),
        )?;
    }
    let pack = a.build()?.unwrap();
    assert_eq!(pack.bytes(), b.build()?.unwrap().bytes());
    assert!(pack.has_module("resources"));
    assert_eq!(pack.version(), "0.0.1");
    assert_eq!(
        pack.manifest()["header"]["min_engine_version"],
        json!([1, 26, 70])
    );
    assert_ne!(
        pack.manifest()["modules"][0]["uuid"],
        pack.manifest()["header"]["uuid"]
    );
    let read = |name| pack.read_file(name, 65536);
    assert_eq!(read("models/blocks/lamp.geo.json")?, geometry);
    assert_eq!(
        read("texts/en_US.lang")?,
        b"item.demo:blue.name=Gem\nitem.demo:red.name=Gem\ntile.demo:lamp.name=Lamp"
    );
    for name in ["textures/items/red.png", "textures/blocks/lamp/side.png"] {
        assert_eq!(Texture::from_png(&read(name)?)?, texture()?);
    }
    let items: Value = serde_json::from_slice(&read("textures/item_texture.json")?)?;
    assert_eq!(
        items["texture_data"]["demo:blue"]["textures"],
        "textures/items/blue.png"
    );
    let terrain: Value = serde_json::from_slice(&read("textures/terrain_texture.json")?)?;
    assert_eq!(
        terrain["texture_data"]["lamp/side"]["textures"],
        "textures/blocks/lamp/side"
    );
    let mut icon = texture()?;
    a.set_icon(icon.clone());
    let id = a.build()?.unwrap().uuid();
    icon.set_pixel(0, 0, [0; 4])?;
    a.set_icon(icon);
    assert_ne!(id, a.build()?.unwrap().uuid());
    Ok(())
}

#[test]
fn invalid_asset_names_and_file_collisions() -> Result<()> {
    let mut builder = PackBuilder::default();
    for id in ["no_namespace", "demo:../x", "demo:..", ":name"] {
        assert!(builder.add_item(id, "Gem", texture()?).is_err());
    }
    assert!(
        builder
            .add_block(
                "demo:x",
                "X",
                BTreeMap::from([("../x".into(), texture()?)]),
                None
            )
            .is_err()
    );
    assert!(
        builder
            .add_block("demo:x", "X", BTreeMap::new(), Some(b"bad json".to_vec()))
            .is_err()
    );
    builder.add_item("demo:gem", "Gem", texture()?)?;
    assert!(builder.add_item("demo:gem", "Gem", texture()?).is_err());
    builder.add_item("other:gem", "Other", Texture::new(1, 1)?)?;
    assert!(builder.build().is_err());
    Ok(())
}

#[test]
fn custom_item_block_and_creative_registry() -> Result<()> {
    let mut builder = RegistryBuilder::vanilla()?;
    let name = "demo:lamp";
    let mut item = CustomItem::new(name, "Lamp", texture()?);
    item.max_count = 8;
    item.group = "lamps".into();
    item.throwable(true);
    let id = builder.register_item(item.clone())?;
    assert!(builder.register_item(item).is_err());
    let entry = builder.items.last().unwrap();
    assert!(entry.component_based);
    assert_eq!(ItemEntry::decode(&entry.encode()?)?, *entry);
    let Tag::Compound(components) = &entry.data["components"] else {
        panic!()
    };
    let Tag::Compound(projectile) = &components["minecraft:projectile"] else {
        panic!()
    };
    assert_eq!(
        projectile["projectile_entity"],
        Tag::String("minecraft:snowball<>".into())
    );
    assert_eq!(projectile["minimum_critical_power"], Tag::Float(0.));
    let Tag::Compound(throwable) = &components["minecraft:throwable"] else {
        panic!()
    };
    assert_eq!(throwable["do_swing_animation"], Tag::Byte(1));
    let mut block = CustomBlock::new(name, "Lamp");
    block.properties.cube = true;
    block
        .properties
        .materials
        .insert("*".into(), Material::new("lamp", RenderMethod::Opaque));
    block.textures.insert("lamp".into(), texture()?);
    block
        .states
        .insert("demo:on".into(), vec![Tag::Byte(0), Tag::Byte(1)]);
    block
        .permutations
        .entry("q.block_state('demo:on') == 1".into())
        .or_default()
        .light(12, 0);
    assert_eq!(builder.register_block(block.clone())?, 10000);
    assert!(builder.register_block(block).is_err());
    let registry = builder.build()?;
    let entry = registry.items().last().unwrap();
    assert!(!entry.component_based);
    assert_eq!(entry.version, ITEM_ENTRY_VERSION_NONE);
    let block = registry.blocks.last().unwrap();
    assert_eq!(BlockEntry::decode(&block.encode()?)?, *block);
    assert_eq!(registry.item_id(name), Some(id.into()));
    let on = Compound::from([("demo:on".into(), Tag::Byte(1))]);
    let state = registry.exact_state(name, &on).unwrap();
    assert_ne!(Some(state), registry.block_id(name));
    assert!(registry.resources.build()?.is_some());
    let catalog = Catalog::load(&registry)?;
    let lamp = catalog.creative.items.last().unwrap();
    let group = &catalog.creative.groups[lamp.group_index as usize];
    assert_eq!(group.name, "itemGroup.name.lamps");
    let mut source = Stack::new(&registry, name, 13)?;
    let mut stack = catalog.creative_item(lamp.creative_item_network_id)?;
    assert_eq!(stack.max_count(), 8);
    assert_eq!(stack.add_stack(&mut source), 7);
    assert_eq!(source.count(), 6);
    let saved: Stack = serde_json::from_slice(&serde_json::to_vec(&stack)?)?;
    assert_eq!(saved.max_count(), 8);
    assert_eq!(saved, stack);
    Ok(())
}

#[test]
fn manifest_uses_dirhash_ascii_uuid_bytes() -> Result<()> {
    let files = BTreeMap::from([
        ("a.txt".into(), b"ABC".to_vec()),
        ("b.txt".into(), b"def".to_vec()),
    ]);
    let manifest = manifest(&files)?;
    assert_eq!(
        manifest["header"]["uuid"],
        "68313a74-5633-6364-7270-33326a757854"
    );
    assert_eq!(
        manifest["modules"][0]["uuid"],
        "6356324b-3250-4238-6d33-4367445a7076"
    );
    Ok(())
}

#[test]
fn block_and_item_registration_order_is_independent() -> Result<()> {
    let name = "demo:plant";
    let mut item = CustomItem::new(name, "Plant", texture()?);
    item.category = Category::Nature;
    item.group = "flowers".into();
    let block = CustomBlock::new(name, "Plant");
    let mut a = RegistryBuilder::default();
    a.register_block(block.clone())?;
    a.register_item(item.clone())?;
    let mut b = RegistryBuilder::default();
    b.register_item(item)?;
    b.register_block(block)?;
    assert_eq!(a.blocks, b.blocks);
    assert_eq!(a.items, b.items);
    let Tag::Compound(menu) = &a.blocks[0].properties["menu_category"] else {
        panic!()
    };
    assert_eq!(menu["category"], Tag::String("nature".into()));
    assert_eq!(menu["group"], Tag::String("itemGroup.name.flowers".into()));
    Ok(())
}
