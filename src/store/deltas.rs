use std::fs;
use std::path::Path;

use crate::error::Result;
use crate::hash::Hash;
use crate::store::chunks::atomic_write;
use crate::store::layout;

/// VCDIFF deltas live apart from full chunks. Losing one never loses data.
pub struct DeltaStore {
    volt_dir: std::path::PathBuf,
}

impl DeltaStore {
    pub fn new(volt_dir: &Path) -> Self {
        Self {
            volt_dir: volt_dir.to_path_buf(),
        }
    }

    pub fn path(&self, base: &Hash, target: &Hash) -> std::path::PathBuf {
        layout::delta_path(&self.volt_dir, base, target)
    }

    pub fn put(&self, base: &Hash, target: &Hash, delta: &[u8]) -> Result<bool> {
        atomic_write(&self.path(base, target), delta)
    }

    pub fn get(&self, base: &Hash, target: &Hash) -> Result<Vec<u8>> {
        Ok(fs::read(self.path(base, target))?)
    }

    pub fn exists(&self, base: &Hash, target: &Hash) -> bool {
        self.path(base, target).exists()
    }

    /// Drop a stale or corrupt cache entry so `put` can publish a fresh one.
    pub fn remove(&self, base: &Hash, target: &Hash) -> Result<()> {
        let path = self.path(base, target);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}
