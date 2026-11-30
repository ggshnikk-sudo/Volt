use std::path::{Path, PathBuf};

use crate::hash::{to_hex, Hash};

pub const VOLT_DIR: &str = ".volt";
pub const OBJECTS_DIR: &str = "objects";
pub const CHUNKS_DIR: &str = "chunks";
pub const DELTAS_DIR: &str = "deltas";
pub const TMP_DIR: &str = "tmp";

/// Two-level fanout keeps directories small even with millions of objects.
fn fanout(hash: &Hash) -> (String, String) {
    let hex = to_hex(hash);
    (hex[0..2].to_string(), hex[2..4].to_string())
}

pub fn chunk_path(volt_dir: &Path, hash: &Hash) -> PathBuf {
    let (a, b) = fanout(hash);
    volt_dir
        .join(OBJECTS_DIR)
        .join(CHUNKS_DIR)
        .join(a)
        .join(b)
        .join(format!("{}.zst", to_hex(hash)))
}

pub fn delta_path(volt_dir: &Path, base: &Hash, target: &Hash) -> PathBuf {
    let (a, b) = fanout(base);
    volt_dir
        .join(OBJECTS_DIR)
        .join(DELTAS_DIR)
        .join(a)
        .join(b)
        .join(format!("{}-{}.vcdiff", to_hex(base), to_hex(target)))
}

pub fn tmp_dir(volt_dir: &Path) -> PathBuf {
    volt_dir.join(TMP_DIR)
}
