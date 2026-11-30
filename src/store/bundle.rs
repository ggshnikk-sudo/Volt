//! Streaming transfer format for a whole Volt repository.
//!
//! Layout (all integers big-endian):
//!   magic       8 bytes  "VOLTBUN\0"
//!   version     u32 (1 or 2)
//!   [v2 only]   base_manifest 32 bytes (all zero for a full bundle)
//!   entry       repeated: kind u8, path_len u16, path bytes, data_len u64,
//!               data bytes, entry_hash 32 bytes (BLAKE3 of header + data)
//!   finish      marker byte 0x00
//!   manifest    32-byte BLAKE3 of every byte before it
//!
//! `BundleEntryMeta::digest` is the BLAKE3 of raw payload bytes; the on-disk
//! entry hash additionally covers the entry header for tamper detection.
//!
//! v2 records the manifest of its immediate base bundle. An incremental v2
//! bundle omits object entries already present in any bundle of its base
//! chain; metadata (SQL/config/HEAD/refs) is always written in full.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};

use blake3::Hasher;
use tempfile::TempDir;

use crate::error::{Error, Result};
use crate::hash::to_hex;
use crate::store::encrypted;

const MAGIC: &[u8; 8] = b"VOLTBUN\0";
const VERSION_V1: u32 = 1;
const VERSION_V2: u32 = 2;
const FINISH: u8 = 0;
const BUFFER: usize = 64 * 1024;
const NO_BASE: [u8; 32] = [0; 32];

const KIND_CONFIG: u8 = 1;
const KIND_HEAD: u8 = 2;
const KIND_REF: u8 = 3;
const KIND_DATABASE: u8 = 4;
const KIND_CHUNK: u8 = 5;
const KIND_PACK: u8 = 6;
const KIND_DELTA: u8 = 7;

type EntryKey = (BundleEntryKind, String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BundleEntryKind {
    Config,
    Head,
    Ref,
    Database,
    Chunk,
    Pack,
    Delta,
}

impl BundleEntryKind {
    fn from_byte(value: u8) -> Result<Self> {
        match value {
            KIND_CONFIG => Ok(Self::Config),
            KIND_HEAD => Ok(Self::Head),
            KIND_REF => Ok(Self::Ref),
            KIND_DATABASE => Ok(Self::Database),
            KIND_CHUNK => Ok(Self::Chunk),
            KIND_PACK => Ok(Self::Pack),
            KIND_DELTA => Ok(Self::Delta),
            other => Err(bad(format!("unknown entry kind {other}"))),
        }
    }

    fn as_byte(self) -> u8 {
        match self {
            Self::Config => KIND_CONFIG,
            Self::Head => KIND_HEAD,
            Self::Ref => KIND_REF,
            Self::Database => KIND_DATABASE,
            Self::Chunk => KIND_CHUNK,
            Self::Pack => KIND_PACK,
            Self::Delta => KIND_DELTA,
        }
    }

    fn expected_prefix(self) -> &'static str {
        match self {
            Self::Config => "config.toml",
            Self::Head => "HEAD",
            Self::Ref => "refs/",
            Self::Database => "meta.sqlite3",
            Self::Chunk => "objects/chunks/",
            Self::Pack => "objects/packs/",
            Self::Delta => "objects/deltas/",
        }
    }

    fn is_object(self) -> bool {
        matches!(self, Self::Chunk | Self::Pack | Self::Delta)
    }
}

#[derive(Debug, Default, Clone)]
pub struct BundleReport {
    pub entries: usize,
    pub bytes: u64,
    /// Object entries omitted because their base copy has the same BLAKE3.
    pub skipped: usize,
    /// BLAKE3 of the whole stream, available after `finish`/`verify`/`extract`.
    pub manifest: [u8; 32],
    /// Immediate base manifest for v2 bundles.
    pub base: Option<[u8; 32]>,
}

#[derive(Debug, Clone)]
pub struct BundleEntryMeta {
    pub kind: BundleEntryKind,
    pub path: String,
    pub length: u64,
    pub digest: [u8; 32],
}

#[derive(Debug, Clone)]
struct EntryHeader {
    header_bytes: Vec<u8>,
}

/// Verified index of a bundle. Used to skip unchanged objects in a chain.
#[derive(Debug, Clone)]
pub struct BundleIndex {
    pub manifest: [u8; 32],
    pub base: Option<[u8; 32]>,
    entries: HashMap<EntryKey, [u8; 32]>,
}

impl BundleIndex {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let mut reader = BundleReader::new(BufReader::new(file))?;
        let mut entries = HashMap::new();
        while let Some(meta) = reader.next_entry(|_, _, _| Ok(()))? {
            entries.insert((meta.kind, meta.path), meta.digest);
        }
        Ok(Self {
            manifest: reader.report().manifest,
            base: reader.base(),
            entries,
        })
    }

    pub fn contains(&self, kind: BundleEntryKind, path: &str, digest: &[u8; 32]) -> bool {
        self.entries.get(&(kind, path.to_string())) == Some(digest)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// A bundle path that is either the original plaintext file or a temporary
/// decrypted copy. The guard keeps that copy alive for the whole operation.
pub struct PreparedBundle {
    pub path: PathBuf,
    _decrypted: Option<TempDir>,
}

impl PreparedBundle {
    pub fn prepare(path: &Path, passphrase: Option<&str>) -> Result<Self> {
        if !encrypted::is_encrypted(path)? {
            return Ok(Self {
                path: path.to_path_buf(),
                _decrypted: None,
            });
        }
        let secret = passphrase.ok_or_else(|| {
            bad("encrypted bundle needs a passphrase (set VOLT_BUNDLE_PASSPHRASE or --passphrase-env)")
        })?;
        let directory = tempfile::tempdir()?;
        let plain = directory.path().join("bundle.volt");
        encrypted::decrypt_file(path, &plain, secret)?;
        Ok(Self {
            path: plain,
            _decrypted: Some(directory),
        })
    }
}

/// Decrypted paths plus their verified indexes for a whole bundle chain.
pub struct PreparedChain {
    pub paths: Vec<PathBuf>,
    pub indexes: Vec<BundleIndex>,
    _guards: Vec<PreparedBundle>,
}

impl PreparedChain {
    pub fn prepare(paths: &[PathBuf], passphrase: Option<&str>) -> Result<Self> {
        let mut guards = Vec::with_capacity(paths.len());
        for path in paths {
            guards.push(PreparedBundle::prepare(path, passphrase)?);
        }
        let paths = guards
            .iter()
            .map(|item| item.path.clone())
            .collect::<Vec<_>>();
        let indexes = if paths.is_empty() {
            Vec::new()
        } else {
            check_chain(&paths)?
        };
        Ok(Self {
            paths,
            indexes,
            _guards: guards,
        })
    }
}

/// Verify that `paths` form a valid root → incremental → incremental chain.
pub fn check_chain(paths: &[PathBuf]) -> Result<Vec<BundleIndex>> {
    if paths.is_empty() {
        return Err(bad("empty bundle chain"));
    }
    let mut expected: Option<[u8; 32]> = None;
    let mut indexes = Vec::with_capacity(paths.len());
    for path in paths {
        let index = BundleIndex::open(path)?;
        if index.base != expected {
            return Err(bad(format!(
                "bundle {} does not continue the chain (base {}, expected {})",
                path.display(),
                index
                    .base
                    .map(|bytes| to_hex(&bytes))
                    .unwrap_or_else(|| "none".to_string()),
                expected
                    .map(|bytes| to_hex(&bytes))
                    .unwrap_or_else(|| "a full bundle".to_string())
            )));
        }
        expected = Some(index.manifest);
        indexes.push(index);
    }
    Ok(indexes)
}

struct BundleHasher {
    inner: Hasher,
}

impl BundleHasher {
    fn new() -> Self {
        Self {
            inner: Hasher::new(),
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }

    fn digest(&self) -> [u8; 32] {
        *self.inner.finalize().as_bytes()
    }
}

pub struct BundleWriter<W: Write> {
    writer: W,
    hasher: BundleHasher,
    report: BundleReport,
}

impl<W: Write> BundleWriter<W> {
    /// Write a v1 full bundle (no base field).
    pub fn new(writer: W) -> Result<Self> {
        Self::with_header(writer, VERSION_V1, None)
    }

    /// Write a v2 bundle. `base` is the immediate base manifest; `None` means
    /// a full v2 bundle.
    pub fn new_v2(writer: W, base: Option<[u8; 32]>) -> Result<Self> {
        Self::with_header(writer, VERSION_V2, Some(base.unwrap_or(NO_BASE)))
    }

    fn with_header(mut writer: W, version: u32, base: Option<[u8; 32]>) -> Result<Self> {
        let mut header = Vec::with_capacity(8 + 4 + 32);
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&version.to_be_bytes());
        let stored_base = if version == VERSION_V2 {
            let bytes = base.unwrap_or(NO_BASE);
            header.extend_from_slice(&bytes);
            Some(bytes)
        } else {
            None
        };
        writer.write_all(&header)?;
        let mut hasher = BundleHasher::new();
        hasher.feed(&header);
        Ok(Self {
            writer,
            hasher,
            report: BundleReport {
                base: stored_base.filter(|bytes| *bytes != NO_BASE),
                ..BundleReport::default()
            },
        })
    }

    /// Copy a file into the bundle without buffering the whole object.
    pub fn copy_file(&mut self, kind: BundleEntryKind, path: &str, source: &Path) -> Result<()> {
        let mut file = File::open(source)?;
        let length = file.metadata()?.len();
        let header = make_header(kind, path, length)?;
        self.write_entry(&header, &mut |sink| {
            let mut remaining = length;
            let mut buffer = vec![0u8; BUFFER];
            while remaining > 0 {
                let want = remaining.min(buffer.len() as u64) as usize;
                let read = file.read(&mut buffer[..want])?;
                if read == 0 {
                    return Err(bad(format!(
                        "file {source:?} ended before its declared length"
                    )));
                }
                sink(&buffer[..read])?;
                remaining -= read as u64;
            }
            Ok(())
        })?;
        self.report.entries += 1;
        self.report.bytes += length;
        Ok(())
    }

    /// Count an object entry that is not written because its base copy is
    /// already present with the same content hash.
    pub fn skip(&mut self) {
        self.report.skipped += 1;
    }

    fn write_entry(
        &mut self,
        header: &EntryHeader,
        payload: &mut impl FnMut(&mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()>,
    ) -> Result<()> {
        for byte in &header.header_bytes {
            self.hasher.feed(&[*byte]);
        }
        self.writer.write_all(&header.header_bytes)?;

        let mut entry_hash = Hasher::new();
        entry_hash.update(&header.header_bytes);
        let mut feed = |chunk: &[u8]| {
            self.writer.write_all(chunk)?;
            self.hasher.feed(chunk);
            entry_hash.update(chunk);
            Ok(())
        };
        payload(&mut feed)?;

        let digest = *entry_hash.finalize().as_bytes();
        self.writer.write_all(&digest)?;
        self.hasher.feed(&digest);
        Ok(())
    }

    pub fn finish(mut self) -> Result<BundleReport> {
        self.writer.write_all(&[FINISH])?;
        self.hasher.feed(&[FINISH]);
        let digest = self.hasher.digest();
        self.writer.write_all(&digest)?;
        self.writer.flush()?;
        self.report.manifest = digest;
        Ok(self.report)
    }
}

pub struct BundleReader<R: Read> {
    reader: R,
    hasher: BundleHasher,
    report: BundleReport,
    finished: bool,
}

impl<R: Read> BundleReader<R> {
    pub fn new(mut reader: R) -> Result<Self> {
        let mut magic = [0u8; 8];
        reader.read_exact(&mut magic)?;
        if magic != *MAGIC {
            return Err(bad("bad magic (not a Volt bundle)"));
        }
        let mut version = [0u8; 4];
        reader.read_exact(&mut version)?;
        let version = u32::from_be_bytes(version);
        let mut header = Vec::with_capacity(8 + 4 + 32);
        header.extend_from_slice(&magic);
        header.extend_from_slice(&version.to_be_bytes());
        let base = match version {
            VERSION_V1 => None,
            VERSION_V2 => {
                let mut bytes = [0u8; 32];
                reader.read_exact(&mut bytes)?;
                header.extend_from_slice(&bytes);
                Some(bytes).filter(|bytes| *bytes != NO_BASE)
            }
            other => return Err(bad(format!("unsupported bundle version {other}"))),
        };
        let mut hasher = BundleHasher::new();
        hasher.feed(&header);
        Ok(Self {
            reader,
            hasher,
            report: BundleReport {
                base,
                ..BundleReport::default()
            },
            finished: false,
        })
    }

    pub fn base(&self) -> Option<[u8; 32]> {
        self.report.base
    }

    /// Read one entry, streaming its payload into `sink`.
    /// Returns `None` after a valid finish marker and manifest.
    pub fn next_entry(
        &mut self,
        mut sink: impl FnMut(BundleEntryKind, &str, &[u8]) -> Result<()>,
    ) -> Result<Option<BundleEntryMeta>> {
        if self.finished {
            return Ok(None);
        }
        let mut kind = [0u8; 1];
        self.read_exact_feed(&mut kind)?;
        if kind[0] == FINISH {
            let mut expected = [0u8; 32];
            self.reader.read_exact(&mut expected)?;
            let actual = self.hasher.digest();
            if expected != actual {
                return Err(bad("manifest digest mismatch"));
            }
            self.hasher.feed(&expected);
            let mut extra = [0u8; 1];
            match self.reader.read(&mut extra) {
                Ok(0) => {}
                Ok(_) => return Err(bad("trailing bytes after bundle manifest")),
                Err(error) => return Err(error.into()),
            }
            self.report.manifest = actual;
            self.finished = true;
            return Ok(None);
        }

        let kind = BundleEntryKind::from_byte(kind[0])?;
        let mut path_len = [0u8; 2];
        self.read_exact_feed(&mut path_len)?;
        let path_len = u16::from_be_bytes(path_len) as usize;
        if path_len == 0 {
            return Err(bad("empty entry path"));
        }
        let mut path_bytes = vec![0u8; path_len];
        self.read_exact_feed(&mut path_bytes)?;
        let path =
            String::from_utf8(path_bytes).map_err(|_| bad("entry path is not valid UTF-8"))?;
        check_entry_path(kind, &path)?;

        let mut length = [0u8; 8];
        self.read_exact_feed(&mut length)?;
        let length = u64::from_be_bytes(length);
        let mut header_bytes = Vec::with_capacity(11 + path.len());
        header_bytes.push(kind.as_byte());
        header_bytes.extend_from_slice(&(path.len() as u16).to_be_bytes());
        header_bytes.extend_from_slice(path.as_bytes());
        header_bytes.extend_from_slice(&length.to_be_bytes());

        let mut entry_hash = Hasher::new();
        let mut payload_hash = Hasher::new();
        entry_hash.update(&header_bytes);
        if length == 0 {
            sink(kind, &path, &[])?;
        }
        let mut remaining = length;
        let mut buffer = vec![0u8; BUFFER];
        while remaining > 0 {
            let want = remaining.min(buffer.len() as u64) as usize;
            let read = self.reader.read(&mut buffer[..want])?;
            if read == 0 {
                return Err(bad(format!(
                    "entry {path:?} ended before its declared length"
                )));
            }
            let chunk = &buffer[..read];
            self.hasher.feed(chunk);
            entry_hash.update(chunk);
            payload_hash.update(chunk);
            sink(kind, &path, chunk)?;
            remaining -= read as u64;
        }

        let mut expected = [0u8; 32];
        self.reader.read_exact(&mut expected)?;
        let checksum = *entry_hash.finalize().as_bytes();
        if expected != checksum {
            return Err(bad(format!("entry {path:?} failed its checksum")));
        }
        self.hasher.feed(&expected);
        self.report.entries += 1;
        self.report.bytes += length;
        Ok(Some(BundleEntryMeta {
            kind,
            path,
            length,
            digest: *payload_hash.finalize().as_bytes(),
        }))
    }

    fn read_exact_feed(&mut self, buffer: &mut [u8]) -> Result<()> {
        self.reader.read_exact(buffer)?;
        self.hasher.feed(buffer);
        Ok(())
    }

    pub fn report(&self) -> &BundleReport {
        &self.report
    }
}

fn bad(message: impl Into<String>) -> Error {
    Error::Bundle(message.into())
}

fn make_header(kind: BundleEntryKind, path: &str, length: u64) -> Result<EntryHeader> {
    check_entry_path(kind, path)?;
    let path_len =
        u16::try_from(path.len()).map_err(|_| bad(format!("entry path is too long: {path:?}")))?;
    let mut header_bytes = Vec::with_capacity(11 + path.len());
    header_bytes.push(kind.as_byte());
    header_bytes.extend_from_slice(&path_len.to_be_bytes());
    header_bytes.extend_from_slice(path.as_bytes());
    header_bytes.extend_from_slice(&length.to_be_bytes());
    Ok(EntryHeader { header_bytes })
}

fn check_entry_path(kind: BundleEntryKind, path: &str) -> Result<()> {
    let expected = kind.expected_prefix();
    let valid = if matches!(
        kind,
        BundleEntryKind::Config | BundleEntryKind::Head | BundleEntryKind::Database
    ) {
        path == expected
    } else {
        path.starts_with(expected)
    };
    if !valid {
        return Err(bad(format!("unexpected path {path:?} for entry kind")));
    }
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.ends_with('/')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(bad(format!("unsafe entry path {path:?}")));
    }
    if Path::new(path)
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(bad(format!("unsafe entry path {path:?}")));
    }
    Ok(())
}

/// Verify a bundle without writing anything.
pub fn verify(path: &Path) -> Result<BundleReport> {
    verify_with_secret(path, None)
}

/// Verify a plaintext or encrypted bundle without writing anything.
pub fn verify_with_secret(path: &Path, passphrase: Option<&str>) -> Result<BundleReport> {
    let prepared = PreparedBundle::prepare(path, passphrase)?;
    let file = File::open(&prepared.path)?;
    let mut reader = BundleReader::new(BufReader::new(file))?;
    while reader.next_entry(|_, _, _| Ok(()))?.is_some() {}
    Ok(reader.report().clone())
}

pub fn file_digest(path: &Path) -> Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = Hasher::new();
    let mut buffer = vec![0u8; BUFFER];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(*hasher.finalize().as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractMode {
    /// Create a new worktree; every entry must be new.
    Fresh,
    /// Apply an incremental bundle over an imported worktree.
    Overlay,
}

/// Extract entries into `.volt`. See `extract_with_mode`.
pub fn extract(path: &Path, destination: &Path) -> Result<BundleReport> {
    extract_with_mode(path, destination, ExtractMode::Fresh)
}

pub fn extract_with_mode(
    path: &Path,
    destination: &Path,
    mode: ExtractMode,
) -> Result<BundleReport> {
    let volt = destination.join(".volt");
    match mode {
        ExtractMode::Fresh => {
            if destination.exists() {
                return Err(Error::AlreadyExists(destination.to_path_buf()));
            }
            fs::create_dir_all(destination)?;
            create_layout(&volt)?;
        }
        ExtractMode::Overlay => {
            if !volt.is_dir() {
                return Err(bad(format!(
                    "cannot overlay bundle: no repository at {}",
                    volt.display()
                )));
            }
            create_layout(&volt)?;
        }
    }

    let file = File::open(path)?;
    let mut reader = BundleReader::new(BufReader::new(file))?;
    let mut state = ExtractState::new(&volt, mode);
    let mut config = false;
    let mut head = false;
    let mut database = false;
    while let Some(meta) =
        reader.next_entry(|kind, entry_path, chunk| state.write_chunk(kind, entry_path, chunk))?
    {
        state.finish_entry(&meta)?;
        match meta.kind {
            BundleEntryKind::Config => config = true,
            BundleEntryKind::Head => head = true,
            BundleEntryKind::Database => database = true,
            _ => {}
        }
    }
    state.close();
    if !config || !head || !database {
        return Err(bad("bundle is missing config, HEAD or metadata"));
    }
    Ok(reader.report().clone())
}

struct ExtractState<'a> {
    volt: &'a Path,
    mode: ExtractMode,
    seen: HashSet<String>,
    current_path: Option<String>,
    current_file: Option<File>,
    skip_current: bool,
}

impl<'a> ExtractState<'a> {
    fn new(volt: &'a Path, mode: ExtractMode) -> Self {
        Self {
            volt,
            mode,
            seen: HashSet::new(),
            current_path: None,
            current_file: None,
            skip_current: false,
        }
    }

    fn write_chunk(&mut self, kind: BundleEntryKind, path: &str, chunk: &[u8]) -> Result<()> {
        if self.current_path.as_deref() != Some(path) {
            self.close();
            if !self.seen.insert(path.to_string()) {
                return Err(bad(format!("duplicate bundle entry {path:?}")));
            }
            let target = self.volt.join(path);
            ensure_parent(&target)?;
            let open = match self.mode {
                ExtractMode::Fresh => OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?,
                ExtractMode::Overlay if kind.is_object() && target.exists() => {
                    self.skip_current = true;
                    return Ok(());
                }
                ExtractMode::Overlay => OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .create(true)
                    .open(&target)?,
            };
            self.current_path = Some(path.to_string());
            self.current_file = Some(open);
            self.skip_current = false;
        }
        if self.skip_current {
            return Ok(());
        }
        self.current_file
            .as_mut()
            .ok_or_else(|| bad("bundle entry has no open output file"))?
            .write_all(chunk)?;
        Ok(())
    }

    fn finish_entry(&mut self, meta: &BundleEntryMeta) -> Result<()> {
        if self.mode == ExtractMode::Overlay && meta.kind.is_object() && self.skip_current {
            let target = self.volt.join(&meta.path);
            let existing = file_digest(&target)?;
            if existing != meta.digest {
                return Err(bad(format!(
                    "existing object {} differs from bundle copy",
                    meta.path
                )));
            }
        }
        Ok(())
    }

    fn close(&mut self) {
        self.current_file.take();
        self.skip_current = false;
    }
}

fn create_layout(volt: &Path) -> Result<()> {
    for directory in [
        "objects/chunks",
        "objects/packs",
        "objects/deltas",
        "refs/heads",
        "refs/tags",
        "tmp",
        "conflicts",
    ] {
        fs::create_dir_all(volt.join(directory))?;
    }
    Ok(())
}

fn ensure_parent(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| bad(format!("entry path {path:?} has no parent")))?;
    fs::create_dir_all(parent)?;
    Ok(())
}

/// Copy a directory tree into a bundle under a relative path prefix.
pub fn copy_tree<W: Write>(
    writer: &mut BundleWriter<W>,
    kind: BundleEntryKind,
    root: &Path,
    prefix: &str,
) -> Result<()> {
    copy_tree_with_base(writer, kind, root, prefix, &[])
}

/// Copy objects, omitting entries whose `(kind, path, BLAKE3)` is already in
/// any bundle of the base chain.
pub fn copy_tree_with_base<W: Write>(
    writer: &mut BundleWriter<W>,
    kind: BundleEntryKind,
    root: &Path,
    prefix: &str,
    bases: &[BundleIndex],
) -> Result<()> {
    if !root.exists() {
        return Ok(());
    }
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    files.sort();
    for (relative, source) in files {
        let name = format!("{prefix}/{relative}");
        let digest = file_digest(&source)?;
        if bases.iter().any(|base| base.contains(kind, &name, &digest)) {
            writer.skip();
            continue;
        }
        writer.copy_file(kind, &name, &source)?;
    }
    Ok(())
}

fn collect_files(root: &Path, dir: &Path, output: &mut Vec<(String, PathBuf)>) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files(root, &path, output)?;
        } else if file_type.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| bad(format!("path {path:?} is outside {root:?}")))?;
            let name = relative.to_string_lossy().replace('\\', "/");
            output.push((name, path));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufWriter, Cursor};

    fn sample_bundle(dir: &Path, name: &str, payload: &[u8], base: Option<[u8; 32]>) -> PathBuf {
        let source = dir.join("chunk.bin");
        fs::write(&source, payload).unwrap();
        let output = dir.join(name);
        let file = File::create(&output).unwrap();
        let mut writer = match base {
            None => BundleWriter::new(BufWriter::new(file)).unwrap(),
            Some(base) => BundleWriter::new_v2(BufWriter::new(file), Some(base)).unwrap(),
        };
        writer
            .copy_file(BundleEntryKind::Chunk, "objects/chunks/file.zst", &source)
            .unwrap();
        writer.finish().unwrap();
        output
    }

    #[test]
    fn roundtrip_detects_truncation_and_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let output = sample_bundle(dir.path(), "bundle", b"payload", None);
        let encoded = fs::read(&output).unwrap();
        assert_eq!(verify(&output).unwrap().entries, 1);

        let mut tampered = encoded.clone();
        let index = tampered.iter().position(|byte| *byte == b'p').unwrap();
        tampered[index] ^= 0xFF;
        let bad_path = dir.path().join("bad.bundle");
        fs::write(&bad_path, &tampered).unwrap();
        assert!(verify(&bad_path).is_err());

        let truncated = dir.path().join("short.bundle");
        fs::write(&truncated, &encoded[..encoded.len() - 1]).unwrap();
        assert!(verify(&truncated).is_err());
    }

    #[test]
    fn v2_chain_records_its_base() {
        let dir = tempfile::tempdir().unwrap();
        let root = sample_bundle(dir.path(), "root.bundle", b"base", None);
        let root_index = BundleIndex::open(&root).unwrap();
        assert_eq!(root_index.base, None);

        let full_v2 = sample_bundle(dir.path(), "full.bundle", b"base", Some(NO_BASE));
        assert_eq!(BundleIndex::open(&full_v2).unwrap().base, None);

        let delta = sample_bundle(
            dir.path(),
            "delta.bundle",
            b"changed",
            Some(root_index.manifest),
        );
        let delta_index = BundleIndex::open(&delta).unwrap();
        assert_eq!(delta_index.base, Some(root_index.manifest));
        assert_eq!(check_chain(&[root.clone(), delta]).unwrap().len(), 2);

        let broken = sample_bundle(dir.path(), "broken.bundle", b"other", None);
        assert!(check_chain(&[root, broken]).is_err());
    }

    #[test]
    fn incremental_copy_skips_unchanged_objects() {
        let dir = tempfile::tempdir().unwrap();
        let objects = dir.path().join("objects/chunks");
        fs::create_dir_all(&objects).unwrap();
        fs::write(objects.join("aa"), b"shared").unwrap();

        let root_path = dir.path().join("root.bundle");
        let mut root =
            BundleWriter::new(BufWriter::new(File::create(&root_path).unwrap())).unwrap();
        copy_tree_with_base(
            &mut root,
            BundleEntryKind::Chunk,
            &objects,
            "objects/chunks",
            &[],
        )
        .unwrap();
        let root_report = root.finish().unwrap();
        assert_eq!(root_report.entries, 1);
        let index = BundleIndex::open(&root_path).unwrap();

        let delta_path = dir.path().join("delta.bundle");
        let mut delta = BundleWriter::new_v2(
            BufWriter::new(File::create(&delta_path).unwrap()),
            Some(index.manifest),
        )
        .unwrap();
        copy_tree_with_base(
            &mut delta,
            BundleEntryKind::Chunk,
            &objects,
            "objects/chunks",
            &[index],
        )
        .unwrap();
        let delta_report = delta.finish().unwrap();
        assert_eq!(delta_report.entries, 0);
        assert_eq!(delta_report.skipped, 1);

        fs::write(objects.join("bb"), b"new").unwrap();
        let next_path = dir.path().join("next.bundle");
        let mut next = BundleWriter::new_v2(
            BufWriter::new(File::create(&next_path).unwrap()),
            Some(root_report.manifest),
        )
        .unwrap();
        copy_tree_with_base(
            &mut next,
            BundleEntryKind::Chunk,
            &objects,
            "objects/chunks",
            &[BundleIndex::open(&root_path).unwrap()],
        )
        .unwrap();
        let next_report = next.finish().unwrap();
        assert_eq!(next_report.entries, 1);
        assert_eq!(next_report.skipped, 1);
    }

    #[test]
    fn rejects_bad_magic() {
        let cursor = Cursor::new(b"NOTABUND".to_vec());
        assert!(BundleReader::new(cursor).is_err());
    }
}
