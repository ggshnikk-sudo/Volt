//! Pack layer: concatenate zstd frames into one file, keep offsets in SQL.
//! A pack is an index optimization only — compressed frames are unchanged and BLAKE3-checked.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::hash::{pack_id, to_hex, Hash};
use crate::meta::db::{self, Db, PackLocation};
use crate::store::chunks::{atomic_write, ChunkStore};
use crate::store::layout;

#[derive(Debug, Default, Clone, Copy)]
pub struct PackReport {
    pub packs: usize,
    pub chunks: usize,
    pub bytes: u64,
    pub loose_removed: usize,
}

#[derive(Debug, Clone)]
pub struct PackStore {
    volt_dir: PathBuf,
}

impl PackStore {
    pub fn new(volt_dir: &Path) -> Self {
        Self {
            volt_dir: volt_dir.to_path_buf(),
        }
    }

    pub fn path(&self, id: &Hash) -> PathBuf {
        let hex = to_hex(id);
        self.volt_dir
            .join(layout::OBJECTS_DIR)
            .join("packs")
            .join(&hex[0..2])
            .join(format!("{hex}.pack"))
    }

    /// Read exactly one compressed frame, without loading the whole pack.
    pub fn read(&self, location: &PackLocation) -> Result<Vec<u8>> {
        let mut file = fs::File::open(self.path(&location.pack_id))?;
        file.seek(SeekFrom::Start(location.offset))?;
        let mut bytes = vec![0u8; location.length as usize];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

/// Pack every loose chunk in batches. Safe to interrupt: loose files are removed
/// only after the SQL transaction commits.
pub fn pack_loose(
    db: &mut Db,
    chunks: &ChunkStore,
    packs: &PackStore,
    max_chunks: usize,
) -> Result<PackReport> {
    let mut report = PackReport::default();

    loop {
        let hashes = db.loose_chunk_hashes(max_chunks as u64)?;
        if hashes.is_empty() {
            break;
        }

        let mut buffer = Vec::new();
        let mut entries = Vec::with_capacity(hashes.len());
        for hash in &hashes {
            let frame = chunks.get_compressed(hash)?;
            let offset = buffer.len() as u64;
            let length = frame.len() as u64;
            buffer.extend_from_slice(&frame);
            entries.push((*hash, offset, length));
        }

        let id = pack_id(&hashes);
        let path = packs.path(&id);
        if !path.exists() {
            atomic_write(&path, &buffer)?;
        }
        let path_text = path.to_string_lossy().into_owned();

        db.transaction(|conn| {
            db::insert_pack(conn, &id, &path_text, entries.len(), buffer.len() as u64)?;
            for (hash, offset, length) in &entries {
                db::link_pack_chunk(conn, hash, &id, *offset, *length)?;
            }
            Ok(())
        })?;

        let mut removed = 0;
        for hash in &hashes {
            let loose = chunks.path(hash);
            if loose.exists() {
                fs::remove_file(loose)?;
                removed += 1;
            }
        }

        report.packs += 1;
        report.chunks += entries.len();
        report.bytes += buffer.len() as u64;
        report.loose_removed += removed;
    }

    Ok(report)
}
