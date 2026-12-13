use cricket::registry::Registry;

#[test]
fn vanilla_registry() -> anyhow::Result<()> {
    let reg = Registry::vanilla()?;
    assert_eq!(reg.items().len(), 2109);
    assert_eq!(reg.blocks.len(), 125);
    assert_eq!(reg.shapes.shapes.len(), 287);
    for (id, state) in reg.states().iter().enumerate() {
        let id = id as u32;
        assert_eq!(
            reg.from_network_hash(reg.network_hash(id).unwrap()),
            Some(id)
        );
        assert_eq!(reg.exact_state(&state.name, &state.properties), Some(id));
    }
    for item in reg.items() {
        assert_eq!(
            reg.item_name(reg.item_id(&item.name).unwrap()),
            Some(item.name.as_str())
        );
    }
    Ok(())
}
