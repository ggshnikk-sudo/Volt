use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::i18n::Locale;

pub const FORMAT_VERSION: u32 = 1;
pub const CONFIG_FILE: &str = "config.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub format_version: u32,
    /// Output language: `en` or `ru`. Overridden by VOLT_LOCALE when set.
    pub locale: Locale,
    pub chunking: ChunkingConfig,
    pub compression: CompressionConfig,
    pub metadata: MetadataPolicy,
    pub storage: StorageConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChunkingConfig {
    /// FastCDC v2020 implementation. Changing this changes chunk boundaries.
    pub algorithm: String,
    pub min_size: u32,
    pub avg_size: u32,
    pub max_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressionConfig {
    pub codec: String,
    pub level: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataPolicy {
    pub track_uid_gid: bool,
    pub track_mtime: bool,
    pub track_xattrs: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageConfig {
    /// Maximum number of compressed frames in one pack file written by `volt gc`.
    pub pack_chunks: usize,
    /// Create VCDIFF caches during `volt add`.
    pub deltas_enabled: bool,
    /// Do not bother encoding files smaller than this.
    pub delta_min_bytes: u64,
    /// Upper bound for in-memory VCDIFF encoding and base loading.
    pub delta_max_bytes: u64,
    /// Minimal chunk-hash containment for a candidate base.
    pub delta_min_similarity: f64,
    /// Minimal size reduction required before a delta is kept.
    pub delta_min_saving: f64,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            pack_chunks: 1024,
            deltas_enabled: true,
            delta_min_bytes: 4 * 1024,
            delta_max_bytes: 64 * 1024 * 1024,
            delta_min_similarity: 0.5,
            delta_min_saving: 0.1,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            locale: Locale::from_env().unwrap_or_default(),
            chunking: ChunkingConfig {
                algorithm: "fastcdc-v2020".to_string(),
                min_size: 256 * 1024,
                avg_size: 1024 * 1024,
                max_size: 4 * 1024 * 1024,
            },
            compression: CompressionConfig {
                codec: "zstd".to_string(),
                level: 3,
            },
            metadata: MetadataPolicy {
                track_uid_gid: true,
                track_mtime: true,
                track_xattrs: true,
            },
            storage: StorageConfig::default(),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))
    }

    fn validate(&self) -> Result<()> {
        if self.format_version != FORMAT_VERSION {
            return Err(Error::Config(format!(
                "unsupported format_version {} (expected {FORMAT_VERSION})",
                self.format_version
            )));
        }
        if self.chunking.algorithm != "fastcdc-v2020" {
            return Err(Error::Config(format!(
                "unknown chunking algorithm {:?}",
                self.chunking.algorithm
            )));
        }
        let min = self.chunking.min_size;
        let avg = self.chunking.avg_size;
        let max = self.chunking.max_size;
        if min == 0 || min > avg || avg > max {
            return Err(Error::Config(format!(
                "chunk sizes must satisfy 0 < min <= avg <= max, got {min}/{avg}/{max}"
            )));
        }
        if self.compression.codec != "zstd" {
            return Err(Error::Config(format!(
                "unknown compression codec {:?}",
                self.compression.codec
            )));
        }
        if !(0..=22).contains(&self.compression.level) {
            return Err(Error::Config(format!(
                "zstd level must be in 0..=22, got {}",
                self.compression.level
            )));
        }
        if self.storage.pack_chunks == 0 {
            return Err(Error::Config("storage.pack_chunks must be > 0".to_string()));
        }
        let storage = &self.storage;
        if storage.delta_min_bytes > storage.delta_max_bytes {
            return Err(Error::Config(
                "storage.delta_min_bytes must be <= delta_max_bytes".to_string(),
            ));
        }
        if storage.delta_max_bytes > i64::MAX as u64 {
            return Err(Error::Config(
                "storage.delta_max_bytes is too large".to_string(),
            ));
        }
        if !(0.0..=1.0).contains(&storage.delta_min_similarity)
            || storage.delta_min_similarity == 0.0
        {
            return Err(Error::Config(
                "storage.delta_min_similarity must be in (0..=1]".to_string(),
            ));
        }
        if !(0.0..=1.0).contains(&storage.delta_min_saving) || storage.delta_min_saving == 0.0 {
            return Err(Error::Config(
                "storage.delta_min_saving must be in (0..=1]".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid_and_roundtrips() {
        let config = Config::default();
        let text = config.to_toml().unwrap();
        assert_eq!(Config::parse(&text).unwrap().chunking.avg_size, 1024 * 1024);
    }

    #[test]
    fn rejects_bad_chunk_sizes() {
        let mut config = Config::default();
        config.chunking.min_size = 9 * 1024 * 1024;
        assert!(Config::parse(&config.to_toml().unwrap()).is_err());
    }

    #[test]
    fn rejects_bad_delta_policy() {
        let mut config = Config::default();
        config.storage.delta_min_similarity = 1.5;
        assert!(Config::parse(&config.to_toml().unwrap()).is_err());

        let mut config = Config::default();
        config.storage.delta_min_bytes = 1024;
        config.storage.delta_max_bytes = 512;
        assert!(Config::parse(&config.to_toml().unwrap()).is_err());
    }

    #[test]
    fn storage_config_accepts_partial_tables() {
        let config = Config::parse("[storage]\npack_chunks = 8\n").unwrap();
        assert_eq!(config.storage.pack_chunks, 8);
        assert!(config.storage.deltas_enabled);
    }
}
