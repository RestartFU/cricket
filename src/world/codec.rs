use super::{
    Chunk, Dimension, PalettedStorage, SubChunk,
    palette::{WIDTHS, word_count},
};
use anyhow::{Context, Result, bail, ensure};
use rustytunnel::nbt::{Compound, Encoding, Tag, Value};
use serde::{Deserialize, Serialize};
use std::io::Read;

pub const SUB_CHUNK_VERSION: u8 = 9;
pub const CURRENT_BLOCK_VERSION: i32 = 18_168_865;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerializedChunk {
    pub sub_chunks: Vec<Vec<u8>>,
    pub biomes: Vec<u8>,
}

impl SerializedChunk {
    pub fn network_payload(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(
            self.sub_chunks.iter().map(Vec::len).sum::<usize>() + self.biomes.len() + 1,
        );
        for sub in &self.sub_chunks {
            bytes.extend_from_slice(sub);
        }
        bytes.extend_from_slice(&self.biomes);
        bytes.push(0);
        bytes
    }
}

fn write_id(buf: &mut Vec<u8>, id: u32, network: bool) {
    if !network {
        buf.extend_from_slice(&id.to_le_bytes());
        return;
    }
    let mut n = (id << 1) ^ ((id as i32 >> 31) as u32);
    while n >= 128 {
        buf.push((n as u8) | 0x80);
        n >>= 7;
    }
    buf.push(n as u8);
}

fn byte(input: &mut &[u8]) -> Result<u8> {
    let (head, rest) = input.split_first().context("truncated chunk")?;
    *input = rest;
    Ok(*head)
}

fn read_id(input: &mut &[u8], network: bool) -> Result<u32> {
    if !network {
        let mut b = [0; 4];
        input.read_exact(&mut b)?;
        return Ok(u32::from_le_bytes(b));
    }
    let mut n = 0u32;
    for offset in (0..=28).step_by(7) {
        let b = byte(input)?;
        ensure!(offset != 28 || b <= 15, "chunk varint overflow");
        n |= u32::from(b & 127) << offset;
        if b < 128 {
            return Ok((n >> 1) ^ 0u32.wrapping_sub(n & 1));
        }
    }
    bail!("chunk varint overflow")
}

fn write_header(buf: &mut Vec<u8>, s: &PalettedStorage, network: bool) {
    buf.push((s.bits() << 1) | u8::from(network));
    for word in s.words() {
        buf.extend_from_slice(&word.to_le_bytes());
    }
    if s.bits() != 0 {
        write_id(buf, s.palette().len() as u32, network);
    }
}

fn read_storage(
    input: &mut &[u8],
    network: bool,
    mut read_entry: impl FnMut(&mut &[u8]) -> Result<u32>,
) -> Result<Option<PalettedStorage>> {
    let bits = byte(input)? >> 1;
    if bits == 127 {
        return Ok(None);
    }
    ensure!(WIDTHS.contains(&bits), "invalid chunk palette width {bits}");
    let mut words = Vec::with_capacity(word_count(bits));
    for _ in 0..word_count(bits) {
        words.push(read_id(input, false)?);
    }
    let len = if bits == 0 {
        1
    } else {
        read_id(input, network)?
    };
    ensure!(
        len > 0 && len <= 1u32 << bits,
        "invalid chunk palette length {len}"
    );
    let mut palette = Vec::with_capacity(len as usize);
    for _ in 0..len {
        palette.push(read_entry(input)?);
    }
    Ok(Some(PalettedStorage::from_parts(bits, words, palette)?))
}

impl Chunk {
    fn write_biomes(&self, network: bool) -> Vec<u8> {
        let mut buf = Vec::new();
        for (i, storage) in self.biomes.iter().enumerate() {
            if i > 0 && storage.can_reuse(&self.biomes[i - 1]) {
                buf.push(0xfe | u8::from(network));
                continue;
            }
            write_header(&mut buf, storage, network);
            for &id in storage.palette() {
                write_id(&mut buf, id, network);
            }
        }
        buf
    }
    pub fn encode_biomes(&self) -> Vec<u8> {
        self.write_biomes(true)
    }
    fn sub_header(&self, i: usize, sub: &SubChunk) -> Vec<u8> {
        vec![
            SUB_CHUNK_VERSION,
            sub.layers.len() as u8,
            ((self.dim.min_y() >> 4) + i as i32) as u8,
        ]
    }
    fn network_sub(&self, i: usize, sub: &SubChunk) -> Vec<u8> {
        let mut buf = self.sub_header(i, sub);
        for layer in &sub.layers {
            write_header(&mut buf, layer, true);
            for &id in layer.palette() {
                write_id(&mut buf, id, true);
            }
        }
        buf
    }
    pub fn encode_sub_chunk(&self, index: usize) -> Option<Vec<u8>> {
        self.sub_chunks
            .get(index)
            .map(|s| self.network_sub(index, s))
    }
    pub fn encode_network(&self) -> SerializedChunk {
        SerializedChunk {
            sub_chunks: self
                .sub_chunks
                .iter()
                .enumerate()
                .map(|(i, s)| self.network_sub(i, s))
                .collect(),
            biomes: self.encode_biomes(),
        }
    }
    pub fn encode_disk(
        &self,
        mut state: impl FnMut(u32) -> Result<Compound>,
    ) -> Result<SerializedChunk> {
        let mut sub_chunks = Vec::with_capacity(self.sub_chunks.len());
        for (i, sub) in self.sub_chunks.iter().enumerate() {
            let mut buf = self.sub_header(i, sub);
            for layer in &sub.layers {
                write_header(&mut buf, layer, false);
                for &id in layer.palette() {
                    let mut entry = state(id)?;
                    entry.insert("version".into(), Value::Int(CURRENT_BLOCK_VERSION));
                    Tag::new(Value::Compound(entry)).write(&mut buf, Encoding::LittleEndian)?;
                }
            }
            sub_chunks.push(buf);
        }
        Ok(SerializedChunk {
            sub_chunks,
            biomes: self.write_biomes(false),
        })
    }
    fn read_biomes(&mut self, input: &mut &[u8], network: bool) -> Result<()> {
        if input.is_empty() && !network {
            return Ok(());
        }
        for i in 0..self.biomes.len() {
            self.biomes[i] = match read_storage(input, network, |s| read_id(s, network))? {
                Some(storage) => storage,
                None if i > 0 => self.biomes[i - 1].clone(),
                None => bail!("first biome section cannot reuse a previous palette"),
            };
        }
        Ok(())
    }
    fn read_sub(
        &mut self,
        input: &mut &[u8],
        fallback: usize,
        network: bool,
        mut read_entry: impl FnMut(&mut &[u8]) -> Result<u32>,
    ) -> Result<()> {
        let version = byte(input)?;
        let count = match version {
            1 => 1,
            8 | 9 => byte(input)?,
            _ => bail!("unknown sub-chunk version {version}"),
        };
        let index = if version == 9 {
            let y = i32::from(byte(input)? as i8) * 16;
            self.sub_index(y).context("sub-chunk index out of range")?
        } else {
            fallback
        };
        let sub = self
            .sub_chunks
            .get_mut(index)
            .context("too many sub-chunks")?;
        sub.layers.clear();
        for _ in 0..count {
            let storage = read_storage(input, network, &mut read_entry)?
                .context("block layer cannot reuse another palette")?;
            sub.layers.push(storage);
        }
        Ok(())
    }
    pub fn decode_network(dim: Dimension, air: u32, data: &SerializedChunk) -> Result<Self> {
        let mut chunk = Self::new(dim, air);
        ensure!(
            data.sub_chunks.len() <= chunk.sub_chunks.len(),
            "too many sub-chunks"
        );
        for (i, sub) in data.sub_chunks.iter().enumerate() {
            let mut input = sub.as_slice();
            chunk.read_sub(&mut input, i, true, |s| read_id(s, true))?;
            ensure!(input.is_empty(), "trailing sub-chunk data");
        }
        chunk.read_biomes(&mut data.biomes.as_slice(), true)?;
        Ok(chunk)
    }
    pub fn decode_network_payload(
        dim: Dimension,
        air: u32,
        input: &mut &[u8],
        count: usize,
    ) -> Result<Self> {
        let mut chunk = Self::new(dim, air);
        ensure!(count <= chunk.sub_chunks.len(), "too many sub-chunks");
        for i in 0..count {
            chunk.read_sub(input, i, true, |s| read_id(s, true))?;
        }
        chunk.read_biomes(input, true)?;
        Ok(chunk)
    }
    pub fn decode_disk(
        dim: Dimension,
        air: u32,
        data: &SerializedChunk,
        mut runtime_id: impl FnMut(Compound) -> Result<u32>,
    ) -> Result<Self> {
        let mut chunk = Self::new(dim, air);
        chunk.read_biomes(&mut data.biomes.as_slice(), false)?;
        ensure!(
            data.sub_chunks.len() <= chunk.sub_chunks.len(),
            "too many sub-chunks"
        );
        let mut legacy = false;
        for (i, sub) in data.sub_chunks.iter().enumerate() {
            if sub.is_empty() {
                continue;
            }
            let mut input = sub.as_slice();
            chunk.read_sub(&mut input, i, false, |s| {
                let Value::Compound(state) = Tag::read(s, Encoding::LittleEndian)?.value else {
                    bail!("expected a block state compound")
                };
                if !matches!(state.get("version"),Some(Value::Int(v)) if *v>=CURRENT_BLOCK_VERSION)
                    || !state.contains_key("states")
                {
                    legacy = true;
                }
                runtime_id(state)
            })?;
            ensure!(input.is_empty(), "trailing sub-chunk data");
        }
        chunk.legacy_states = legacy;
        Ok(chunk)
    }
}
