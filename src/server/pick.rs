use super::*;
use crate::item::{PlayerInventory, Stack};

impl Player {
    pub fn pick_block(
        &mut self,
        level: &mut Level,
        pos: BlockPos,
        handler: &mut dyn Handler,
    ) -> Result<()> {
        let creative = self.data.game_mode == 1;
        let [x, y, z] = self.data.position;
        let reach = if creative { 14. } else { 8. };
        if self.data.game_mode == 3
            || self.data.living.dead()
            || super::play::distance([x, y + 1.62, z], pos.map(f64::from)) > reach
        {
            return Ok(());
        }
        let id = level.block(pos)?;
        let Some(properties) = level.blocks.get(id).copied() else {
            return Ok(());
        };
        let entity = if properties.block_entity {
            level.block_entity(pos)?.cloned()
        } else {
            None
        };
        let Some(stack) = properties.pick(&level.registry, entity.as_ref())? else {
            return Ok(());
        };
        let slot = self.data.inventory.main.first(&stack);
        if (slot.is_none() && !creative) || !handler.block_pick(self, pos, id) {
            return Ok(());
        }
        select(&mut self.data.inventory, slot, stack)?;
        self.consumption = Default::default();
        self.sync_inventory()?;
        self.send(&PlayerHotBar {
            selected_hot_bar_slot: self.data.inventory.held_slot.into(),
            window_id: 0,
            select_hot_bar_slot: true,
        })
    }
}

fn select(inventory: &mut PlayerInventory, found: Option<usize>, stack: Stack) -> Result<()> {
    let held = usize::from(inventory.held_slot);
    let slot = found
        .or_else(|| inventory.main.first_empty())
        .unwrap_or(held);
    if slot < 9 {
        if found.is_none() {
            inventory.main.set_item(slot, stack)?;
        }
        inventory.held_slot = slot as u8;
    } else {
        inventory.main.swap(slot, held)?;
        if found.is_none() {
            inventory.main.set_item(held, stack)?;
        }
    }
    Ok(())
}
