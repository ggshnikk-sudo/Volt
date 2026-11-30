use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::hash::{chunk_hash, Hash};
use crate::store::layout;

/// Compressed, content-addressed chunk store. Files are never overwritten.
#[derive(Debug, Clone)]
pub struct ChunkStore {
    volt_dir: PathBuf,
    level: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkStatus {
    Ok,
    Missing,
    Corrupt,
}

impl ChunkStore {
    pub fn new(volt_dir: &Path, level: i32) -> Self {
        Self {
            volt_dir: volt_dir.to_path_buf(),
            level,
        }
    }

    pub fn path(&self, hash: &Hash) -> PathBuf {
        layout::chunk_path(&self.volt_dir, hash)
    }

    /// Returns `true` when an object file was written (new or repaired).
    /// A corrupt loose object is replaced instead of being silently reused.
    pub fn put(&self, hash: &Hash, data: &[u8]) -> Result<bool> {
        let path = self.path(hash);
        if path.exists() && self.verify(hash)? == ChunkStatus::Ok {
            return Ok(false);
        }
        let encoded = zstd::stream::encode_all(data, self.level)?;
        if path.exists() {
            atomic_write_replace(&path, &encoded)?;
            return Ok(true);
        }
        atomic_write(&path, &encoded)
    }

    /// Raw zstd frame bytes, used when packing loose chunks.
    pub fn get_compressed(&self, hash: &Hash) -> Result<Vec<u8>> {
        Ok(fs::read(self.path(hash))?)
    }

    pub fn get(&self, hash: &Hash) -> Result<Vec<u8>> {
        let encoded = self.get_compressed(hash)?;
        Ok(zstd::stream::decode_all(&encoded[..])?)
    }

    pub fn verify(&self, hash: &Hash) -> Result<ChunkStatus> {
        if !self.path(hash).exists() {
            return Ok(ChunkStatus::Missing);
        }
        match self.get(hash) {
            Ok(data) if chunk_hash(&data) == *hash => Ok(ChunkStatus::Ok),
            Ok(_) => Ok(ChunkStatus::Corrupt),
            Err(Error::Io(error)) if error.kind() == ErrorKind::NotFound => {
                Ok(ChunkStatus::Missing)
            }
            // zstd reports a malformed frame as an I/O error with no reliable
            // kind; for a content-addressed object that always means corruption.
            Err(Error::Io(_)) => Ok(ChunkStatus::Corrupt),
            Err(error) => Err(error),
        }
    }
}

/// Write to a temp file in the same directory, then atomically publish it.
pub(crate) fn atomic_write(path: &Path, data: &[u8]) -> Result<bool> {
    let parent = path.parent().ok_or_else(|| {
        Error::Io(std::io::Error::new(
            ErrorKind::InvalidInput,
            "object path has no parent",
        ))
    })?;
    fs::create_dir_all(parent)?;

    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(data)?;
    temp.as_file_mut().sync_all()?;

    match temp.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(Error::Io(error.error)),
    }
}

/// Replace an existing object atomically. Used only to heal bad content;
/// healthy objects are never rewritten.
pub(crate) fn atomic_write_replace(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        Error::Io(std::io::Error::new(
            ErrorKind::InvalidInput,
            "object path has no parent",
        ))
    })?;
    fs::create_dir_all(parent)?;

    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(data)?;
    temp.as_file_mut().sync_all()?;
    temp.persist(path).map_err(|error| Error::Io(error.error))?;
    Ok(())
}
