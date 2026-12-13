use super::*;
impl Actors {
    pub(super) fn sync(&mut self, players: &HashMap<Uuid, Player>, tick: u64, shield: i32) {
        self.views.retain(|id, _| players.contains_key(id));
        let snapshots: Vec<_> = self
            .active
            .iter()
            .map(|(&id, a)| {
                (
                    id,
                    a,
                    chunk_pos(block_pos(a.body().position)),
                    Arc::new(a.snapshot()),
                )
            })
            .collect();
        for (&uuid, p) in players {
            if p.outgoing.capacity() < 4 {
                continue;
            }
            let old = self.views.entry(uuid).or_default();
            let mut next = HashMap::with_capacity(old.len());
            let mut batch = Vec::new();
            for (id, actor, chunk, snapshot) in &snapshots {
                if p.data.dimension != actor.dimension || !p.loaded.contains(chunk) {
                    continue;
                }
                let previous = old.get(id);
                if let Some(previous) = previous
                    && !snapshot.replace(previous)
                {
                    let Ok(changes) = snapshot.changes(previous, *id, actor, p.runtime_id, tick)
                    else {
                        continue;
                    };
                    batch.extend(changes);
                } else {
                    let Ok(spawn) = snapshot.spawn(actor, *id, p.runtime_id, shield) else {
                        continue;
                    };
                    if previous.is_some()
                        && let Ok(packet) = (RemoveActor {
                            entity_unique_id: *id as i64,
                        })
                        .to_packet()
                    {
                        batch.push(packet);
                    }
                    batch.push(spawn);
                }
                next.insert(*id, snapshot.clone());
            }
            for &id in old.keys() {
                if !next.contains_key(&id)
                    && let Ok(packet) = (RemoveActor {
                        entity_unique_id: id as i64,
                    })
                    .to_packet()
                {
                    batch.push(packet);
                }
            }
            if batch.is_empty() || p.send_batch(batch).is_ok() {
                *old = next;
            }
        }
    }
    pub(super) fn event(&self, players: &HashMap<Uuid, Player>, id: u64, event: i32) {
        for (uuid, player) in players {
            if self.views.get(uuid).is_some_and(|v| v.contains_key(&id)) {
                let _ = player.send(&ActorEvent {
                    entity_runtime_id: id,
                    event_type: event as u8,
                    ..Default::default()
                });
            }
        }
    }
    pub(super) fn picked_up(&self, players: &HashMap<Uuid, Player>, id: u64, taker: u64) {
        for (uuid, player) in players {
            if self.views.get(uuid).is_some_and(|v| v.contains_key(&id)) {
                let _ = player.send(&TakeItemActor {
                    item_entity_runtime_id: id,
                    taker_entity_runtime_id: if player.runtime_id == taker { 1 } else { taker },
                });
            }
        }
    }
}
