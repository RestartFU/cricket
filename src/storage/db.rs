use anyhow::{Result, anyhow};
use flate2::{
    Compression,
    read::{DeflateDecoder, ZlibDecoder},
    write::{DeflateEncoder, ZlibEncoder},
};
use rusty_leveldb::{Compressor, CompressorList, DB, Options};
use std::{
    io::{Read, Write},
    path::Path,
    rc::Rc,
    sync::{Mutex, MutexGuard},
};

struct Deflate {
    zlib: bool,
}

impl Compressor for Deflate {
    fn encode(&self, block: Vec<u8>) -> rusty_leveldb::Result<Vec<u8>> {
        let mut data = Vec::new();
        if self.zlib {
            let mut writer = ZlibEncoder::new(&mut data, Compression::fast());
            writer.write_all(&block)?;
            writer.finish()?;
        } else {
            let mut writer = DeflateEncoder::new(&mut data, Compression::fast());
            writer.write_all(&block)?;
            writer.finish()?;
        }
        Ok(data)
    }
    fn decode(&self, block: Vec<u8>) -> rusty_leveldb::Result<Vec<u8>> {
        let mut data = Vec::new();
        if self.zlib {
            ZlibDecoder::new(block.as_slice()).read_to_end(&mut data)?;
        } else {
            DeflateDecoder::new(block.as_slice()).read_to_end(&mut data)?;
        }
        Ok(data)
    }
}

#[derive(Default)]
pub struct WriteBatch(rusty_leveldb::WriteBatch);

impl WriteBatch {
    pub fn put(&mut self, key: Vec<u8>, value: Vec<u8>) {
        self.0.put(&key, &value);
    }
    pub fn delete(&mut self, key: Vec<u8>) {
        self.0.delete(&key);
    }
}

pub struct Db(Mutex<DB>);

impl Db {
    pub(super) fn open(path: impl AsRef<Path>, compressor: u8) -> Result<Self> {
        let mut list = CompressorList::default();
        list.set_with_id(2, Deflate { zlib: true });
        list.set_with_id(4, Deflate { zlib: false });
        let options = Options {
            compressor,
            compressor_list: Rc::new(list),
            paranoid_checks: true,
            ..Default::default()
        };
        Ok(Self(Mutex::new(DB::open(path, options)?)))
    }
    fn lock(&self) -> Result<MutexGuard<'_, DB>> {
        self.0.lock().map_err(|_| anyhow!("LevelDB mutex poisoned"))
    }
    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut db = self.lock()?;
        let snapshot = db.get_snapshot();
        Ok(db.get_at(&snapshot, key)?.map(|v| v.to_vec()))
    }
    pub fn put(&self, key: Vec<u8>, value: Vec<u8>) -> Result<()> {
        self.lock()?.put(&key, &value)?;
        Ok(())
    }
    pub fn delete(&self, key: Vec<u8>) -> Result<()> {
        self.lock()?.delete(&key)?;
        Ok(())
    }
    pub fn write(&self, batch: WriteBatch) -> Result<()> {
        self.lock()?.write(batch.0, false)?;
        Ok(())
    }
    pub fn flush(&self) -> Result<()> {
        self.lock()?.flush()?;
        Ok(())
    }
}
