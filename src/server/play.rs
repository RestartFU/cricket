use super::*;
use crate::{
    block::{BreakContext, Tool},
    entity::{EffectKind, Living, Terrain},
    world::{Face, Simulation},
};
use constants::*;
use rand::Rng;

pub(super) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

impl Player {
    fn can_edit(&self, pos: BlockPos) -> bool {
        matches!(self.data.game_mode, 0 | 1)
            && distance(self.data.position, pos.map(|n| f64::from(n) + 0.5)) <= 7.
    }
    fn action(
        &mut self,
        kind: i32,
        pos: BlockPos,
        tick: i64,
        level: &mut Level,
        sim: &mut Simulation,
        handler: &mut dyn Handler,
    ) -> Result<()> {
        match kind {
            PLAYER_ACTION_START_SNEAK => self.sneaking = true,
            PLAYER_ACTION_STOP_SNEAK => self.sneaking = false,
            PLAYER_ACTION_START_SWIMMING => self.swimming = true,
            PLAYER_ACTION_STOP_SWIMMING => self.swimming = false,
            PLAYER_ACTION_START_GLIDE => self.gliding = true,
            PLAYER_ACTION_STOP_GLIDE => self.gliding = false,
            PLAYER_ACTION_START_SPRINT => self.data.living.sprinting = true,
            PLAYER_ACTION_STOP_SPRINT => self.data.living.sprinting = false,
            PLAYER_ACTION_ABORT_BREAK => self.mining = None,
            PLAYER_ACTION_START_BREAK if self.can_edit(pos) => {
                self.mining = Some((pos, tick, level.block(pos)?))
            }
            PLAYER_ACTION_PREDICT_DESTROY_BLOCK | PLAYER_ACTION_CREATIVE_PLAYER_DESTROY_BLOCK
                if self.can_edit(pos) =>
            {
                let old = level.block(pos)?;
                let Some(state) = level.registry.state(old) else {
                    return Ok(());
                };
                if old == level.registry.air() {
                    return Ok(());
                }
                let held = self.data.inventory.held();
                let tool = Tool::named(held.name());
                let shears = held.name() == "minecraft:shears";
                let [x, y, z] = self.data.position;
                let ctx = BreakContext {
                    efficiency: held.enchantment(15).min(255) as u8,
                    haste: self.data.living.level(EffectKind::Haste),
                    conduit_power: self.data.living.level(EffectKind::ConduitPower),
                    fatigue: self.data.living.level(EffectKind::MiningFatigue),
                    underwater: self.data.living.submerged,
                    aqua_affinity: self.data.inventory.armour.slots()[0].enchantment(8) > 0,
                    airborne: !level.solid(crate::world::block_pos([x, y - 0.01, z])),
                    flying: self.flying,
                };
                let traits = level.blocks.get(old);
                let allowed = self.data.game_mode == 1
                    || self.mining.take().is_some_and(|(p, t, id)| {
                        p == pos
                            && id == old
                            && traits.is_some_and(|b| {
                                let time = b.break_duration(&state.name, tool, ctx);
                                time.as_millis() <= (tick - t + 1) as u128 * 50
                            })
                    });
                let air = level.registry.air();
                if !allowed || !handler.block_change(self, pos, old, air) {
                    return self.send(&UpdateBlock {
                        position: pos,
                        new_block_runtime_id: old,
                        flags: 3,
                        layer: 0,
                    });
                }
                if self.data.game_mode == 0
                    && let Some(info) = traits
                {
                    let mut rng = rand::rng();
                    if !state.name.ends_with("shulker_box") {
                        let drops = info.drops(&level.registry, held, &mut rng)?;
                        self.mined_drops
                            .extend(drops.stacks.into_iter().map(|s| (pos, s)));
                        if drops.experience > 0 {
                            self.mined_xp.push((pos, drops.experience));
                        }
                    }
                    self.data.living.hunger.exhaust(0.005);
                    if info.hardness > 0. && (held.tool().is_some() || shears) {
                        let cost = if held.name().ends_with("_sword") {
                            2
                        } else {
                            1
                        };
                        let wear = (0..cost)
                            .filter(|_| rng.random_range(0..=held.enchantment(17)) == 0)
                            .count();
                        if wear > 0 {
                            let mut damaged = held.clone();
                            damaged.apply_damage(wear as i32);
                            let inv = &mut self.data.inventory;
                            inv.main.set_item(usize::from(inv.held_slot), damaged)?;
                            self.sync_inventory()?;
                        }
                    }
                }
                for stack in super::windows::container_drops(level, pos)? {
                    self.mined_drops.push((pos, stack));
                }
                if !sim.break_tripwire(level, pos, shears) {
                    level.set_block(pos, air)?;
                    sim.changed(level, pos);
                }
                self.mining = None;
            }
            _ => {}
        }
        Ok(())
    }
    fn use_item(
        &mut self,
        item: &UseItemTransactionData,
        tick: i64,
        level: &mut Level,
        sim: &mut Simulation,
        handler: &mut dyn Handler,
    ) -> Result<()> {
        if item.action_type == USE_ITEM_ACTION_CLICK_AIR as u32 {
            return self.consume_held(tick, &level.registry, handler);
        }
        let target = item.block_position;
        if !self.can_edit(target) {
            return Ok(());
        }
        if item.action_type == USE_ITEM_ACTION_BREAK_BLOCK as u32 {
            return self.action(
                PLAYER_ACTION_PREDICT_DESTROY_BLOCK,
                target,
                tick,
                level,
                sim,
                handler,
            );
        }
        if item.action_type != USE_ITEM_ACTION_CLICK_BLOCK as u32 {
            return Ok(());
        }
        if self.open_block_window(level, target)? {
            return Ok(());
        }
        if sim.activate(level, target) {
            return Ok(());
        }
        let Some(face) = Face::ALL.get(item.block_face as usize) else {
            return Ok(());
        };
        let delta = face.offset();
        let pos = std::array::from_fn(|i| target[i] + delta[i]);
        if !self.can_edit(pos) || !level.dimension.contains_y(pos[1]) {
            return Ok(());
        }
        let held = self.data.inventory.held();
        if held.is_empty() {
            return Ok(());
        }
        let Some(id) = level.registry.block_id(held.name()) else {
            return Ok(());
        };
        let old = level.block(pos)?;
        if (old != level.registry.air() && !level.blocks.get(old).is_some_and(|p| p.liquid))
            || !handler.block_change(self, pos, old, id)
        {
            return self.send(&UpdateBlock {
                position: pos,
                new_block_runtime_id: old,
                flags: 3,
                layer: 0,
            });
        }
        if level.set_block(pos, id)? {
            super::windows::place_container(level, pos, held)?;
            sim.changed(level, pos);
            if self.data.game_mode == 0 {
                self.data.inventory.take_held(1)?;
                self.sync_inventory()?;
            }
        }
        Ok(())
    }
}

impl Server {
    fn others(&self, id: Uuid, packet: &impl Packet) {
        let Some(sender) = self.players.get(&id) else {
            return;
        };
        for (&other, p) in &self.players {
            if id != other && p.sees_player(sender) && p.data.dimension == sender.data.dimension {
                let _ = p.send(packet);
            }
        }
    }
    pub(super) fn handle_packet(&mut self, id: Uuid, mut packet: AnyPacket) -> Result<()> {
        let Some(p) = self.players.get_mut(&id) else {
            return Ok(());
        };
        if !self.handler.packet(p, &mut packet) {
            return Ok(());
        }
        if let AnyPacket::PlayerAuthInput(input) = &mut packet {
            if p.last_input.is_some_and(|last| last >= input.tick) {
                return Ok(());
            }

            ensure!(
                input
                    .position
                    .iter()
                    .all(|v| v.is_finite() && v.abs() < 30_000_000.)
                    && input.pitch.is_finite()
                    && input.yaw.is_finite()
                    && input.head_yaw.is_finite(),
                "invalid movement"
            );
            let [x, y, z] = input.position.map(f64::from);
            let mut next = [x, y - 1.62, z];
            if distance(next, p.data.position) > 32. {
                return p.teleport(p.data.position);
            }
            let moved = distance(next, p.data.position) > 0.0001
                || p.data.pitch != input.pitch
                || p.data.yaw != input.yaw;
            if moved
                && !self
                    .handler
                    .move_player(p, &mut next, input.yaw, input.pitch)
            {
                return p.teleport(p.data.position);
            }
            if next != [x, y - 1.62, z] {
                input.position = packets::eye(next);
                p.teleport(next)?;
            }
        }
        if self.actor_packet(id, &mut packet)? {
            return Ok(());
        }
        let Some(p) = self.players.get_mut(&id) else {
            return Ok(());
        };
        let dim = p.data.dimension;
        let level = self
            .worlds
            .get_mut(&dim)
            .context("unknown player dimension")?;
        let sim = self
            .simulations
            .get_mut(&dim)
            .context("missing simulation")?;
        let r = &self.resources;
        match packet {
            AnyPacket::BlockPickRequest(req) => {
                p.pick_block(level, req.position, &mut *self.handler)?
            }
            AnyPacket::ServerBoundDiagnostics(data) => self.handler.diagnostics(p, &data),
            AnyPacket::BookEdit(edit) => {
                let slot = usize::try_from(edit.inventory_slot)?;
                let inv = &mut p.data.inventory.main;
                let book = inv.item(slot)?.edit_book(&r.registry, &edit)?;
                inv.set_item(slot, book)?;
                p.sync_inventory()?;
            }
            AnyPacket::ContainerClose(c) => p.close_window(c.window_id)?,
            AnyPacket::Interact(i) if i.action_type == INTERACT_ACTION_OPEN_INVENTORY as u8 => {
                p.open_inventory()?
            }
            AnyPacket::ServerBoundLoadingScreen(screen) => p.travel.ack(&screen)?,
            AnyPacket::ModalFormResponse(resp) => {
                if let Some(form) = p.forms.remove(&resp.form_id) {
                    let value = form.validate(&resp)?;
                    self.handler.form_response(p, resp.form_id, value);
                }
            }
            AnyPacket::PlayerSkin(update) => {
                let skin = crate::skin::Skin::from_protocol(update.skin)?;
                if self.handler.skin_change(p, &skin) {
                    p.skin = skin.to_protocol()?;
                    let update = PlayerSkin {
                        uuid: id,
                        skin: p.skin.clone(),
                        ..Default::default()
                    };
                    for viewer in self.players.values() {
                        let _ = viewer.send(&update);
                    }
                }
            }
            AnyPacket::Text(text) => {
                let message = text.message.trim();
                if !message.is_empty()
                    && message.chars().count() <= 512
                    && !message.contains(['\r', '\n', '\0'])
                    && let Some(body) = self.handler.chat(p, message)
                {
                    let chat = Text {
                        text_type: TEXT_TYPE_CHAT as u8,
                        message: body,
                        source_name: p.identity.display_name.clone(),
                        xuid: p.identity.xuid.clone(),
                        ..Default::default()
                    };
                    for other in self.players.values() {
                        let _ = other.send(&chat);
                    }
                }
            }
            AnyPacket::CommandRequest(c) => {
                if !self.handler.command(p, &c.command_line) {
                    match c.command_line.trim() {
                        "/list" => {
                            let names = self
                                .players
                                .values()
                                .map(|x| x.identity.display_name.clone())
                                .collect::<Vec<_>>();
                            self.players[&id].message(&names.join(", "));
                        }
                        "/help" => p.message("/help, /list"),
                        _ => {
                            let result = self.commands.execute(p, &c.command_line);
                            let success = result.is_ok();
                            let messages = result.unwrap_or_else(|e| vec![e.to_string()]);
                            p.send(&CommandOutput {
                                command_origin: c.command_origin,
                                output_type: 3,
                                success_count: if success { messages.len() as u32 } else { 0 },
                                output_messages: messages
                                    .into_iter()
                                    .map(|message| CommandOutputMessage {
                                        success,
                                        message,
                                        ..Default::default()
                                    })
                                    .collect(),
                                data_set: None,
                            })?;
                        }
                    }
                }
            }
            AnyPacket::RequestChunkRadius(req) => {
                p.radius = req
                    .chunk_radius
                    .clamp(1, r.config.players.maximum_chunk_radius);
                p.center = None;
                p.send(&ChunkRadiusUpdated {
                    chunk_radius: p.radius,
                })?;
            }
            AnyPacket::SubChunkRequest(req) => {
                p.send(&level.sub_chunks(&req)?)?;
            }
            AnyPacket::MobEquipment(m) => {
                if m.hot_bar_slot <= 8 && m.window_id == 0 {
                    if p.data.inventory.held_slot != m.hot_bar_slot {
                        p.consumption = Default::default();
                    }
                    p.data.inventory.held_slot = m.hot_bar_slot;
                }
            }
            AnyPacket::InventoryTransaction(t) => match t.transaction_data {
                InventoryTransactionData::UseItemTransactionData(action) => {
                    p.use_item(&action, self.tick, level, sim, &mut *self.handler)?
                }
                InventoryTransactionData::ReleaseItemTransactionData(_) => {
                    p.consumption = Default::default()
                }
                _ => p.sync_inventory()?,
            },
            AnyPacket::ItemStackRequest(req) => p.inventory_request(&req, &r.catalog, level)?,
            AnyPacket::PlayerAction(a) => p.action(
                a.action_type,
                a.block_position,
                self.tick,
                level,
                sim,
                &mut *self.handler,
            )?,
            AnyPacket::PlayerAuthInput(input) => {
                p.input_flags(&input.input_data);
                p.last_input = Some(input.tick);
                let [x, y, z] = input.position.map(f64::from);
                let next = [x, y - 1.62, z];
                let moved = distance(next, p.data.position) > 0.0001
                    || p.data.pitch != input.pitch
                    || p.data.yaw != input.yaw;
                p.data.position = next;
                p.data.pitch = input.pitch;
                p.data.yaw = input.yaw;
                if let Some(actions) = input.block_actions {
                    for a in actions {
                        p.action(
                            a.action,
                            a.block_pos,
                            self.tick,
                            level,
                            sim,
                            &mut *self.handler,
                        )?;
                    }
                }
                if let Some(req) = input.item_stack_request {
                    p.inventory_request(
                        &ItemStackRequest {
                            requests: vec![req],
                        },
                        &r.catalog,
                        level,
                    )?;
                }
                if let Some(action) = input.item_interaction_data {
                    p.use_item(&action, self.tick, level, sim, &mut *self.handler)?;
                }
                if moved {
                    let movement = MovePlayer {
                        entity_runtime_id: p.runtime_id,
                        position: packets::eye(next),
                        pitch: input.pitch,
                        yaw: input.yaw,
                        head_yaw: input.head_yaw,
                        tick: self.tick as u64,
                        ..Default::default()
                    };
                    self.others(id, &movement);
                }
            }
            AnyPacket::Animate(mut anim) => {
                anim.entity_runtime_id = p.runtime_id;
                self.others(id, &*anim);
            }
            AnyPacket::Emote(mut emote) if !r.config.server.mute_emote_chat => {
                emote.entity_runtime_id = p.runtime_id;
                emote.xuid = p.identity.xuid.clone();
                self.others(id, &*emote);
            }
            AnyPacket::RequestAbility(req)
                if req.ability == ABILITY_FLYING && p.data.game_mode == 1 =>
            {
                p.flying = matches!(req.value, Value::Bool(true));
                p.send(&UpdateAbilities {
                    ability_data: p.abilities(1),
                })?;
            }
            AnyPacket::NetworkStackLatency(mut latency) if latency.needs_response => {
                latency.needs_response = false;
                p.send(&*latency)?;
            }
            AnyPacket::Respawn(_) if p.data.living.dead() => {
                p.data.living = Living::default();
                p.teleport(level.spawn.map(f64::from))?;
                p.send(&Respawn {
                    position: packets::eye(p.data.position),
                    state: 1,
                    entity_runtime_id: 1,
                })?;
                p.send(&p.attributes())?;
            }
            _ => {}
        }
        Ok(())
    }
}
