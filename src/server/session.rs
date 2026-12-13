use super::*;
use crate::{
    storage::player::PlayerData,
    world::{block_pos, chunk_pos},
};
use std::collections::VecDeque;

pub struct Player {
    pub identity: IdentityData,
    pub data: PlayerData,
    pub runtime_id: u64,
    pub authenticated: bool,
    pub skin: Skin,
    pub platform: i32,
    pub debug: crate::ui::debug::Renderer,
    pub(crate) input_locks: u32,
    pub(super) mined_xp: Vec<(BlockPos, u32)>,
    pub(super) mined_drops: Vec<(BlockPos, crate::item::Stack)>,
    pub(super) consumption: super::consume::Consumption,
    pub(super) sent_effects: Vec<crate::entity::Effect>,
    pub(super) weather: Option<(bool, bool)>,
    pub(super) windows: super::windows::Windows,
    pub(super) travel: super::travel::Travel,
    pub(super) forms: HashMap<u32, crate::ui::Form>,
    next_form: u32,
    shield_id: i32,
    pub(super) view: super::view::Viewer,
    pub sneaking: bool,
    pub swimming: bool,
    pub crawling: bool,
    pub gliding: bool,
    pub(super) flying: bool,
    pub(super) mining: Option<(BlockPos, i64, u32)>,
    pub(super) last_input: Option<u64>,
    pub(super) radius: i32,
    pub(super) center: Option<ChunkPos>,
    pub(super) loaded: HashSet<ChunkPos>,
    pub(super) queued: VecDeque<ChunkPos>,
    pub(super) outgoing: mpsc::Sender<Vec<RawPacket>>,
}

impl Player {
    pub fn send<P: Packet>(&self, packet: &P) -> Result<()> {
        let mut io = Io::writer();
        io.shield_id = self.shield_id;
        packet.clone().marshal(&mut io)?;
        self.send_batch(vec![RawPacket {
            header: Header {
                id: P::ID,
                ..Default::default()
            },
            payload: io.finish(),
        }])
    }
    pub fn send_batch(&self, packets: Vec<RawPacket>) -> Result<()> {
        self.outgoing
            .try_send(packets)
            .map_err(|_| anyhow::anyhow!("player disconnected or outbound queue full"))
    }
    pub fn show_form(&mut self, form: crate::ui::Form) -> Result<u32> {
        ensure!(self.forms.len() < 64, "too many pending forms");
        self.next_form = self.next_form.wrapping_add(1);
        let id = self.next_form;
        self.send(&form.request(id)?)?;
        self.forms.insert(id, form);
        Ok(id)
    }
    pub fn message(&self, message: &str) {
        for line in message.lines().filter(|s| !s.is_empty()) {
            let _ = self.send(&Text {
                text_type: constants::TEXT_TYPE_SYSTEM as u8,
                message: line.into(),
                ..Default::default()
            });
        }
    }
    pub fn disconnect(&self, message: &str) {
        let _ = self.send(&Disconnect {
            message: message.into(),
            ..Default::default()
        });
    }
    pub fn teleport(&mut self, pos: [f64; 3]) -> Result<()> {
        ensure!(
            pos.iter().all(|v| v.is_finite() && v.abs() <= 30_000_000.),
            "invalid position"
        );
        self.data.position = pos;
        self.send(&MovePlayer {
            entity_runtime_id: 1,
            mode: 2,
            position: packets::eye(pos),
            pitch: self.data.pitch,
            yaw: self.data.yaw,
            head_yaw: self.data.yaw,
            teleport_data: Some(TeleportData::default()),
            ..Default::default()
        })
    }
    pub fn set_game_mode(&mut self, game_type: i32) -> Result<()> {
        ensure!((0..=3).contains(&game_type), "invalid game mode");
        self.data.game_mode = game_type;
        self.flying = game_type == 3;
        self.send(&SetPlayerGameType { game_type })?;
        self.send(&UpdateAbilities {
            ability_data: self.abilities(1),
        })
    }
    pub fn chunk(&self) -> ChunkPos {
        chunk_pos(block_pos(self.data.position))
    }
    fn send_recipes(&self, recipes: &CraftingData) -> Result<()> {
        let mut rest = recipes.clone();
        let mut clear = rest.clear_recipes;
        macro_rules! send_groups {
            ($($field:ident),+) => { $(
                for group in std::mem::take(&mut rest.$field).chunks(192) {
                    self.send(&CraftingData{$field:group.to_vec(),clear_recipes:std::mem::take(&mut clear),..Default::default()})?;
                }
            )+ };
        }
        send_groups!(
            shaped_recipes,
            shapeless_recipes,
            user_data_shapeless_recipes
        );
        rest.clear_recipes = clear;
        self.send(&rest)
    }
    pub fn sync_inventory(&self) -> Result<()> {
        for packet in self.data.inventory.contents() {
            self.send(&packet)?;
        }
        Ok(())
    }
}

async fn pump(
    conn: &Conn,
    mut outgoing: mpsc::Receiver<Vec<RawPacket>>,
    tx: &mpsc::Sender<Event>,
) -> Result<()> {
    let id = conn.identity.identity;
    let read = async {
        loop {
            let packet = conn.read_packet().await?;
            if matches!(packet, AnyPacket::Disconnect(_)) {
                break;
            }
            if tx.send(Event::Packet(id, packet)).await.is_err() {
                break;
            }
        }
        Ok(())
    };
    let write = async {
        while let Some(mut batch) = outgoing.recv().await {
            let mut bytes: usize = batch.iter().map(|raw| raw.payload.len()).sum();
            while bytes < 64 * 1024 && batch.len() < 256 {
                let Ok(next) = outgoing.try_recv() else {
                    break;
                };
                bytes += next.iter().map(|raw| raw.payload.len()).sum::<usize>();
                batch.extend(next);
            }
            let close = batch.iter().any(|p| p.header.id == Disconnect::ID);
            timeout(Duration::from_secs(15), conn.write_batch(&batch))
                .await
                .with_context(|| {
                    format!(
                        "write timeout for {} on packet {} ({} bytes)",
                        conn.identity.display_name,
                        batch.first().map_or(0, |p| p.header.id),
                        bytes
                    )
                })??;
            if batch.iter().any(|p| p.header.id == CraftingData::ID) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            if close {
                break;
            }
        }
        Ok(())
    };
    tokio::select! {r=read=>r,r=write=>r}
}

impl Server {
    pub(super) fn join(
        &mut self,
        conn: Conn,
        data: PlayerData,
        tx: mpsc::Sender<Event>,
        tasks: &mut JoinSet<()>,
    ) -> Result<()> {
        let id = conn.identity.identity;
        let (outgoing, rx) = mpsc::channel(256);
        let mut p = Player {
            identity: conn.identity.clone(),
            authenticated: conn.authenticated(),
            data,
            runtime_id: self.next_id,
            windows: Default::default(),
            debug: Default::default(),
            input_locks: 0,
            weather: None,
            consumption: Default::default(),
            mined_drops: vec![],
            mined_xp: vec![],
            sent_effects: vec![],
            travel: Default::default(),
            forms: Default::default(),
            next_form: 0,
            shield_id: self
                .resources
                .registry
                .item_id("minecraft:shield")
                .context("shield is missing")?,
            skin: crate::skin::Skin::from_login(&conn.client_data)?.to_protocol()?,
            platform: conn.client_data["DeviceOS"].as_i64().unwrap_or_default() as i32,
            radius: conn
                .game
                .chunk_radius
                .min(self.resources.config.players.maximum_chunk_radius),
            outgoing,
            loaded: HashSet::new(),
            queued: VecDeque::new(),
            center: None,
            last_input: None,
            view: Default::default(),
            sneaking: false,
            swimming: false,
            crawling: false,
            gliding: false,
            flying: false,
            mining: None,
        };
        self.next_id += 1;
        tasks.spawn(async move {
            if let Err(e) = pump(&conn, rx, &tx).await {
                eprintln!("Player session ended {e:#}");
            }
            let _ = tx.send(Event::Left(id)).await;
            let _ = conn.close().await;
        });
        let r = &self.resources;
        let mut entries = vec![p.list_entry(1)];
        entries.extend(
            self.players
                .values()
                .map(|other| other.list_entry(other.runtime_id)),
        );
        p.send(&PlayerList { entries })?;
        p.send(&r.biomes)?;
        p.send(&self.commands.available())?;
        p.send(&UpdateAbilities {
            ability_data: p.abilities(1),
        })?;
        p.send(&p.attributes())?;
        p.send(&r.catalog.creative)?;
        p.send_recipes(&r.catalog.crafting)?;
        p.send(&r.catalog.trim)?;
        p.sync_inventory()?;
        self.handler.join(&mut p);
        for other in self.players.values() {
            let _ = other.send(&PlayerList {
                entries: vec![p.list_entry(p.runtime_id)],
            });
        }
        let msg = format!("§e{} joined the game", p.identity.display_name);
        self.players.insert(id, p);
        if !r.config.server.disable_join_quit_messages {
            self.broadcast(&msg);
        }
        self.status()
    }
    pub(super) fn leave(&mut self, id: Uuid) -> Result<()> {
        if let Some(mut p) = self.players.remove(&id) {
            self.actors.forget_viewer(id);
            p.data.inventory.close_crafting();
            self.handler.quit(&p);
            if let Some(db) = &self.resources.player_db {
                db.save(&p.identity, &p.data, self.registry())?;
            }
            for other in self.players.values() {
                let _ = other.send(&PlayerList {
                    entries: vec![PlayerListEntry {
                        uuid: id,
                        action_type: 1,
                        ..Default::default()
                    }],
                });
            }
            if !self.resources.config.server.disable_join_quit_messages {
                self.broadcast(&format!("§e{} left the game", p.identity.display_name));
            }
            self.status()?;
        }
        Ok(())
    }
}
