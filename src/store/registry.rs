//! Local/user registry of verified bundle chains.
//!
//! The registry is a small TOML file, never a source of secrets. It stores
//! local paths or HTTP(S) URLs together with the BLAKE3 manifest of the final
//! bundle and of every base link. Before a source is registered it is pulled
//! (if remote) and verified as a complete chain. Picking an entry re-checks
//! availability of all links and sorts by freshness.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::error::{Error, Result};
use crate::hash::to_hex;
use crate::repo::Repo;
use crate::store::bundle::PreparedChain;
use crate::store::encrypted;
use crate::store::transfer;

const FILE_NAME: &str = "bundles.toml";
const VERSION: u32 = 1;

fn bad(message: impl Into<String>) -> Error {
    Error::Registry(message.into())
}

pub fn is_url(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Registry inside the current repository, or user-level when outside one.
pub fn default_path() -> Result<PathBuf> {
    match Repo::discover(Path::new(".")) {
        Ok(repo) => Ok(repo.volt_dir.join(FILE_NAME)),
        Err(Error::NotARepo(_)) => user_path(),
        Err(error) => Err(error),
    }
}

/// The fallback used when no repository is present.
pub fn user_path() -> Result<PathBuf> {
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .ok_or_else(|| bad("cannot locate the home directory; set USERPROFILE or HOME"))?;
    Ok(PathBuf::from(home).join(".volt").join(FILE_NAME))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryLink {
    /// A local file path or an HTTP(S) URL.
    pub source: String,
    /// BLAKE3 manifest of this link's plaintext bundle.
    pub manifest: String,
    /// Immediate base manifest for v2 links; `None` for full/root bundles.
    pub base: Option<String>,
    /// Size of the stored source file in bytes.
    pub bytes: u64,
    /// Whether the stored source is a `VOLTENC\0` container.
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub name: String,
    /// Unix seconds when the entry was added.
    pub created_at: u64,
    /// Full chain in root → incremental order.
    pub links: Vec<RegistryLink>,
}

impl RegistryEntry {
    /// Manifest of the final bundle in the chain.
    pub fn manifest(&self) -> Option<&str> {
        self.links.last().map(|link| link.manifest.as_str())
    }

    pub fn links(&self) -> usize {
        self.links.len()
    }

    pub fn total_bytes(&self) -> u64 {
        self.links.iter().map(|link| link.bytes).sum()
    }
}

#[derive(Debug, Clone)]
pub struct ListedEntry {
    pub entry: RegistryEntry,
    pub available: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
struct RegistryFile {
    version: u32,
    entries: Vec<RegistryEntry>,
}

impl Default for RegistryFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            entries: Vec::new(),
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn read(path: &Path) -> Result<RegistryFile> {
    if !path.exists() {
        return Ok(RegistryFile::default());
    }
    let text = fs::read_to_string(path)?;
    let registry: RegistryFile = toml::from_str(&text)?;
    if registry.version != VERSION {
        return Err(bad(format!(
            "unsupported registry version {}",
            registry.version
        )));
    }
    Ok(registry)
}

fn write(path: &Path, registry: &RegistryFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = toml::to_string_pretty(registry)
        .map_err(|error| bad(format!("cannot encode registry: {error}")))?;
    fs::write(path, text)?;
    Ok(())
}

/// Sources resolved to local files. Remote sources live inside `_dir`, which
/// must stay alive until verification/import finishes.
pub struct Materialized {
    sources: Vec<String>,
    originals: Vec<PathBuf>,
    /// Local paths ready for verification/import.
    pub paths: Vec<PathBuf>,
    _dir: Option<TempDir>,
}

fn local_path(source: &str) -> Result<PathBuf> {
    let path = PathBuf::from(source);
    if !path.is_file() {
        return Err(bad(format!(
            "bundle file {} does not exist",
            path.display()
        )));
    }
    fs::canonicalize(&path).map_err(Error::Io)
}

fn materialize(sources: &[String], token: Option<&str>) -> Result<Materialized> {
    if sources.is_empty() {
        return Err(bad("registry entry needs at least one bundle source"));
    }
    let directory = if sources.iter().any(|source| is_url(source)) {
        Some(tempfile::tempdir()?)
    } else {
        None
    };
    let mut originals = Vec::with_capacity(sources.len());
    let mut paths = Vec::with_capacity(sources.len());
    for (index, source) in sources.iter().enumerate() {
        if is_url(source) {
            let directory = directory
                .as_ref()
                .ok_or_else(|| bad("missing staging directory for URL source"))?;
            let staged = directory.path().join(format!("link-{index}.volt"));
            transfer::pull(source, &staged, token)?;
            originals.push(staged.clone());
            paths.push(staged);
        } else {
            let path = local_path(source)?;
            originals.push(path.clone());
            paths.push(path);
        }
    }
    Ok(Materialized {
        sources: sources.to_vec(),
        originals,
        paths,
        _dir: directory,
    })
}

/// Verify the given chain and add it to the registry. `sources` must be in
/// root → incremental order, exactly like `bundle verify --base`.
pub fn add(
    path: &Path,
    name: Option<String>,
    sources: &[String],
    token: Option<&str>,
    passphrase: Option<&str>,
) -> Result<RegistryEntry> {
    let materialized = materialize(sources, token)?;
    let prepared = PreparedChain::prepare(&materialized.paths, passphrase)?;
    if prepared.indexes.len() != materialized.paths.len() {
        return Err(bad("verified chain length does not match registry sources"));
    }

    let mut links = Vec::with_capacity(prepared.indexes.len());
    for ((source, original), index) in materialized
        .sources
        .iter()
        .zip(&materialized.originals)
        .zip(&prepared.indexes)
    {
        let bytes = fs::metadata(original)?.len();
        links.push(RegistryLink {
            source: source.clone(),
            manifest: to_hex(&index.manifest),
            base: index.base.map(|hash| to_hex(&hash)),
            bytes,
            encrypted: encrypted::is_encrypted(original).unwrap_or(false),
        });
    }

    let manifest = links
        .last()
        .ok_or_else(|| bad("empty registry chain"))?
        .manifest
        .clone();
    let name = match name {
        Some(name) if name.trim().is_empty() => return Err(bad("registry name must not be empty")),
        Some(name) => name,
        None => format!("bundle-{}", &manifest[..8.min(manifest.len())]),
    };
    let entry = RegistryEntry {
        name,
        created_at: now(),
        links,
    };

    let mut registry = read(path)?;
    registry.entries.retain(|item| item.name != entry.name);
    registry.entries.push(entry.clone());
    write(path, &registry)?;
    Ok(entry)
}

fn link_available(link: &RegistryLink, token: Option<&str>) -> bool {
    if is_url(&link.source) {
        transfer::available(&link.source, token)
    } else {
        Path::new(&link.source).is_file()
    }
}

fn entry_available(entry: &RegistryEntry, token: Option<&str>) -> bool {
    !entry.links.is_empty() && entry.links.iter().all(|link| link_available(link, token))
}

/// List entries with a cheap availability check.
pub fn list(path: &Path, token: Option<&str>) -> Result<Vec<ListedEntry>> {
    let registry = read(path)?;
    Ok(registry
        .entries
        .into_iter()
        .map(|entry| {
            let available = entry_available(&entry, token);
            ListedEntry { entry, available }
        })
        .collect())
}

/// Pick the freshest available entry. When `manifest` is set, only entries
/// ending in exactly that plaintext manifest are considered.
pub fn pick(
    path: &Path,
    manifest: Option<&str>,
    token: Option<&str>,
) -> Result<Option<RegistryEntry>> {
    let registry = read(path)?;
    let wanted = manifest.map(|value| value.to_ascii_lowercase());
    let mut candidates = registry
        .entries
        .into_iter()
        .filter(|entry| {
            wanted
                .as_ref()
                .is_none_or(|value| entry.manifest() == Some(value.as_str()))
        })
        .filter(|entry| entry_available(entry, token))
        .collect::<Vec<_>>();
    candidates.sort_by_key(|entry| {
        (
            std::cmp::Reverse(entry.created_at),
            entry.links.iter().any(|link| is_url(&link.source)),
        )
    });
    Ok(candidates.into_iter().next())
}

/// Download remote links of an entry so the chain can be verified/imported.
pub fn materialize_entry(entry: &RegistryEntry, token: Option<&str>) -> Result<Materialized> {
    let sources = entry
        .links
        .iter()
        .map(|link| link.source.clone())
        .collect::<Vec<_>>();
    materialize(&sources, token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(source: &str, manifest: &str, created: u64) -> RegistryEntry {
        RegistryEntry {
            name: format!("entry-{created}"),
            created_at: created,
            links: vec![RegistryLink {
                source: source.to_string(),
                manifest: manifest.to_string(),
                base: None,
                bytes: 10,
                encrypted: false,
            }],
        }
    }

    #[test]
    fn roundtrip_preserves_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bundles.toml");
        let entry = link("C:/backup/full.volt", &"ab".repeat(32), 42);
        let mut registry = RegistryFile::default();
        registry.entries.push(entry.clone());
        write(&path, &registry).unwrap();
        let loaded = read(&path).unwrap();
        assert_eq!(loaded.version, VERSION);
        assert_eq!(loaded.entries[0].name, entry.name);
        assert_eq!(
            loaded.entries[0].manifest(),
            Some(entry.manifest().unwrap())
        );
    }

    #[test]
    fn pick_prefers_available_then_newest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bundles.toml");
        let old_file = dir.path().join("old.volt");
        let new_file = dir.path().join("new.volt");
        fs::write(&old_file, b"old").unwrap();
        fs::write(&new_file, b"new").unwrap();
        let manifest = "cd".repeat(32);
        let missing = link("C:/definitely/missing.volt", &manifest, 100);
        let old = link(old_file.to_string_lossy().as_ref(), &manifest, 10);
        let new = link(new_file.to_string_lossy().as_ref(), &manifest, 20);
        let mut registry = RegistryFile::default();
        registry.entries.extend([missing, old, new]);
        write(&path, &registry).unwrap();

        let picked = pick(&path, Some(&manifest), None).unwrap().unwrap();
        assert_eq!(picked.name, "entry-20");
        assert!(pick(&path, Some(&"ef".repeat(32)), None).unwrap().is_none());
    }
}
