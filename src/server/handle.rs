use super::*;
use tokio::sync::oneshot;

pub(super) type Job = Box<dyn FnOnce(&mut Server) + Send>;

#[derive(Clone)]
pub struct ServerHandle(pub(super) mpsc::Sender<Job>);

impl Server {
    pub fn handle(&self) -> ServerHandle {
        ServerHandle(self.jobs.clone())
    }
    pub fn player_count(&self) -> usize {
        self.players.len()
    }
    pub fn max_player_count(&self) -> usize {
        match self.resources.config.players.max_count {
            0 => self.player_count() + 1,
            n => n,
        }
    }
    pub fn player_by_name(&self, name: &str) -> Option<&Player> {
        let key = name.to_lowercase();
        self.players
            .values()
            .find(|p| p.identity.display_name.to_lowercase() == key)
    }
    pub fn player_by_xuid(&self, xuid: &str) -> Option<&Player> {
        self.players.values().find(|p| p.identity.xuid == xuid)
    }
    pub fn world(&self) -> &Level {
        &self.worlds[&0]
    }
    pub fn nether(&self) -> &Level {
        &self.worlds[&1]
    }
    pub fn end(&self) -> &Level {
        &self.worlds[&2]
    }
    pub fn player(&self, id: Uuid) -> Option<&Player> {
        self.players.get(&id)
    }
    pub fn player_mut(&mut self, id: Uuid) -> Option<&mut Player> {
        self.players.get_mut(&id)
    }
    pub fn with_player<R>(
        &mut self,
        id: Uuid,
        action: impl FnOnce(&mut Level, &mut Player) -> R,
    ) -> Option<R> {
        let player = self.players.get_mut(&id)?;
        let world = self.worlds.get_mut(&player.data.dimension)?;
        Some(action(world, player))
    }
    pub fn current_tick(&self) -> i64 {
        self.tick
    }
    pub fn stop(&mut self) {
        self.stopping = true;
    }
}

impl ServerHandle {
    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    pub async fn call<R: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Server) -> R + Send + 'static,
    ) -> Result<R> {
        let (tx, rx) = oneshot::channel();
        let job = Box::new(move |s: &mut Server| {
            if !tx.is_closed() {
                let _ = tx.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                    || action(s),
                )));
            }
        });
        self.0
            .send(job)
            .await
            .map_err(|_| anyhow::anyhow!("server closed"))?;
        rx.await
            .context("server closed")?
            .map_err(|_| anyhow::anyhow!("server task panicked"))
    }

    pub async fn call_actor<R: Send + 'static>(
        &self,
        id: u64,
        action: impl FnOnce(&mut Level, &mut Actor) -> R + Send + 'static,
    ) -> Result<R> {
        self.call(move |s| {
            let actor = s.actors.get_mut(id).context("actor removed")?;
            let world = s
                .worlds
                .get_mut(&actor.dimension)
                .context("unknown dimension")?;
            Ok(action(world, actor))
        })
        .await?
    }

    pub async fn player(&self, id: Uuid) -> Result<Option<PlayerHandle>> {
        let runtime = self
            .call(move |s| s.player(id).map(|p| p.runtime_id))
            .await?;
        Ok(runtime.map(|runtime_id| PlayerHandle {
            server: self.clone(),
            id,
            runtime_id,
        }))
    }
}

#[derive(Clone)]
pub struct PlayerHandle {
    server: ServerHandle,
    id: Uuid,
    runtime_id: u64,
}

impl PlayerHandle {
    pub fn id(&self) -> Uuid {
        self.id
    }
    pub async fn call<R: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Level, &mut Player) -> R + Send + 'static,
    ) -> Result<R> {
        let id = self.id;
        let runtime_id = self.runtime_id;
        self.server
            .call(move |s| {
                s.with_player(id, |world, p| {
                    (p.runtime_id == runtime_id).then(|| action(world, p))
                })
                .flatten()
            })
            .await?
            .context("player session closed")
    }
    pub async fn after<R: Send + 'static>(
        &self,
        delay: Duration,
        action: impl FnOnce(&mut Level, &mut Player) -> R + Send + 'static,
    ) -> Result<R> {
        tokio::select! {
            _=self.server.0.closed()=>anyhow::bail!("server closed"),
            _=tokio::time::sleep(delay)=>self.call(action).await,
        }
    }
}
