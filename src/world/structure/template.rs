use super::{Cell, Format, Secondary, Structure, end, volume};
use crate::{
    level::Level,
    registry::Registry,
    storage::actors::Actor,
    world::{BlockPos, ChunkPos, TickQueue, block_pos, chunk_pos},
};
use anyhow::{Context, Result, bail, ensure};
use rustytunnel::nbt::{Compound, Value};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq)]
pub struct McStructure {
    pub format: Format,
    pub origin: BlockPos,
    pub entities: Vec<Compound>,
    pub metadata: Compound,
    pub(super) size: BlockPos,
    pub(super) cells: Vec<[Option<u32>; 2]>,
    pub(super) positions: BTreeMap<usize, Compound>,
    pub(super) air: u32,
}

impl McStructure {
    pub fn new(size: BlockPos, registry: &Registry) -> Result<Self> {
        let count = volume(size)?;
        ensure!(count <= 1 << 24, "structure exceeds 16 million cells");
        Ok(Self {
            format: Format::default(),
            origin: [0; 3],
            entities: vec![],
            metadata: Compound::new(),
            size,
            cells: vec![[None, None]; count],
            positions: BTreeMap::new(),
            air: registry.air(),
        })
    }
    pub fn dimensions(&self) -> BlockPos {
        self.size
    }
    pub(super) fn index(&self, [x, y, z]: BlockPos) -> Result<usize> {
        let [width, height, length] = self.size;
        ensure!(
            (0..width).contains(&x) && (0..height).contains(&y) && (0..length).contains(&z),
            "position outside structure"
        );
        Ok((x as usize * height as usize + y as usize) * length as usize + z as usize)
    }
    pub fn block(&self, pos: BlockPos, layer: u8) -> Result<Option<u32>> {
        let i = self.index(pos)?;
        self.cells[i]
            .get(usize::from(layer))
            .copied()
            .context("invalid structure layer")
    }
    pub fn position_data(&self, pos: BlockPos) -> Result<Option<&Compound>> {
        Ok(self.positions.get(&self.index(pos)?))
    }
    pub fn cell(&self, pos: BlockPos) -> Result<Cell> {
        let i = self.index(pos)?;
        let [primary, secondary] = self.cells[i];
        let mut cell = Cell {
            primary,
            secondary: secondary.map_or(Secondary::Keep, Secondary::Set),
            ..Cell::default()
        };
        if let Some(data) = self.positions.get(&i) {
            if let Some(value) = data.get("block_entity_data") {
                let Value::Compound(entity) = value else {
                    bail!("invalid structure block entity")
                };
                cell.block_entity = Some(entity.clone());
            }
            if let Some(value) = data.get("tick_queue_data") {
                let Value::List(ticks) = value else {
                    bail!("invalid structure tick queue")
                };
                for tick in ticks {
                    let Value::Compound(record) = tick else {
                        bail!("invalid structure tick record")
                    };
                    let Some(Value::Int(n)) = record.get("tick_delay") else {
                        bail!("missing tick delay")
                    };
                    ensure!(*n >= 0, "negative tick delay");
                    cell.tick_delays.push(*n);
                }
            }
        }
        Ok(cell)
    }
    pub fn set(&mut self, pos: BlockPos, cell: Cell) -> Result<()> {
        let index = self.index(pos)?;
        ensure!(
            cell.primary.is_some() || cell.block_entity.is_none(),
            "block entity without primary block"
        );
        let secondary = match cell.secondary {
            Secondary::Keep => None,
            Secondary::Clear => Some(self.air),
            Secondary::Set(id) => Some(id),
        };
        let mut data = Compound::new();
        if let Some(entity) = cell.block_entity {
            data.insert("block_entity_data".into(), Value::Compound(entity));
        }
        if !cell.tick_delays.is_empty() {
            ensure!(
                cell.tick_delays.iter().all(|&n| n >= 0),
                "negative tick delay"
            );
            data.insert(
                "tick_queue_data".into(),
                Value::List(
                    cell.tick_delays
                        .into_iter()
                        .map(|n| {
                            Value::Compound(Compound::from([("tick_delay".into(), Value::Int(n))]))
                        })
                        .collect(),
                ),
            );
        }
        self.cells[index] = [cell.primary, secondary];
        if data.is_empty() {
            self.positions.remove(&index);
        } else {
            self.positions.insert(index, data);
        }
        Ok(())
    }
    pub fn capture(
        level: &mut Level,
        origin: BlockPos,
        size: BlockPos,
        ticks: Option<&TickQueue>,
    ) -> Result<Self> {
        let [x0, y0, z0] = origin;
        let [x1, y1, z1] = end(origin, size)?;
        ensure!(
            level.dimension.contains_y(y0) && level.dimension.contains_y(y1),
            "capture outside world height"
        );
        let mut result = Self::new(size, &level.registry)?;
        result.origin = origin;
        let void = level.registry.block_id("minecraft:structure_void");
        let mut delays: HashMap<BlockPos, Vec<i32>> = HashMap::new();
        if let Some(queue) = ticks {
            for t in queue.pending() {
                let [x, y, z] = t.pos;
                if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) && (z0..=z1).contains(&z) {
                    let delay = t.tick.saturating_sub(queue.current()).max(0);
                    delays.entry(t.pos).or_default().push(i32::try_from(delay)?);
                }
            }
        }
        for cx in x0 >> 4..=x1 >> 4 {
            for cz in z0 >> 4..=z1 >> 4 {
                let cp = [cx, cz];
                let (chunk, mut entities) = level.structure_column(cp)?;
                for x in x0.max(cx << 4)..=x1.min((cx << 4) + 15) {
                    for y in y0..=y1 {
                        for z in z0.max(cz << 4)..=z1.min((cz << 4) + 15) {
                            let p = [x, y, z];
                            let id = chunk.block(p, 0);
                            if Some(id) == void {
                                continue;
                            }
                            let liquid = chunk.block(p, 1);
                            result.set(
                                [x - x0, y - y0, z - z0],
                                Cell {
                                    primary: Some(id),
                                    secondary: if liquid == chunk.air() {
                                        Secondary::Keep
                                    } else {
                                        Secondary::Set(liquid)
                                    },
                                    block_entity: entities.remove(&p),
                                    tick_delays: delays.remove(&p).unwrap_or_default(),
                                },
                            )?;
                        }
                    }
                }
                for actor in level.actors(cp)? {
                    if !actor.data.contains_key("Pos") {
                        continue;
                    }
                    let [x, y, z] = block_pos(actor_position(&actor.data)?);
                    if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) && (z0..=z1).contains(&z) {
                        result.entities.push(actor.data.clone());
                    }
                }
            }
        }
        Ok(result)
    }
    pub fn place(
        &self,
        level: &mut Level,
        origin: BlockPos,
        include_entities: bool,
    ) -> Result<Vec<ChunkPos>> {
        let mut actors = Vec::new();
        if include_entities {
            for data in &self.entities {
                let mut p = actor_position(data)?;
                for i in 0..3 {
                    p[i] += f64::from(origin[i]) - f64::from(self.origin[i]);
                    ensure!(
                        p[i] >= f64::from(i32::MIN) && p[i] <= f64::from(i32::MAX),
                        "invalid actor position"
                    );
                }
                let pos = block_pos(p);
                if !level.dimension.contains_y(pos[1]) {
                    continue;
                }
                let id = rand::random::<i64>();
                let mut data = data.clone();
                data.insert("UniqueID".into(), Value::Long(id));
                data.insert(
                    "Pos".into(),
                    Value::List(p.map(|n| Value::Float(n as f32)).to_vec()),
                );
                let cp = chunk_pos(pos);
                level.chunk(cp)?;
                actors.push((cp, Actor { id, data }));
            }
        }
        let affected = level.build_structure(origin, self)?;
        for (cp, actor) in actors {
            level.actors_mut(cp)?.push(actor);
        }
        Ok(affected)
    }
}

fn actor_position(data: &Compound) -> Result<[f64; 3]> {
    let Some(Value::List(values)) = data.get("Pos") else {
        bail!("missing actor position")
    };
    ensure!(values.len() == 3, "invalid actor position");
    let mut result = [0.; 3];
    for (v, target) in values.iter().zip(&mut result) {
        *target = match v {
            Value::Float(n) => f64::from(*n),
            Value::Double(n) => *n,
            _ => bail!("invalid actor position component"),
        };
        ensure!(target.is_finite(), "non-finite actor position");
    }
    Ok(result)
}

impl Structure for McStructure {
    fn dimensions(&self) -> BlockPos {
        self.size
    }
    fn source_origin(&self) -> Option<BlockPos> {
        Some(self.origin)
    }
    fn at(&self, local: BlockPos, _: &mut dyn FnMut(BlockPos) -> Result<u32>) -> Result<Cell> {
        self.cell(local)
    }
}
