use anyhow::{Context, Result, bail};
use cricket::{
    block::{Blocks, BreakContext, Tool},
    entity::Experience,
    registry::Registry,
    world::{Chunk, Dimension},
};
use std::io::Write;
struct Hash(u64);
impl Write for Hash {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(1099511628211);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn main() -> Result<()> {
    let arg = std::env::args().nth(1).context("case required")?;
    let mut args = arg.split(':');
    let case = args.next().context("kind")?;
    let mut number = || -> Result<i32> { Ok(args.next().context("number")?.parse()?) };
    let mut hash = Hash(14695981039346656037);
    if case == "xp" {
        let k = number()?;
        for n in k..k + 1000 {
            let (level, progress) = Experience::default().add(n.into());
            writeln!(hash, "{level}:{progress:.8}")?;
        }
    } else {
        let reg = Registry::vanilla()?;
        match case {
            "palette" => {
                for (id, state) in reg.states().iter().enumerate() {
                    writeln!(
                        hash,
                        "{}:{}:{}",
                        id,
                        state.name,
                        reg.network_hash(id as u32).context("hash")?
                    )?;
                }
            }
            "chunk" => {
                let dim = match number()? {
                    0 => Dimension::Overworld,
                    1 => Dimension::Nether,
                    2 => Dimension::End,
                    _ => bail!("dimension"),
                };
                let mut c = Chunk::new(dim, reg.air());
                for i in 0..number()? {
                    c.set_block(
                        [(i >> 8) & 15, dim.min_y() + (i & 15), (i >> 4) & 15],
                        0,
                        i as u32 + 1,
                    );
                }
                c.set_biome([0, dim.min_y(), 0], 1);
                let data = c.encode_network();
                for s in data.sub_chunks {
                    hash.write_all(&s)?;
                }
                hash.write_all(&data.biomes)?;
            }
            "creative" => {
                let cat = cricket::item::Catalog::load(&reg)?;
                for i in &cat.creative.items {
                    let name = reg
                        .item_name(i.item.item_type.network_id)
                        .context("unknown item")?;
                    let group = &cat.creative.groups[i.group_index as usize].name;
                    writeln!(
                        hash,
                        "{}:{}:{}",
                        name, i.item.item_type.metadata_value as i16, group
                    )?;
                }
            }
            "mining" | "tool" => {
                let blocks = Blocks::vanilla(&reg)?;
                let (n, tool) = if case == "tool" {
                    (0, Tool::named(arg.split_once(':').context("tool")?.1))
                } else {
                    (number()? as u8, Tool::default())
                };
                let context = BreakContext {
                    haste: n & 3,
                    fatigue: (n >> 2) & 3,
                    airborne: n & 16 != 0,
                    underwater: n & 32 != 0,
                    ..Default::default()
                };
                for (id, state) in reg.states().iter().enumerate() {
                    let duration = blocks
                        .get(id as u32)
                        .context("missing block")?
                        .break_duration(&state.name, tool, context);
                    hash.write_all(&(duration.as_nanos() as i64).to_le_bytes())?;
                }
            }
            _ => bail!("unknown case"),
        }
    }
    println!("{:016x}", hash.0);
    Ok(())
}
