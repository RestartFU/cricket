use crate::{
    Config,
    block::Blocks,
    item::Catalog,
    level::{Level, flat},
    registry::Registry,
    storage::{
        WorldDb,
        player::{PlayerData, PlayerDb},
    },
    world::{Biomes, Dimension},
};
use anyhow::{Context, Result, ensure};
use rustytunnel::{
    Conn, GameData, Listener, login::IdentityData, nbt::Value, nethernet::endpoint::Status,
    protocol::*, resource::Pack,
};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{MissedTickBehavior, interval, timeout},
};
use uuid::Uuid;

mod consume;
pub use consume::Consumable;
mod actors;
pub use actors::{Actor, ActorKind, Actors};
mod environment;
mod handle;
pub use handle::{PlayerHandle, ServerHandle};
mod network;
mod packets;
mod pick;
mod placement;
mod play;
mod session;
mod stream;
mod travel;
mod view;
mod windows;
pub use session::Player;
pub use windows::VirtualWindow;

pub trait Handler: Send + 'static {
    fn admit(&mut self, _identity: &IdentityData) -> Result<()> {
        Ok(())
    }
    fn join(&mut self, _player: &mut Player) {}
    fn change_dimension(
        &mut self,
        _player: &Player,
        _destination: Dimension,
        _position: &mut [f64; 3],
    ) -> bool {
        true
    }
    fn move_player(
        &mut self,
        _player: &Player,
        _position: &mut [f64; 3],
        _yaw: f32,
        _pitch: f32,
    ) -> bool {
        true
    }
    fn form_response(
        &mut self,
        _player: &mut Player,
        _id: u32,
        _response: Option<serde_json::Value>,
    ) {
    }
    fn quit(&mut self, _player: &Player) {}
    fn chat(&mut self, _player: &Player, message: &str) -> Option<String> {
        Some(message.to_owned())
    }
    fn command(&mut self, _player: &mut Player, _command: &str) -> bool {
        false
    }
    fn skin_change(&mut self, _player: &Player, _skin: &crate::skin::Skin) -> bool {
        true
    }
    fn consume(&mut self, _player: &Player, _item: &crate::item::Stack) -> bool {
        true
    }
    fn block_pick(&mut self, _player: &Player, _pos: BlockPos, _block: u32) -> bool {
        true
    }
    fn block_change(
        &mut self,
        _player: &Player,
        _position: BlockPos,
        _old: u32,
        _new: u32,
    ) -> bool {
        true
    }
    fn diagnostics(&mut self, _player: &mut Player, _data: &ServerBoundDiagnostics) {}
    fn packet(&mut self, _player: &mut Player, _packet: &mut AnyPacket) -> bool {
        true
    }
    fn tick(&mut self, _worlds: &mut HashMap<i32, Level>, _players: &mut HashMap<Uuid, Player>) {}
}
impl Handler for () {}

struct Resources {
    registry: Arc<Registry>,
    catalog: Catalog,
    biomes: BiomeDefinitionList,
    player_db: Option<PlayerDb>,
    world_db: Option<Arc<WorldDb>>,
    config: Config,
}

pub struct Server {
    jobs: mpsc::Sender<handle::Job>,
    queue: mpsc::Receiver<handle::Job>,
    stopping: bool,
    pub actors: Actors,
    listener: Arc<Listener>,
    udp: network::UdpPort,
    resources: Arc<Resources>,
    pub worlds: HashMap<i32, Level>,
    simulations: HashMap<i32, crate::world::Simulation>,
    players: HashMap<Uuid, Player>,
    pending: HashSet<Uuid>,
    pub commands: crate::command::Commands,
    handler: Box<dyn Handler>,
    next_id: u64,
    tick: i64,
}

enum Event {
    Login(Box<Conn>),
    Ready(Uuid, Result<Box<(Conn, PlayerData)>>),
    Packet(Uuid, AnyPacket),
    Left(Uuid),
}

impl Server {
    pub async fn bind(config: Config) -> Result<Self> {
        Self::with_registry(config, Registry::vanilla()?, vec![]).await
    }
    pub async fn with_registry(
        config: Config,
        registry: Registry,
        mut packs: Vec<Pack>,
    ) -> Result<Self> {
        config.validate()?;
        if config.resources.auto_build_pack
            && let Some(pack) = registry.resources.build()?
        {
            packs.push(pack);
        }
        let registry = Arc::new(registry);
        let blocks = Arc::new(Blocks::vanilla(&registry)?);
        let db = config
            .world
            .save_data
            .then(|| WorldDb::open(&config.world.folder))
            .transpose()?
            .map(Arc::new);
        let settings = db
            .as_ref()
            .map(|db| db.level())
            .transpose()?
            .unwrap_or_default();
        let mut worlds = HashMap::new();
        for dim in [Dimension::Overworld, Dimension::Nether, Dimension::End] {
            let mut level = Level::new(
                dim,
                registry.clone(),
                blocks.clone(),
                Box::new(flat(dim, &registry)?),
                db.clone(),
            );
            level.random_tick_speed = config.world.random_tick_speed;
            level.relight_changes = config.world.relight_block_changes;
            environment::load(&mut level, &settings);
            worlds.insert(dim.id(), level);
        }
        let player_db = config
            .players
            .save_data
            .then(|| PlayerDb::open(&config.players.folder))
            .transpose()?;
        let catalog = Catalog::load(&registry)?;
        let biomes = Biomes::vanilla()?.definitions();
        let (listener, udp) = network::listen(&config, packs).await?;
        let resources = Arc::new(Resources {
            config,
            registry,
            player_db,
            world_db: db,
            catalog,
            biomes,
        });
        let simulations = worlds
            .iter()
            .map(|(id, w)| {
                (
                    *id,
                    crate::world::Simulation::with_tick(w.dimension, w.clock.current_tick),
                )
            })
            .collect();
        let (jobs, queue) = mpsc::channel(256);
        let server = Self {
            jobs,
            queue,
            stopping: false,
            actors: Actors::default(),
            listener: Arc::new(listener),
            udp,
            resources,
            worlds,
            simulations,
            players: HashMap::new(),
            pending: HashSet::new(),
            commands: Default::default(),
            handler: Box::new(()),
            next_id: 2,
            tick: 0,
        };
        server.status()?;
        Ok(server)
    }
    pub fn set_handler(&mut self, handler: impl Handler) {
        self.handler = Box::new(handler);
    }
    pub fn players(&self) -> impl Iterator<Item = &Player> {
        self.players.values()
    }
    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.listener
            .local_addr()
            .context("missing listener address")
    }
    pub fn registry(&self) -> &Registry {
        &self.resources.registry
    }
    fn status(&self) -> Result<()> {
        let cfg = &self.resources.config;
        let count = self.players.len() as i64;
        self.listener.set_status(Status {
            server_name: cfg.server.name.clone(),
            protocol: CURRENT_PROTOCOL.into(),
            version: CURRENT_VERSION.into(),
            level_name: "World".into(),
            player_count: count,
            max_player_count: self.max_player_count() as i64,
            game_type: cfg.world.game_mode,
        })
    }
    pub fn broadcast(&self, message: &str) {
        for player in self.players.values() {
            player.message(message);
        }
    }
    pub fn save(&mut self) -> Result<()> {
        self.save_actors()?;
        for (dim, world) in &mut self.worlds {
            let sim = self
                .simulations
                .get_mut(dim)
                .context("missing world simulation")?;
            world.save_with_simulation(sim)?;
        }
        if let Some(db) = &self.resources.world_db {
            let world = &self.worlds[&0];
            let mut level = db.level()?;
            environment::store(world, &mut level);
            db.save_level(&level)?;
            db.flush()?;
        }
        if let Some(db) = &self.resources.player_db {
            for p in self.players.values() {
                db.save(&p.identity, &p.data, self.registry())?;
            }
            db.flush()?;
        }
        Ok(())
    }
    pub async fn serve_until(mut self, shutdown: impl Future<Output = ()>) -> Result<()> {
        let (tx, mut rx) = mpsc::channel(512);
        let mut tasks = JoinSet::new();
        let listener = self.listener.clone();
        let login_tx = tx.clone();
        tasks.spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(conn) => {
                        if login_tx.send(Event::Login(Box::new(conn))).await.is_err() {
                            break;
                        }
                    }
                    Err(err) => eprintln!("Login failed {err:#}"),
                }
            }
        });
        let batch_size = self.queue.max_capacity();
        let mut ready = Vec::new();
        let mut timer = interval(Duration::from_millis(50));
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        tokio::pin!(shutdown);
        while !self.stopping {
            tokio::select! {
                _ = &mut shutdown => break,
                _ = timer.tick() => self.advance()?,
                _ = self.queue.recv_many(&mut ready, batch_size) => {
                    for job in ready.drain(..) {
                        job(&mut self);
                        if self.stopping {
                            break;
                        }
                    }
                }
                Some(result) = tasks.join_next() => { result?; }
                Some(event) = rx.recv() => self.process_event(event, &tx, &mut tasks)?,
            }
        }
        self.queue.close();
        for p in self.players.values_mut() {
            let _ = p.reset_screens();
            p.data.inventory.close_crafting();
            p.disconnect("Server closed");
        }
        let saved = self.save();
        tokio::time::sleep(Duration::from_millis(100)).await;
        tasks.shutdown().await;
        self.listener.close();
        saved.and(self.udp.close().await)
    }
    fn process_event(
        &mut self,
        event: Event,
        tx: &mpsc::Sender<Event>,
        tasks: &mut JoinSet<()>,
    ) -> Result<()> {
        match event {
            Event::Login(conn) => {
                let id = conn.identity.identity;
                let max = self.resources.config.players.max_count;
                let validation = if self.pending.contains(&id) || self.players.contains_key(&id) {
                    Err(anyhow::anyhow!("Already connected"))
                } else if max != 0 && self.players.len() + self.pending.len() >= max {
                    Err(anyhow::anyhow!("Server full"))
                } else {
                    self.handler.admit(&conn.identity)
                };
                if let Err(reason) = validation {
                    tasks.spawn(async move {
                        let _ = conn.disconnect(reason.to_string()).await;
                    });
                    return Ok(());
                }
                self.pending.insert(id);
                let tx = tx.clone();
                let resources = self.resources.clone();
                let spawn = self.worlds[&0].spawn;
                let time = self.worlds[&0].clock.time;
                tasks.spawn(async move {
                    let result = Self::spawn(*conn, resources, spawn, time).await;
                    let _ = tx.send(Event::Ready(id, result)).await;
                });
            }
            Event::Ready(id, result) => {
                self.pending.remove(&id);
                if let Err(err) = result.and_then(|pair| {
                    let (conn, data) = *pair;
                    self.join(conn, data, tx.clone(), tasks)
                }) {
                    eprintln!("Player spawn failed {err:#}");
                }
            }
            Event::Packet(id, packet) => {
                if let Err(err) = self.handle_packet(id, packet) {
                    eprintln!("Packet rejected {err:#}");
                    if let Some(p) = self.players.get(&id) {
                        p.disconnect("Invalid packet");
                    }
                }
            }
            Event::Left(id) => self.leave(id)?,
        }
        Ok(())
    }
    async fn spawn(
        mut conn: Conn,
        r: Arc<Resources>,
        spawn: BlockPos,
        time: i64,
    ) -> Result<Box<(Conn, PlayerData)>> {
        let data = r
            .player_db
            .as_ref()
            .map(|db| db.load(conn.identity.identity, &r.registry))
            .transpose()?
            .flatten()
            .unwrap_or_else(|| {
                PlayerData::new(
                    [
                        spawn[0] as f64 + 0.5,
                        spawn[1] as f64,
                        spawn[2] as f64 + 0.5,
                    ],
                    r.config.world.game_mode,
                )
            });
        ensure!(
            (0..=2).contains(&data.dimension),
            "unregistered saved dimension"
        );
        let mut game = GameData::default();
        let start = &mut game.start;
        start.world_name = r.config.server.name.clone();
        start.world_spawn = spawn;
        start.dimension = data.dimension;
        start.time = time;
        start.difficulty = 2;
        start.player_game_mode = data.game_mode;
        start.world_game_mode = r.config.world.game_mode;
        start.player_permissions = 1;
        start.player_position = packets::eye(data.position);
        start.pitch = data.pitch;
        start.yaw = data.yaw;
        start.server_authoritative_inventory = true;
        start
            .player_movement_settings
            .server_authoritative_block_breaking = true;
        start.blocks = r.registry.blocks.clone();
        start.game_rules = ["naturalregeneration", "locatorBar"]
            .map(|name| GameRule {
                name: name.into(),
                value: Value::Bool(false),
                ..Default::default()
            })
            .to_vec();
        game.items.items = r.registry.items().to_vec();
        game.shapes = r.registry.shapes.clone();
        game.chunk_radius = r.config.players.maximum_chunk_radius.min(16);
        timeout(Duration::from_secs(30), conn.start_game(game)).await??;
        Ok(Box::new((conn, data)))
    }
}
