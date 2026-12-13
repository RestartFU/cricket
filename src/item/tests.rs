use super::*;
use crate::registry::Registry;
use anyhow::{Context, Result};
use rustytunnel::protocol::*;
use std::sync::LazyLock;

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| Registry::vanilla().unwrap());
static CATALOG: LazyLock<Catalog> = LazyLock::new(|| Catalog::load(&REGISTRY).unwrap());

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

fn transfer(
    source: StackRequestSlotInfo,
    destination: StackRequestSlotInfo,
    count: u8,
) -> StackRequestAction {
    StackRequestAction::TakeStackRequestAction(Box::new(TakeStackRequestAction {
        transfer_stack_request_action: TransferStackRequestAction {
            source,
            destination,
            count,
        },
    }))
}

fn run(
    player: &mut PlayerInventory,
    request_id: i32,
    creative: bool,
    actions: Vec<StackRequestAction>,
) -> ItemStackResponseData {
    let packet = ItemStackRequest {
        requests: vec![ItemStackRequestData {
            request_id,
            actions,
            ..Default::default()
        }],
    };
    player
        .request(&packet, &CATALOG, creative)
        .responses
        .remove(0)
}

#[test]
fn inventory_fills_existing_stacks_before_empty_slots() -> Result<()> {
    let diamond = Stack::new(&REGISTRY, "diamond", 63)?;
    let mut inv = Inventory::new(3);
    inv.set_item(2, diamond.clone())?;
    assert_eq!(inv.add(diamond.with_count(3)), 3);
    assert_eq!(inv.item(2)?.count(), 64);
    assert_eq!(inv.item(0)?.count(), 2);
    assert_eq!(inv.add(diamond.with_count(150)), 126);
    assert_eq!(inv.remove(&diamond.with_count(250)), 192);
    assert_eq!(inv.items().count(), 0);
    assert_eq!(inv.add(Stack::new(&REGISTRY, "snowball", 100)?), 48);
    assert_eq!(inv.take(0, 40)?.count(), 16);
    assert!(inv.item(3).is_err());
    Ok(())
}

#[test]
fn inventory_restores_item_data_with_fresh_network_ids() -> Result<()> {
    let mut inv = PlayerInventory::default();
    let pickaxe = Stack::new(&REGISTRY, "diamond_pickaxe", 1)?
        .with_damage(300)
        .with_custom_name("⛏")
        .with_lore(vec!["lore".into()]);
    inv.main.set_item(0, pickaxe.clone())?;
    let saved = serde_json::to_vec(&inv)?;
    let restored: PlayerInventory = serde_json::from_slice(&saved)?;
    assert_eq!(restored.held(), &pickaxe);
    assert_ne!(restored.held().id(), pickaxe.id());
    assert_eq!(restored.held().damage(), 300);
    assert_eq!(restored.held().custom_name(), "⛏");
    assert_eq!(
        restored.contents()[0].content[0],
        restored.held().instance()
    );
    Ok(())
}

#[test]
fn vanilla_catalog_packets_round_trip() -> Result<()> {
    let creative = &CATALOG.creative;
    let crafting = &CATALOG.crafting;
    assert_eq!(creative.groups.len(), 124);
    assert_eq!(creative.items.len(), 1547);
    assert!(crafting.shaped_recipes.len() > 200);
    assert!(crafting.shapeless_recipes.len() > 100);
    assert!(!crafting.potion_recipes.is_empty());
    assert!(!crafting.smithing_transform_recipes.is_empty());
    assert_eq!(
        CreativeContent::decode_with_limit(&creative.encode()?, 65536)?,
        *creative
    );
    assert_eq!(
        CraftingData::decode_with_limit(&crafting.encode()?, 65536)?,
        *crafting
    );
    Ok(())
}

#[test]
fn reject_alias_transfer_and_rollback_changes() -> Result<()> {
    use constants::*;
    let mut player = PlayerInventory::default();
    let diamonds = Stack::new(&REGISTRY, "diamond", 4)?;
    player.main.set_item(0, diamonds.clone())?;
    let source = slot(CONTAINER_HOT_BAR, 0, diamonds.id());
    let same = slot(CONTAINER_INVENTORY, 0, diamonds.id());
    let cursor = slot(CONTAINER_CURSOR, 0, 0);
    let request = run(
        &mut player,
        -1,
        false,
        vec![transfer(source.clone(), same, 1)],
    );
    assert_eq!(request.status, 1);
    let request = run(
        &mut player,
        -2,
        false,
        vec![
            transfer(source.clone(), cursor.clone(), 1),
            transfer(source, cursor, 1),
        ],
    );
    assert_eq!(request.status, 1);
    assert_eq!(player.held().id(), diamonds.id());
    assert!(player.cursor().is_empty());
    Ok(())
}

#[test]
fn verify_predicted_slots_and_reject_nonfinal_drops() -> Result<()> {
    use constants::*;
    let mut player = PlayerInventory::default();
    let diamonds = Stack::new(&REGISTRY, "diamond", 4)?;
    player.main.set_item(0, diamonds.clone())?;
    let source = slot(CONTAINER_HOT_BAR, 0, diamonds.id());
    let cursor = slot(CONTAINER_CURSOR, 0, 0);
    let request = run(&mut player, -1, false, vec![transfer(source, cursor, 2)]);
    assert_eq!(request.status, 0);
    let drop = StackRequestAction::DropStackRequestAction(Box::new(DropStackRequestAction {
        count: 1,
        source: slot(CONTAINER_CURSOR, 0, -1),
        randomly: false,
    }));
    assert_eq!(
        run(&mut player, -2, false, vec![drop.clone(), drop.clone()]).status,
        1
    );
    assert!(player.take_drops().is_empty());
    assert_eq!(run(&mut player, -3, false, vec![drop]).status, 0);
    assert_eq!(player.cursor().count(), 1);
    assert_eq!(player.take_drops(), vec![diamonds.with_count(1)]);
    let stale = transfer(
        slot(CONTAINER_CURSOR, 0, -1),
        slot(CONTAINER_HOT_BAR, 1, 0),
        1,
    );
    assert_eq!(run(&mut player, -4, false, vec![stale]).status, 1);
    Ok(())
}

#[test]
fn crafting_requests_use_authoritative_outputs() -> Result<()> {
    use constants::*;
    let mut player = PlayerInventory::default();
    let id = CATALOG
        .creative
        .items
        .iter()
        .find(|i| REGISTRY.item_name(i.item.item_type.network_id) == Some("minecraft:diamond"))
        .context("missing creative diamond")?
        .creative_item_network_id;
    let create = StackRequestAction::CraftCreativeStackRequestAction(Box::new(
        CraftCreativeStackRequestAction {
            creative_item_network_id: id,
            number_of_crafts: 1,
        },
    ));
    let grant = transfer(
        slot(CONTAINER_CREATED_OUTPUT, 50, -1),
        slot(CONTAINER_INVENTORY, 0, 0),
        64,
    );
    assert_eq!(
        run(&mut player, -1, false, vec![create.clone(), grant.clone()]).status,
        1
    );
    assert!(player.held().is_empty());
    let response = run(&mut player, -1, true, vec![create, grant]);
    assert_eq!(response.status, 0);
    assert_eq!(player.held().count(), 64);
    assert_eq!(player.held().name(), "minecraft:diamond");
    let recipe = CATALOG
        .crafting
        .shaped_recipes
        .iter()
        .find(|r| {
            r.output.first().is_some_and(|i| {
                REGISTRY.item_name(i.item_type.network_id) == Some("minecraft:diamond_block")
            })
        })
        .context("missing diamond block recipe")?;
    let craft = StackRequestAction::AutoCraftRecipeStackRequestAction(Box::new(
        AutoCraftRecipeStackRequestAction {
            recipe_network_id: recipe.recipe_network_id,
            number_of_crafts: 2,
            ..Default::default()
        },
    ));
    let grant = transfer(
        slot(CONTAINER_CREATED_OUTPUT, 50, -2),
        slot(CONTAINER_INVENTORY, 1, 0),
        2,
    );
    assert_eq!(run(&mut player, -2, false, vec![craft, grant]).status, 0);
    assert_eq!(player.held().count(), 46);
    assert_eq!(player.main.item(1)?.name(), "minecraft:diamond_block");
    Ok(())
}

#[test]
fn chest_transactions_commit_only_after_every_action_passes() -> Result<()> {
    use constants::*;
    let mut player = PlayerInventory::default();
    let mut chest = Inventory::new(27);
    let diamond = Stack::new(&REGISTRY, "diamond", 1)?;
    chest.set_item(5, diamond.clone())?;
    let take = transfer(
        slot(CONTAINER_LEVEL_ENTITY, 5, diamond.id()),
        slot(CONTAINER_CURSOR, 0, 0),
        1,
    );
    let place = transfer(
        slot(CONTAINER_CURSOR, 0, -1),
        slot(CONTAINER_INVENTORY, 0, 0),
        1,
    );
    let mut packet = ItemStackRequest {
        requests: vec![ItemStackRequestData {
            request_id: -1,
            actions: vec![take.clone(), place, take],
            ..Default::default()
        }],
    };
    assert_eq!(
        player
            .request_with_container(&packet, &CATALOG, false, Some(&mut chest))
            .responses[0]
            .status,
        1
    );
    assert_eq!(chest.item(5)?, &diamond);
    assert!(player.cursor().is_empty());
    assert!(player.held().is_empty());
    packet.requests[0].actions.pop();
    assert_eq!(
        player
            .request_with_container(&packet, &CATALOG, false, Some(&mut chest))
            .responses[0]
            .status,
        0
    );
    assert!(chest.item(5)?.is_empty());
    assert_eq!(player.held(), &diamond);
    Ok(())
}

#[test]
fn durability_and_enchantment_compatibility() -> Result<()> {
    let mut tool = Stack::new(&REGISTRY, "diamond_pickaxe", 1)?.with_enchantment(
        &REGISTRY,
        *Enchantment::by_id(16).unwrap(),
        1,
    )?;
    assert_eq!(tool.max_durability(), Some(1561));
    assert_eq!(tool.enchantment(16), 1);
    assert!(
        tool.clone()
            .with_enchantment(&REGISTRY, *Enchantment::by_id(18).unwrap(), 2)
            .is_err()
    );
    tool.apply_damage(25);
    assert_eq!(tool.durability(), Some(1536));
    tool.apply_damage(-30);
    assert_eq!(tool.durability(), Some(1561));
    tool.apply_damage(1561);
    assert!(tool.is_empty());
    let chestplate = Stack::new(&REGISTRY, "netherite_chestplate", 1)?;
    assert_eq!(chestplate.toughness(), 3.);
    assert_eq!(chestplate.defence_points(), 8.);
    assert_eq!(chestplate.max_durability(), Some(592));
    Ok(())
}

#[test]
fn slot_validators_and_cancelled_actions_cannot_duplicate_items() -> Result<()> {
    use constants::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Debug, Default)]
    struct Restricted(AtomicUsize);

    impl InventoryHandler for Restricted {
        fn accepts(&self, slot: usize, stack: &Stack) -> bool {
            slot == 0 || stack.is_empty()
        }

        fn allow(&self, action: super::InventoryAction, _: usize, _: &Stack) -> bool {
            action != super::InventoryAction::Drop
        }

        fn changed(&self, _: usize, _: &Stack, _: &Stack) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let mut player = PlayerInventory::default();
    let handler = Arc::new(Restricted::default());
    player.main.set_handler(Some(handler.clone()));
    assert_eq!(player.main.add(Stack::new(&REGISTRY, "diamond", 100)?), 64);
    let source = slot(CONTAINER_HOT_BAR, 0, player.held().id());
    let rejected = transfer(source.clone(), slot(CONTAINER_INVENTORY, 1, 0), 1);
    assert_eq!(run(&mut player, -1, false, vec![rejected]).status, 1);
    let drop = StackRequestAction::DropStackRequestAction(Box::new(DropStackRequestAction {
        count: 1,
        source,
        randomly: false,
    }));
    assert_eq!(run(&mut player, -2, false, vec![drop]).status, 1);
    assert!(player.take_drops().is_empty());
    assert_eq!(player.held().count(), 64);
    assert_eq!(handler.0.load(Ordering::Relaxed), 1);
    player.main.clear();
    assert_eq!(handler.0.load(Ordering::Relaxed), 2);
    assert!(player.main.is_empty());
    Ok(())
}

#[test]
fn disk_nbt_separates_metadata_and_durability() -> Result<()> {
    use rustytunnel::nbt::Value;
    let item = Stack::new(&REGISTRY, "diamond_sword", 1)?
        .with_damage(42)
        .with_anvil_cost(5)
        .with_value("test", Some(Value::String("tag".into())))
        .with_lore(vec!["A".into(), "B".into()]);
    let disk = item.disk_nbt(&REGISTRY)?;
    assert_eq!(disk.get("Damage"), Some(&Value::Short(0)));
    assert!(
        matches!(disk.get("tag"), Some(Value::Compound(t)) if t.get("Damage") == Some(&Value::Short(42)))
    );
    let restored = Stack::from_disk_nbt(&REGISTRY, disk)?;
    assert_eq!(restored, item);
    assert_eq!(
        restored.instance().stack.nbt_data.get("Damage"),
        Some(&Value::Int(42))
    );
    assert_eq!(restored.lore().collect::<Vec<_>>(), ["A", "B"]);
    assert_eq!(restored.anvil_cost(), 5);
    assert_eq!(restored.value("test"), Some(&Value::String("tag".into())));
    Ok(())
}

#[test]
fn anvil_charges_levels_only_after_a_valid_request() -> Result<()> {
    use crate::entity::Experience;
    use constants::*;
    let mut player = PlayerInventory {
        workstation: Workstation::Anvil,
        ..Default::default()
    };
    let mut xp = Experience::default();
    xp.set_level(10);
    let sword = Stack::new(&REGISTRY, "diamond_sword", 1)?.with_damage(500);
    player.ui.set_item(1, sword.clone())?;
    player
        .ui
        .set_item(2, Stack::new(&REGISTRY, "diamond", 3)?)?;
    let mut packet = ItemStackRequest {
        requests: vec![ItemStackRequestData {
            request_id: -1,
            filter_strings: vec!["Repaired".to_owned()],
            actions: vec![
                StackRequestAction::CraftRecipeOptionalStackRequestAction(Box::default()),
                transfer(
                    slot(CONTAINER_CREATED_OUTPUT, 50, -1),
                    slot(CONTAINER_CURSOR, 0, 0),
                    2,
                ),
            ],
            ..Default::default()
        }],
    };
    assert_eq!(
        player
            .request_with_experience(&packet, &CATALOG, false, None, &mut xp)
            .responses[0]
            .status,
        1
    );
    assert_eq!(player.ui.item(1)?, &sword);
    assert_eq!(xp.level(), 10);
    packet.requests[0].actions[1] = transfer(
        slot(CONTAINER_CREATED_OUTPUT, 50, -1),
        slot(CONTAINER_CURSOR, 0, 0),
        1,
    );
    assert_eq!(
        player
            .request_with_experience(&packet, &CATALOG, false, None, &mut xp)
            .responses[0]
            .status,
        0
    );
    assert_eq!(xp.level(), 7);
    assert_eq!(player.cursor().damage(), 0);
    assert_eq!(player.cursor().custom_name(), "Repaired");
    assert_eq!(player.cursor().anvil_cost(), 1);
    assert_eq!(player.ui.item(2)?.count(), 1);
    Ok(())
}

#[test]
fn loom_consumes_only_requested_banners_and_validates_pattern_items() -> Result<()> {
    use constants::*;
    let mut player = PlayerInventory {
        workstation: Workstation::Loom,
        ..Default::default()
    };
    player.ui.set_item(9, Stack::new(&REGISTRY, "banner", 5)?)?;
    player
        .ui
        .set_item(10, Stack::new(&REGISTRY, "red_dye", 4)?)?;
    let pattern = |id: &str| {
        StackRequestAction::CraftLoomRecipeStackRequestAction(Box::new(
            CraftLoomRecipeStackRequestAction {
                pattern: id.into(),
                times_crafted: 2,
            },
        ))
    };
    assert_eq!(run(&mut player, -1, false, vec![pattern("cre")]).status, 1);
    let take = transfer(
        slot(CONTAINER_CREATED_OUTPUT, 50, -2),
        slot(CONTAINER_CURSOR, 0, 0),
        2,
    );
    assert_eq!(
        run(&mut player, -2, false, vec![pattern("bo"), take]).status,
        0
    );
    assert_eq!(player.ui.item(9)?.count(), 3);
    assert_eq!(player.ui.item(10)?.count(), 2);
    assert_eq!(player.cursor().count(), 2);
    assert!(player.cursor().nbt().contains_key("Patterns"));
    Ok(())
}

#[test]
fn grindstone_preserves_curses_and_grants_experience() -> Result<()> {
    use crate::entity::Experience;
    use constants::*;
    let mut xp = Experience::default();
    let mut player = PlayerInventory {
        workstation: Workstation::Grindstone,
        ..Default::default()
    };
    player.ui.set_item(
        16,
        Stack::new(&REGISTRY, "diamond_sword", 1)?
            .with_forced_enchantment(9, 2)?
            .with_forced_enchantment(28, 1)?
            .with_anvil_cost(7),
    )?;
    let packet = ItemStackRequest {
        requests: vec![ItemStackRequestData {
            request_id: -1,
            actions: vec![
                StackRequestAction::CraftGrindstoneRecipeStackRequestAction(Box::default()),
                transfer(
                    slot(CONTAINER_CREATED_OUTPUT, 50, -1),
                    slot(CONTAINER_CURSOR, 0, 0),
                    1,
                ),
            ],
            ..Default::default()
        }],
    };
    assert_eq!(
        player
            .request_with_experience(&packet, &CATALOG, false, None, &mut xp)
            .responses[0]
            .status,
        0
    );
    assert_eq!(player.cursor().enchantment(28), 1);
    assert_eq!(player.cursor().enchantment(9), 0);
    assert_eq!(player.cursor().anvil_cost(), 0);
    assert!((6..12).contains(&xp.total()));
    Ok(())
}

#[test]
fn enchanting_uses_seeded_server_offers_and_locks_provided_lapis() -> Result<()> {
    use crate::entity::Experience;
    use constants::*;
    let mut xp = Experience::default();
    xp.set_level(30);
    let mut player = PlayerInventory::default();
    player.open_enchanting(&REGISTRY, 1234, 15, true)?;
    let item = Stack::new(&REGISTRY, "diamond_pickaxe", 1)?;
    player.ui.set_item(14, item.clone())?;
    let options = player.enchanting_options();
    assert_eq!(options, item.enchanting_options(1234, 15, false));
    assert!(!options.options.is_empty());
    let lapis = player.ui.item(15)?.clone();
    let take = transfer(
        slot(CONTAINER_ENCHANTING_MATERIAL, 15, lapis.id()),
        slot(CONTAINER_CURSOR, 0, 0),
        1,
    );
    assert_eq!(run(&mut player, -1, false, vec![take]).status, 1);
    let offer = &options.options[0];
    let packet = ItemStackRequest {
        requests: vec![ItemStackRequestData {
            request_id: -2,
            actions: vec![
                StackRequestAction::CraftRecipeStackRequestAction(Box::new(
                    CraftRecipeStackRequestAction {
                        recipe_network_id: offer.recipe_network_id,
                        number_of_crafts: 1,
                    },
                )),
                transfer(
                    slot(CONTAINER_CREATED_OUTPUT, 50, -2),
                    slot(CONTAINER_CURSOR, 0, 0),
                    1,
                ),
            ],
            ..Default::default()
        }],
    };
    assert_eq!(
        player
            .request_with_experience(&packet, &CATALOG, false, None, &mut xp)
            .responses[0]
            .status,
        0
    );
    assert_eq!(player.ui.item(15)?, &lapis);
    assert_eq!(xp.level(), 29 - offer.recipe_network_id as i32);
    for enchantment in &offer.enchantments.enchantments[1] {
        assert_eq!(
            player.cursor().enchantment(enchantment.kind.into()),
            u16::from(enchantment.level)
        );
    }
    player.close_crafting();
    assert_eq!(player.main.items().count(), 1);
    assert!(!player.main.items().any(Stack::provided_lapis));
    Ok(())
}

#[test]
fn beacon_payment_validates_level_and_defers_effects() -> Result<()> {
    let mut player = PlayerInventory {
        workstation: Workstation::Beacon { level: 1 },
        ..Default::default()
    };
    let diamond = Stack::new(&REGISTRY, "diamond", 1)?;
    player.ui.set_item(27, diamond.clone())?;
    let payment = StackRequestAction::BeaconPaymentStackRequestAction(Box::new(
        BeaconPaymentStackRequestAction {
            primary_effect: 1,
            secondary_effect: 10,
        },
    ));
    assert_eq!(run(&mut player, -1, false, vec![payment.clone()]).status, 1);
    assert_eq!(player.ui.item(27)?, &diamond);
    assert!(player.take_beacon_effects().is_none());
    player.workstation = Workstation::Beacon { level: 4 };
    let destroy = StackRequestAction::DestroyStackRequestAction(Box::default());
    assert_eq!(
        run(&mut player, -2, false, vec![payment, destroy]).status,
        0
    );
    assert!(player.ui.item(27)?.is_empty());
    assert_eq!(player.take_beacon_effects(), Some((1, 10)));
    Ok(())
}

#[test]
fn edit_book_and_sign() -> Result<()> {
    use rustytunnel::{nbt::Value, protocol::packet::book_edit::constants::*};
    let mut book = Stack::new(&REGISTRY, "writable_book", 1)?;
    let mut edit = BookEdit {
        action_type: BOOK_ACTION_ADD_PAGE as u32,
        page_number: 2,
        text: "ignored".into(),
        ..Default::default()
    };
    book = book.edit_book(&REGISTRY, &edit)?;
    assert_eq!(book.book_pages(), ["", "", ""]);
    edit.action_type = BOOK_ACTION_REPLACE_PAGE as u32;
    edit.text = "last".into();
    book = book.edit_book(&REGISTRY, &edit)?;
    edit.action_type = BOOK_ACTION_ADD_PAGE as u32;
    edit.page_number = 1;
    edit.text = "insert".into();
    book = book.edit_book(&REGISTRY, &edit)?;
    edit.action_type = BOOK_ACTION_SWAP_PAGES as u32;
    edit.secondary_page_number = 3;
    book = book.edit_book(&REGISTRY, &edit)?;
    assert_eq!(book.book_pages(), ["", "last", "", "insert"]);
    edit.action_type = BOOK_ACTION_DELETE_PAGE as u32;
    book = book.edit_book(&REGISTRY, &edit)?;
    edit.page_number = 49;
    book = book.edit_book(&REGISTRY, &edit)?;
    assert_eq!(book.book_pages(), ["", "", "insert"]);
    edit.action_type = BOOK_ACTION_SIGN as u32;
    edit.title = "My book".into();
    edit.author = "Alex".into();
    book = book.edit_book(&REGISTRY, &edit)?;
    let book = Stack::from_disk_nbt(&REGISTRY, book.disk_nbt(&REGISTRY)?)?;
    assert_eq!(book.name(), "minecraft:written_book");
    assert_eq!(book.book_pages(), ["", "", "insert"]);
    assert_eq!(book.nbt()["author"], Value::String("Alex".into()));
    assert_eq!(book.nbt()["generation"], Value::Byte(0));
    assert!(book.edit_book(&REGISTRY, &edit).is_err());
    Ok(())
}

#[test]
fn book_page_limits() -> Result<()> {
    let book = Stack::new(&REGISTRY, "writable_book", 1)?;
    let mut edit = BookEdit {
        page_number: 49,
        text: "é".repeat(128),
        ..Default::default()
    };
    assert_eq!(book.edit_book(&REGISTRY, &edit)?.book_pages().len(), 50);
    edit.text.push('x');
    assert!(book.edit_book(&REGISTRY, &edit).is_err());
    edit.text.clear();
    for page in [-1, 50, i32::MAX] {
        edit.page_number = page;
        assert!(book.edit_book(&REGISTRY, &edit).is_err());
    }
    Ok(())
}
