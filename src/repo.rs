use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};

use crossbeam_channel::{bounded, Receiver};
use flate2::read::GzDecoder;
use tar::Archive;
use walkdir::WalkDir;

use crate::chunking;
use crate::config::{Config, CONFIG_FILE, FORMAT_VERSION};
use crate::delta;
use crate::error::{Error, Result};
use crate::git::{GitRepo, GitTagData, Ident, Sha, TreeEntry};
use crate::git_bridge::{self, BridgeMetadata, NotesWriter};
use crate::git_remote;
use crate::hash::{self, FileIdBuilder, Hash};
use crate::history::{self, Change};
use crate::i18n::Locale;
use crate::meta::db::{self, CommitRow, Db, EntryRow, GitTagRow, MergeState, PackLocation};
use crate::meta::metadata::{self, FileMeta, Kind};
use crate::path::RawPath;
use crate::store::bundle::{self, BundleEntryKind, BundleReport, BundleWriter};
use crate::store::chunks::{ChunkStatus, ChunkStore};
use crate::store::encrypted;

use crate::store::deltas::DeltaStore;
use crate::store::layout;
use crate::store::packs::{self, PackReport, PackStore};
use crate::voltignore::VoltIgnore;
use crate::worktree;

const DEFAULT_HEAD_REF: &str = "refs/heads/main";

fn validate_branch_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name == "HEAD"
        || name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains('\\')
        || name.contains('@')
        || name
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(Error::InvalidRef(name.to_string()));
    }
    Ok(())
}

fn branch_ref(name: &str) -> Result<String> {
    let short = name.strip_prefix("refs/heads/").unwrap_or(name);
    validate_branch_name(short)?;
    Ok(format!("refs/heads/{short}"))
}

fn tag_ref(name: &str) -> Result<String> {
    let short = name.strip_prefix("refs/tags/").unwrap_or(name);
    validate_tag_name(short)?;
    Ok(format!("refs/tags/{short}"))
}

fn validate_tag_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name == "HEAD"
        || name == "@"
        || name.starts_with('-')
        || name.starts_with('.')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
    {
        return Err(Error::InvalidRef(name.to_string()));
    }
    Ok(())
}

fn short_tag(full: &str) -> String {
    full.strip_prefix("refs/tags/").unwrap_or(full).to_string()
}

fn short_branch(full: &str) -> String {
    full.strip_prefix("refs/heads/").unwrap_or(full).to_string()
}

fn add_bundle_report(total: &mut BundleReport, part: &BundleReport) {
    total.entries += part.entries;
    total.bytes += part.bytes;
    total.skipped += part.skipped;
    if part.manifest != [0; 32] {
        total.manifest = part.manifest;
        total.base = part.base;
    }
}

#[derive(Debug, Default)]
pub struct AddSummary {
    pub files: usize,
    pub dirs: usize,
    pub symlinks: usize,
    pub new_chunks: usize,
    pub total_chunks: usize,
    /// Missing/corrupt chunks rewritten from the staged source file.
    pub healed_chunks: usize,
    pub stored_bytes: u64,
    pub deltas_created: usize,
    pub deltas_reused: usize,
    pub delta_bytes: u64,
    /// Merge conflicts resolved by staging their paths.
    pub resolved: usize,
    pub skipped: usize,
    /// Paths skipped because they match a `.voltignore` rule.
    pub ignored: usize,
    /// Paths removed from the index by `add --all` because they no longer exist
    /// or are now ignored.
    pub removed: usize,
}

#[derive(Debug)]
pub struct CommitSummary {
    pub id: Hash,
    pub parent: Option<Hash>,
    pub entries: usize,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct StatusReport {
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
    pub untracked: Vec<RawPath>,
    /// Paths still unresolved in an in-progress merge.
    pub conflicts: Vec<Conflict>,
}

impl StatusReport {
    pub fn is_clean(&self) -> bool {
        self.staged.is_empty()
            && self.unstaged.is_empty()
            && self.untracked.is_empty()
            && self.conflicts.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeOutcome {
    FastForward,
    UpToDate,
    Clean,
    Conflicts,
    Aborted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub path: RawPath,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveSide {
    Ours,
    Theirs,
}

#[derive(Debug, Default)]
pub struct ResolveSummary {
    pub resolved: usize,
    /// Conflicts where the chosen side had no entry, so the path was removed.
    pub removed: usize,
}

#[derive(Debug)]
pub struct MergeSummary {
    pub outcome: MergeOutcome,
    pub source: String,
    pub commit: Hash,
    pub parents: Vec<Hash>,
    pub entries: usize,
    pub applied: ApplySummary,
    pub conflicts: Vec<Conflict>,
    pub message: String,
}

#[derive(Debug)]
pub struct BranchSummary {
    pub name: String,
    pub commit: Hash,
}

/// A tag stored in the native Volt repository. Lightweight tags only exist as
/// `refs/tags/*`; annotated tags also carry a message in `git_tags`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagEntry {
    pub name: String,
    pub commit: Hash,
    pub annotated: bool,
    pub message: Option<String>,
}

#[derive(Debug)]
pub struct TagSummary {
    pub name: String,
    pub commit: Hash,
    pub annotated: bool,
}

#[derive(Debug, Default)]
pub struct ApplySummary {
    pub restored: usize,
    pub removed: usize,
    pub metadata_skipped: usize,
}

#[derive(Debug)]
pub struct CheckoutSummary {
    pub branch: String,
    pub commit: Hash,
    pub applied: ApplySummary,
}

#[derive(Debug)]
pub struct RestoreSummary {
    pub source: String,
    pub commit: Hash,
    pub applied: ApplySummary,
}

#[derive(Debug)]
pub struct GitExportSummary {
    pub commits: usize,
    pub objects: usize,
    pub bytes: u64,
    pub branch: String,
    pub git_sha: Sha,
    pub volt_commit: Hash,
    /// True when full metadata travelled through `refs/notes/volt`.
    pub metadata: bool,
    /// Tags exported because their target commit is part of this export.
    pub tags: usize,
}

#[derive(Debug)]
pub struct GitImportSummary {
    pub commits: usize,
    pub files: usize,
    pub symlinks: usize,
    pub dirs: usize,
    pub branch: String,
    pub git_sha: Sha,
    pub volt_commit: Hash,
    /// True when full metadata was restored from `refs/notes/volt`.
    pub metadata: bool,
    /// Tags imported because their target commit is part of this history.
    pub tags: usize,
}

#[derive(Debug, Default)]
struct GitNode {
    dirs: BTreeMap<RawPath, GitNode>,
    leaves: BTreeMap<RawPath, EntryRow>,
}

#[derive(Debug, Clone)]
struct GitImportedEntry {
    path: RawPath,
    mode: u32,
    sha: Sha,
}

impl GitImportedEntry {
    fn is_dir(&self) -> bool {
        self.mode == 0o40000
    }

    fn is_symlink(&self) -> bool {
        self.mode == 0o120000
    }

    fn is_gitlink(&self) -> bool {
        self.mode == 0o160000
    }
}

#[derive(Debug, Default)]
pub struct DoctorReport {
    pub checked: usize,
    pub missing: usize,
    pub corrupt: usize,
}

impl DoctorReport {
    pub fn is_ok(&self) -> bool {
        self.missing == 0 && self.corrupt == 0
    }
}

#[derive(Debug, Default)]
struct DeltaSummary {
    created: usize,
    reused: usize,
    bytes: u64,
}

#[derive(Debug, Clone)]
struct FilePlan {
    index: usize,
    abs: PathBuf,
    path: RawPath,
    meta: FileMeta,
    size: u64,
}

#[derive(Debug, Clone)]
struct ProcessedChunk {
    hash: Hash,
    raw_len: u64,
    stored_len: u64,
    is_new: bool,
    healed: bool,
}

/// Read-only view of storage available to `add` workers.
#[derive(Clone)]
struct ChunkContext {
    store: ChunkStore,
    packs: PackStore,
    /// Every chunk indexed in a pack, with its frame offset.
    packed: Arc<HashMap<Hash, PackLocation>>,
}

impl ChunkContext {
    /// Whether the chunk can currently be decoded from loose storage or a pack.
    fn available(&self, hash: &Hash) -> Result<bool> {
        if self.store.verify(hash)? == ChunkStatus::Ok {
            return Ok(true);
        }
        let Some(location) = self.packed.get(hash) else {
            return Ok(false);
        };
        let Ok(frame) = self.packs.read(location) else {
            return Ok(false);
        };
        let Ok(data) = zstd::stream::decode_all(&frame[..]) else {
            return Ok(false);
        };
        Ok(hash::chunk_hash(&data) == *hash)
    }
}

#[derive(Debug)]
struct WorkItem {
    file: usize,
    ordinal: usize,
    data: Vec<u8>,
}

#[derive(Debug)]
enum ResultItem {
    Chunk {
        file: usize,
        ordinal: usize,
        info: ProcessedChunk,
    },
    FileDone {
        file: usize,
        count: usize,
    },
    Failed(String),
}

#[derive(Debug, Default)]
struct WriterOutput {
    files: usize,
    new_chunks: usize,
    total_chunks: usize,
    healed_chunks: usize,
    stored_bytes: u64,
    error: Option<String>,
}

#[derive(Debug, Default)]
struct FileState {
    expected: Option<usize>,
    slots: Vec<Option<ProcessedChunk>>,
}

pub struct Repo {
    pub root: PathBuf,
    pub volt_dir: PathBuf,
    pub config: Config,
    db: Db,
    db_path: PathBuf,
    chunks: ChunkStore,
    packs: PackStore,
    deltas: DeltaStore,
}

impl Repo {
    pub fn init(path: &Path) -> Result<Self> {
        let root = absolute(path);
        let volt_dir = root.join(layout::VOLT_DIR);
        if volt_dir.exists() {
            return Err(Error::AlreadyExists(volt_dir));
        }

        fs::create_dir_all(volt_dir.join(layout::OBJECTS_DIR).join(layout::CHUNKS_DIR))?;
        fs::create_dir_all(volt_dir.join(layout::OBJECTS_DIR).join(layout::DELTAS_DIR))?;
        fs::create_dir_all(volt_dir.join(layout::OBJECTS_DIR).join("packs"))?;
        fs::create_dir_all(layout::tmp_dir(&volt_dir))?;

        let config = Config::default();
        fs::write(volt_dir.join(CONFIG_FILE), config.to_toml()?)?;
        fs::write(volt_dir.join("HEAD"), format!("ref: {DEFAULT_HEAD_REF}\n"))?;

        let db_path = volt_dir.join("meta.sqlite3");
        let db = Db::open(&db_path)?;
        db.set_state("format_version", &FORMAT_VERSION.to_string())?;

        Ok(Self {
            root,
            chunks: ChunkStore::new(&volt_dir, config.compression.level),
            packs: PackStore::new(&volt_dir),
            deltas: DeltaStore::new(&volt_dir),
            volt_dir,
            config,
            db,
            db_path,
        })
    }

    /// Walk up from `start` to find `.volt`, like Git looks for `.git`.
    pub fn discover(start: &Path) -> Result<Self> {
        let mut dir = absolute(start);
        if dir.is_file() {
            dir.pop();
        }

        loop {
            let candidate = dir.join(layout::VOLT_DIR);
            if candidate.is_dir() {
                let config_text = fs::read_to_string(candidate.join(CONFIG_FILE))?;
                let config = Config::parse(&config_text)?;
                let db_path = candidate.join("meta.sqlite3");
                let db = Db::open(&db_path)?;
                let version = db.state_get("format_version")?.ok_or_else(|| {
                    Error::Config("missing format_version in SQL state".to_string())
                })?;
                if version != FORMAT_VERSION.to_string() {
                    return Err(Error::Config(format!(
                        "repository format v{version}, this binary supports v{FORMAT_VERSION}"
                    )));
                }
                return Ok(Self {
                    root: dir,
                    chunks: ChunkStore::new(&candidate, config.compression.level),
                    packs: PackStore::new(&candidate),
                    deltas: DeltaStore::new(&candidate),
                    volt_dir: candidate,
                    config,
                    db,
                    db_path,
                });
            }
            if !dir.pop() {
                return Err(Error::NotARepo(start.to_path_buf()));
            }
        }
    }

    pub fn locale(&self) -> Locale {
        self.config.locale
    }

    #[allow(dead_code)]
    pub fn deltas(&self) -> &DeltaStore {
        &self.deltas
    }

    fn head_ref(&self) -> Result<String> {
        let text = fs::read_to_string(self.volt_dir.join("HEAD"))?;
        let name = text
            .trim()
            .strip_prefix("ref: ")
            .ok_or_else(|| Error::Config("HEAD is not a symbolic ref".to_string()))?;
        validate_branch_name(name.strip_prefix("refs/heads/").unwrap_or(name))?;
        Ok(name.to_string())
    }

    fn set_head_ref(&self, name: &str) -> Result<()> {
        fs::write(self.volt_dir.join("HEAD"), format!("ref: {name}\n"))?;
        Ok(())
    }

    pub fn current_branch(&self) -> Result<String> {
        let head = self.head_ref()?;
        Ok(head
            .strip_prefix("refs/heads/")
            .unwrap_or(&head)
            .to_string())
    }

    /// Streaming, bounded-memory add pipeline:
    /// reader → bounded channel → parallel hash/zstd/write → bounded channel → single SQL writer.
    pub fn add(&mut self, paths: &[PathBuf]) -> Result<AddSummary> {
        let mut summary = AddSummary::default();
        let mut targets = Vec::new();
        let ignores = VoltIgnore::load(&self.root)?;
        let gitlinks = self.gitlink_paths()?;

        for path in paths {
            let abs = self.absolutize(path);
            if abs.starts_with(&self.volt_dir) {
                summary.skipped += 1;
                continue;
            }
            let is_dir = fs::symlink_metadata(&abs)?.is_dir();
            if ignores.is_ignored(&abs, is_dir) {
                summary.ignored += 1;
                continue;
            }
            if is_dir {
                let mut ignored_here = 0usize;
                {
                    let walker = WalkDir::new(&abs).into_iter().filter_entry(|entry| {
                        if entry.path().starts_with(&self.volt_dir) {
                            return false;
                        }
                        let Ok(relative) = entry.path().strip_prefix(&self.root) else {
                            return true;
                        };
                        let Ok(relative) = RawPath::from_worktree(relative) else {
                            return true;
                        };
                        if Self::is_gitlink_subtree(&gitlinks, &relative) {
                            return false;
                        }
                        if ignores.is_ignored(entry.path(), entry.file_type().is_dir()) {
                            ignored_here += 1;
                            return false;
                        }
                        true
                    });
                    for entry in walker {
                        let entry = entry.map_err(|error| Error::Walk(error.to_string()))?;
                        targets.push(entry.into_path());
                    }
                }
                summary.ignored += ignored_here;
            } else {
                targets.push(abs);
            }
        }

        let mut plans = Vec::new();
        let mut simple_entries = Vec::new();

        for abs in targets {
            if abs == self.root {
                // The worktree root itself is not a tracked path.
                continue;
            }
            let path = self.relative_path(&abs)?;
            if Self::is_gitlink_subtree(&gitlinks, &path) {
                summary.skipped += 1;
                continue;
            }
            let mut meta = metadata::capture(&abs)?;
            self.apply_policy(&mut meta);

            match meta.kind {
                Kind::Dir => {
                    summary.dirs += 1;
                    simple_entries.push((path, meta));
                }
                Kind::Symlink => {
                    summary.symlinks += 1;
                    simple_entries.push((path, meta));
                }
                Kind::File => {
                    let size = fs::metadata(&abs)?.len();
                    plans.push(FilePlan {
                        index: plans.len(),
                        abs,
                        path,
                        meta,
                        size,
                    });
                }
            }
        }

        // `false` means the chunk exists in SQL but its object has not been
        // checked in this run yet. Workers flip it once they verified or healed it.
        let known: Arc<RwLock<HashMap<Hash, bool>>> = Arc::new(RwLock::new(
            self.db
                .all_chunk_hashes()?
                .into_iter()
                .map(|hash| (hash, false))
                .collect(),
        ));
        let context = ChunkContext {
            store: self.chunks.clone(),
            packs: self.packs.clone(),
            packed: Arc::new(self.db.pack_locations()?),
        };
        let workers = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(2);
        let capacity = workers * 4 + 4;
        let (work_tx, work_rx) = bounded::<WorkItem>(capacity);
        let (result_tx, result_rx) = bounded::<ResultItem>(capacity);

        let codec = self.config.compression.codec.clone();
        let chunking_config = self.config.chunking.clone();
        let producer_plans = plans.clone();
        let db_path = self.db_path.clone();
        let writer_plans = Arc::new(plans.clone());

        let writer =
            std::thread::spawn(move || run_writer(result_rx, &db_path, writer_plans, &codec));

        let work_rx_ref = &work_rx;

        rayon::scope(|scope| {
            for _ in 0..workers {
                let result_tx = result_tx.clone();
                let context = context.clone();
                let known = Arc::clone(&known);
                let receiver = work_rx_ref;
                scope.spawn(move |_| {
                    for item in receiver.iter() {
                        let outcome = process_chunk(item.data, &context, &known);
                        let message = match outcome {
                            Ok(info) => ResultItem::Chunk {
                                file: item.file,
                                ordinal: item.ordinal,
                                info,
                            },
                            Err(error) => ResultItem::Failed(error.to_string()),
                        };
                        if result_tx.send(message).is_err() {
                            break;
                        }
                    }
                });
            }

            for plan in &producer_plans {
                let mut ordinal = 0usize;
                let outcome = chunking::stream_file(&plan.abs, &chunking_config, |data| {
                    work_tx
                        .send(WorkItem {
                            file: plan.index,
                            ordinal,
                            data,
                        })
                        .map_err(|error| Error::Pipeline(error.to_string()))?;
                    ordinal += 1;
                    Ok(())
                });
                match outcome {
                    Ok((size, count)) => {
                        if size != plan.size {
                            let _ = result_tx.send(ResultItem::Failed(format!(
                                "file changed while reading: {}",
                                plan.path
                            )));
                            break;
                        }
                        let _ = result_tx.send(ResultItem::FileDone {
                            file: plan.index,
                            count,
                        });
                    }
                    Err(error) => {
                        let _ = result_tx.send(ResultItem::Failed(error.to_string()));
                        break;
                    }
                }
            }
            drop(work_tx);
        });

        drop(result_tx);
        let output = writer
            .join()
            .map_err(|_| Error::Pipeline("SQL writer thread panicked".to_string()))??;
        if let Some(message) = output.error {
            return Err(Error::Pipeline(message));
        }

        summary.files += output.files;
        summary.new_chunks += output.new_chunks;
        summary.total_chunks += output.total_chunks;
        summary.healed_chunks += output.healed_chunks;
        summary.stored_bytes += output.stored_bytes;

        if self.config.storage.deltas_enabled {
            let deltas = self.stage_deltas(&plans)?;
            summary.deltas_created += deltas.created;
            summary.deltas_reused += deltas.reused;
            summary.delta_bytes += deltas.bytes;
        }

        self.db.transaction(|conn| {
            for (path, meta) in &simple_entries {
                db::upsert_entry(conn, path, None, meta)?;
            }
            Ok(())
        })?;

        let staged: Vec<RawPath> = plans
            .iter()
            .map(|plan| plan.path.clone())
            .chain(simple_entries.iter().map(|(path, _)| path.clone()))
            .collect();
        summary.resolved += self.resolve_conflicts(&staged)?;

        Ok(summary)
    }

    pub fn list_entries(&self) -> Result<Vec<EntryRow>> {
        self.db.list_entries()
    }

    /// Paths tracked as Git submodule gitlinks. They have no normal worktree
    /// content, so `add` and `status` treat the whole subtree as opaque.
    fn gitlink_paths(&self) -> Result<HashSet<RawPath>> {
        Ok(self
            .db
            .list_entries()?
            .into_iter()
            .filter(|entry| entry.kind == "gitlink")
            .map(|entry| entry.path)
            .collect())
    }

    fn is_gitlink_subtree(gitlinks: &HashSet<RawPath>, path: &RawPath) -> bool {
        gitlinks.contains(path) || gitlinks.iter().any(|gitlink| path.starts_with(gitlink))
    }

    /// `volt add --all`: stage file contents and remove paths deleted from the worktree.
    pub fn add_all(&mut self) -> Result<AddSummary> {
        let ignores = VoltIgnore::load(&self.root)?;
        let removed = self.prune_index(&ignores)?;
        let root = self.root.clone();
        let mut summary = self.add(std::slice::from_ref(&root))?;
        summary.resolved += self.resolve_conflicts(&removed)?;
        summary.removed = removed.len();
        Ok(summary)
    }

    fn prune_index(&mut self, ignores: &VoltIgnore) -> Result<Vec<RawPath>> {
        let current = self.scan_paths(ignores)?;
        let stale: Vec<RawPath> = self
            .db
            .list_entries()?
            .into_iter()
            .filter(|entry| entry.kind != "gitlink" && !current.contains(&entry.path))
            .map(|entry| entry.path)
            .collect();
        self.db.transaction(|conn| {
            for path in &stale {
                db::delete_entry(conn, path)?;
            }
            Ok(())
        })?;
        Ok(stale)
    }

    fn scan_paths(&self, ignores: &VoltIgnore) -> Result<HashSet<RawPath>> {
        let mut paths = HashSet::new();
        for item in WalkDir::new(&self.root).into_iter().filter_entry(|entry| {
            if entry.path().starts_with(&self.volt_dir) {
                return false;
            }
            !ignores.is_ignored(entry.path(), entry.file_type().is_dir())
        }) {
            let entry = item.map_err(|error| Error::Walk(error.to_string()))?;
            if entry.path() == self.root.as_path() {
                continue;
            }
            paths.insert(self.relative_path(entry.path())?);
        }
        Ok(paths)
    }

    /// Worktree snapshot used by `status`/`diff`: metadata + content IDs.
    /// Ignored paths are skipped unless they are tracked; tracked ignored files
    /// stay visible so a rule added later can be committed as a deletion.
    fn scan_worktree(
        &self,
        ignores: &VoltIgnore,
        tracked: &HashSet<&RawPath>,
    ) -> Result<Vec<EntryRow>> {
        let gitlinks: HashMap<RawPath, EntryRow> = self
            .db
            .list_entries()?
            .into_iter()
            .filter(|entry| entry.kind == "gitlink")
            .map(|entry| (entry.path.clone(), entry))
            .collect();
        let gitlink_set: HashSet<RawPath> = gitlinks.keys().cloned().collect();
        let mut rows = Vec::new();
        for item in WalkDir::new(&self.root).into_iter().filter_entry(|entry| {
            if entry.path().starts_with(&self.volt_dir) {
                return false;
            }
            let Ok(relative) = entry.path().strip_prefix(&self.root) else {
                return true;
            };
            let Ok(path) = RawPath::from_worktree(relative) else {
                return true;
            };
            if Self::is_gitlink_subtree(&gitlink_set, &path) {
                // Submodule content belongs to another repository.
                return false;
            }
            if tracked.contains(&path) || tracked.iter().any(|value| value.starts_with(&path)) {
                return true;
            }
            !ignores.is_ignored(entry.path(), entry.file_type().is_dir())
        }) {
            let item = item.map_err(|error| Error::Walk(error.to_string()))?;
            let abs = item.into_path();
            // The walk yields the worktree root itself; it has no relative path.
            if abs == self.root {
                continue;
            }
            let path = self.relative_path(&abs)?;
            let mut meta = metadata::capture(&abs)?;
            self.apply_policy(&mut meta);

            let file_id = match meta.kind {
                Kind::File => Some(self.content_id(&abs)?.0),
                _ => None,
            };
            rows.push(EntryRow {
                path,
                file_id: file_id.map(|hash| hash.to_vec()),
                kind: meta.kind.as_str().to_string(),
                mode: meta.mode,
                uid: meta.uid,
                gid: meta.gid,
                mtime_ns: meta.mtime_ns,
                size: meta.size,
                symlink_target: meta.symlink_target,
                xattrs: meta.xattrs,
                gitlink_sha: None,
            });
        }
        // A gitlink has no local content to scan; report the tracked commit.
        for (path, row) in gitlinks {
            if tracked.contains(&path) {
                rows.push(row);
            }
        }
        Ok(rows)
    }

    fn apply_policy(&self, meta: &mut FileMeta) {
        if !self.config.metadata.track_uid_gid {
            meta.uid = None;
            meta.gid = None;
        }
        if !self.config.metadata.track_mtime {
            meta.mtime_ns = 0;
        }
        if !self.config.metadata.track_xattrs {
            meta.xattrs = None;
        }
    }

    fn content_id(&self, abs: &Path) -> Result<(Hash, usize, u64)> {
        let size = fs::metadata(abs)?.len();
        let mut builder = FileIdBuilder::new(size);
        let (streamed, chunks) = chunking::stream_file(abs, &self.config.chunking, |data| {
            builder.push(&hash::chunk_hash(&data));
            Ok(())
        })?;
        if streamed != size {
            return Err(Error::Pipeline(format!(
                "file changed while hashing: {}",
                abs.display()
            )));
        }
        Ok((builder.finish(), chunks, size))
    }

    fn head_tree(&self) -> Result<Option<Hash>> {
        match self.db.ref_get(&self.head_ref()?)? {
            Some(commit) => Ok(Some(self.db.commit(&commit)?.tree_id)),
            None => Ok(None),
        }
    }

    fn head_entries(&self) -> Result<Vec<EntryRow>> {
        match self.head_tree()? {
            Some(tree) => self.db.tree_entries(&tree),
            None => Ok(Vec::new()),
        }
    }

    /// The commit HEAD points at, or `None` before the first commit.
    pub fn head_commit(&self) -> Result<Option<Hash>> {
        self.db.ref_get(&self.head_ref()?)
    }

    /// True while a merge is in progress, even after every conflict is resolved.
    pub fn merge_in_progress(&self) -> Result<bool> {
        Ok(self.db.merge_state()?.is_some())
    }

    /// Entries stored for a commit tree, or the current index when `commit` is `None`.
    ///
    /// This is the read side GUI clients need: a commit's tree stays readable after
    /// the files were deleted from the worktree.
    pub fn entries_at(&self, commit: Option<&Hash>) -> Result<Vec<EntryRow>> {
        match commit {
            Some(id) => {
                let row = self.db.commit(id)?;
                self.db.tree_entries(&row.tree_id)
            }
            None => self.db.list_entries(),
        }
    }

    /// Raw bytes for a tracked entry, including entries read from history.
    pub fn read_entry(&self, entry: &EntryRow) -> Result<Vec<u8>> {
        self.read_file(entry)
    }

    /// Freeze the current index into an immutable tree and point HEAD at the new commit.
    pub fn commit(&mut self, message: &str) -> Result<CommitSummary> {
        if self.db.merge_state()?.is_some() {
            return Err(Error::MergeInProgress);
        }
        if message.trim().is_empty() {
            return Err(Error::Config(
                "commit message must not be empty".to_string(),
            ));
        }
        let entries = self.db.list_entries()?;
        let head_ref = self.head_ref()?;
        let parent = self.db.ref_get(&head_ref)?;
        if entries.is_empty() && parent.is_none() {
            return Err(Error::EmptyCommit);
        }

        let tree = history::tree_hash(&entries)?;
        if let Some(parent_id) = &parent {
            if self.db.commit(parent_id)?.tree_id == tree {
                return Err(Error::EmptyCommit);
            }
        }

        let author = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "volt".to_string());
        let created_at = db::now_secs();
        let id = history::commit_hash(parent.as_ref(), &tree, message, &author, created_at);
        let commit = CommitRow {
            id,
            parent,
            parents: parent.into_iter().collect(),
            tree_id: tree,
            message: message.to_string(),
            author,
            created_at,
        };

        self.db.transaction(|conn| {
            db::insert_tree(conn, &commit.tree_id, &entries)?;
            db::insert_commit(conn, &commit)?;
            db::set_ref(conn, &head_ref, &commit.id)?;
            Ok(())
        })?;

        Ok(CommitSummary {
            id: commit.id,
            parent: commit.parent,
            entries: entries.len(),
            message: commit.message,
        })
    }

    /// Newest commit first. Merge commits expose both branches: children are
    /// printed before their parents, with deterministic ties by time and ID.
    pub fn log(&self) -> Result<Vec<CommitRow>> {
        let start = match self.db.ref_get(&self.head_ref()?)? {
            Some(id) => id,
            None => return Ok(Vec::new()),
        };

        let mut reachable = HashMap::new();
        let mut queue = VecDeque::from([start]);
        while let Some(id) = queue.pop_front() {
            if reachable.contains_key(&id) {
                continue;
            }
            let commit = self.db.commit(&id)?;
            for parent in &commit.parents {
                if !reachable.contains_key(parent) {
                    queue.push_back(*parent);
                }
            }
            reachable.insert(id, commit);
            if reachable.len() > 10_000 {
                return Err(Error::Config(
                    "commit history is too long (possible cycle)".to_string(),
                ));
            }
        }

        let mut parents: HashMap<Hash, Vec<Hash>> = HashMap::new();
        let mut pending: HashMap<Hash, usize> = HashMap::new();
        for id in reachable.keys() {
            pending.insert(*id, 0);
        }
        for (id, commit) in &reachable {
            for parent in &commit.parents {
                if reachable.contains_key(parent) {
                    parents.entry(*id).or_default().push(*parent);
                    let count = pending.get_mut(parent).expect("parent must be pending");
                    *count += 1;
                }
            }
        }

        // Emit children before their parents, newest first within each wave.
        let mut ready: Vec<Hash> = pending
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut commits = Vec::new();
        while !ready.is_empty() {
            ready.sort_by_key(|id| {
                let commit = &reachable[id];
                (Reverse(commit.created_at), *id)
            });
            let id = ready.remove(0);
            let commit = reachable[&id].clone();
            commits.push(commit);
            if let Some(ancestors) = parents.get(&id) {
                for parent in ancestors {
                    let count = pending.get_mut(parent).expect("parent must be pending");
                    *count -= 1;
                    if *count == 0 {
                        ready.push(*parent);
                    }
                }
            }
        }

        if commits.len() != reachable.len() {
            return Err(Error::Config("commit history contains a cycle".to_string()));
        }
        Ok(commits)
    }

    pub fn create_branch(&mut self, name: &str) -> Result<BranchSummary> {
        let head = self.head_ref()?;
        let commit = self.db.ref_get(&head)?.ok_or(Error::NoCommits)?;
        let full = branch_ref(name)?;
        if self.db.ref_get(&full)?.is_some() {
            return Err(Error::BranchExists(name.to_string()));
        }
        self.db
            .transaction(|conn| db::set_ref(conn, &full, &commit))?;
        Ok(BranchSummary {
            name: short_branch(&full),
            commit,
        })
    }

    pub fn delete_branch(&mut self, name: &str) -> Result<()> {
        let full = branch_ref(name)?;
        let short = short_branch(&full);
        if self.head_ref()? == full {
            return Err(Error::CurrentBranch(short));
        }
        if self.db.ref_get(&full)?.is_none() {
            return Err(Error::BranchNotFound(short));
        }
        self.db.transaction(|conn| db::delete_ref(conn, &full))?;
        Ok(())
    }

    pub fn list_branches(&self) -> Result<Vec<(String, Hash)>> {
        let rows = self.db.list_refs("refs/heads/")?;
        Ok(rows
            .into_iter()
            .map(|(name, commit)| (short_branch(&name), commit))
            .collect())
    }

    /// Create a tag at `source`. A message makes the tag annotated; without one
    /// it stays lightweight. Both kinds live in `refs/tags/*` and travel through
    /// the Git bridge.
    pub fn create_tag(
        &mut self,
        name: &str,
        source: &str,
        message: Option<&str>,
    ) -> Result<TagSummary> {
        let name = name.strip_prefix("refs/tags/").unwrap_or(name).to_string();
        let full = tag_ref(&name)?;
        if self.db.ref_get(&full)?.is_some() {
            return Err(Error::Config(format!("tag {name} already exists")));
        }
        let commit = self.resolve_commit(source)?;
        let annotated = message.is_some();
        if let Some(message) = message {
            if message.trim().is_empty() {
                return Err(Error::Config(
                    "annotated tag message must not be empty".to_string(),
                ));
            }
        }
        let row = GitTagRow {
            name: full.clone(),
            annotated,
            tagger_name: annotated.then(|| self.author()),
            tagger_email: if annotated {
                std::env::var("VOLT_GIT_EMAIL").ok()
            } else {
                None
            },
            tagger_time: annotated.then(db::now_secs),
            message: message.map(str::to_string),
        };
        self.db.transaction(|conn| {
            db::set_ref(conn, &full, &commit)?;
            db::upsert_git_tag(conn, &row)?;
            Ok(())
        })?;
        Ok(TagSummary {
            name,
            commit,
            annotated,
        })
    }

    pub fn delete_tag(&mut self, name: &str) -> Result<()> {
        let name = name.strip_prefix("refs/tags/").unwrap_or(name);
        let full = tag_ref(name)?;
        if self.db.ref_get(&full)?.is_none() {
            return Err(Error::Config(format!("tag {name} not found")));
        }
        self.db.transaction(|conn| {
            db::delete_ref(conn, &full)?;
            db::delete_git_tag(conn, &full)?;
            Ok(())
        })?;
        Ok(())
    }

    pub fn list_tags(&self) -> Result<Vec<TagEntry>> {
        let mut tags = Vec::new();
        for (refname, commit) in self.db.list_refs("refs/tags/")? {
            let row = self.db.git_tag(&refname)?;
            let annotated = row.as_ref().is_some_and(|row| row.annotated);
            tags.push(TagEntry {
                name: short_tag(&refname),
                commit,
                annotated,
                message: row.and_then(|row| row.message),
            });
        }
        Ok(tags)
    }

    fn resolve_commit(&self, input: &str) -> Result<Hash> {
        if input == "HEAD" {
            return self.db.ref_get(&self.head_ref()?)?.ok_or(Error::NoCommits);
        }

        let named = if input.starts_with("refs/") {
            Some(input.to_string())
        } else {
            branch_ref(input).ok()
        };
        if let Some(name) = named {
            if let Some(commit) = self.db.ref_get(&name)? {
                return Ok(commit);
            }
        }
        if input.starts_with("refs/") {
            return Err(Error::CommitNotFound(input.to_string()));
        }
        // Tags are stored as refs too, so a bare tag name can address a commit.
        if let Some(commit) = self.db.ref_get(&format!("refs/tags/{input}"))? {
            return Ok(commit);
        }

        let needle = input.to_ascii_lowercase();
        if !needle.is_empty()
            && needle
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        {
            let matches: Vec<Hash> = self
                .db
                .commit_ids()?
                .into_iter()
                .filter(|id| hash::to_hex(id).starts_with(&needle))
                .collect();
            match matches.len() {
                1 => return Ok(matches[0]),
                0 => {}
                _ => return Err(Error::Config(format!("ambiguous commit prefix {input}"))),
            }
        }
        Err(Error::CommitNotFound(input.to_string()))
    }

    fn resolve_conflicts(&mut self, paths: &[RawPath]) -> Result<usize> {
        if self.db.merge_state()?.is_none() {
            return Ok(0);
        }
        let unique: HashSet<&RawPath> = paths.iter().collect();
        let mut resolved = 0;
        self.db.transaction(|conn| {
            for path in unique {
                resolved += db::delete_merge_conflict(conn, path)?;
                db::delete_merge_entries(conn, path)?;
            }
            Ok(())
        })?;
        Ok(resolved)
    }

    /// Distance from `start` to every reachable commit following all parents.
    fn ancestors(&self, start: &Hash) -> Result<HashMap<Hash, usize>> {
        let mut distances = HashMap::new();
        let mut queue = VecDeque::new();
        distances.insert(*start, 0);
        queue.push_back(*start);

        while let Some(id) = queue.pop_front() {
            let next = distances[&id] + 1;
            for parent in self.db.commit(&id)?.parents {
                if distances.insert(parent, next).is_none() {
                    queue.push_back(parent);
                }
            }
            if distances.len() > 10_000 {
                return Err(Error::Config(
                    "commit history is too long (possible cycle)".to_string(),
                ));
            }
        }
        Ok(distances)
    }

    /// Closest common ancestor: distance from HEAD first, then from the target,
    /// then newest commit and finally the ID for a deterministic tie-break.
    fn find_merge_base(&self, ours: &Hash, theirs: &Hash) -> Result<Option<Hash>> {
        let our_ancestors = self.ancestors(ours)?;
        let their_ancestors = self.ancestors(theirs)?;
        let mut ranked = Vec::new();
        for (id, our_distance) in our_ancestors {
            if let Some(their_distance) = their_ancestors.get(&id) {
                let commit = self.db.commit(&id)?;
                ranked.push((
                    our_distance,
                    *their_distance,
                    Reverse(commit.created_at),
                    id,
                ));
            }
        }
        ranked.sort();
        Ok(ranked.first().map(|entry| entry.3))
    }

    fn merge_stale(
        &self,
        wanted: &HashSet<&RawPath>,
        extra: &[&[EntryRow]],
    ) -> Result<Vec<RawPath>> {
        let mut paths: HashSet<RawPath> = self
            .db
            .list_entries()?
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        for group in extra {
            for entry in *group {
                paths.insert(entry.path.clone());
            }
        }
        Ok(paths
            .into_iter()
            .filter(|path| !wanted.contains(path))
            .collect())
    }

    /// Merge `source` into the current branch. Fast-forwards when possible;
    /// otherwise performs a three-way tree merge and records conflicts in SQL.
    pub fn merge(&mut self, source: &str, message: Option<&str>) -> Result<MergeSummary> {
        if self.db.merge_state()?.is_some() {
            return Err(Error::MergeInProgress);
        }
        if !self.status()?.is_clean() {
            return Err(Error::DirtyWorktree);
        }
        self.clear_merge_stages()?;

        let theirs = self.resolve_commit(source)?;
        let head_ref = self.head_ref()?;
        let ours = self.db.ref_get(&head_ref)?.ok_or(Error::NoCommits)?;
        if ours == theirs {
            return Ok(MergeSummary {
                outcome: MergeOutcome::UpToDate,
                source: source.to_string(),
                commit: ours,
                parents: vec![ours],
                entries: self.db.list_entries()?.len(),
                applied: ApplySummary::default(),
                conflicts: Vec::new(),
                message: String::new(),
            });
        }

        if self.ancestors(&theirs)?.contains_key(&ours) {
            let commit = self.db.commit(&theirs)?;
            let entries = self.db.tree_entries(&commit.tree_id)?;
            let wanted: HashSet<&RawPath> = entries.iter().map(|entry| &entry.path).collect();
            let stale = self.merge_stale(&wanted, &[&entries])?;
            let applied = self.apply_tree(&entries, &stale)?;
            self.db
                .transaction(|conn| db::set_ref(conn, &head_ref, &theirs))?;
            return Ok(MergeSummary {
                outcome: MergeOutcome::FastForward,
                source: source.to_string(),
                commit: theirs,
                parents: vec![theirs],
                entries: entries.len(),
                applied,
                conflicts: Vec::new(),
                message: String::new(),
            });
        }

        if self.ancestors(&ours)?.contains_key(&theirs) {
            return Ok(MergeSummary {
                outcome: MergeOutcome::UpToDate,
                source: source.to_string(),
                commit: ours,
                parents: vec![ours],
                entries: self.db.list_entries()?.len(),
                applied: ApplySummary::default(),
                conflicts: Vec::new(),
                message: String::new(),
            });
        }

        let base = self
            .find_merge_base(&ours, &theirs)?
            .ok_or_else(|| Error::NoMergeBase(source.to_string()))?;
        let base_entries = self.db.tree_entries(&self.db.commit(&base)?.tree_id)?;
        let our_entries = self.db.tree_entries(&self.db.commit(&ours)?.tree_id)?;
        let their_entries = self.db.tree_entries(&self.db.commit(&theirs)?.tree_id)?;
        let merged = history::merge_trees(&base_entries, &our_entries, &their_entries)?;

        let message = match message {
            Some(text) if !text.trim().is_empty() => text.to_string(),
            Some(_) => {
                return Err(Error::Config("merge message must not be empty".to_string()));
            }
            None => format!("Merge {source} into {}", self.current_branch()?),
        };

        if merged.conflicts.is_empty() {
            let wanted: HashSet<&RawPath> =
                merged.entries.iter().map(|entry| &entry.path).collect();
            let stale = self.merge_stale(&wanted, &[&our_entries, &their_entries])?;
            let applied = self.apply_tree(&merged.entries, &stale)?;
            let tree = history::tree_hash(&merged.entries)?;
            let author = self.author();
            let created_at = db::now_secs();
            let parents = vec![ours, theirs];
            let id = history::commit_hash_parents(&parents, &tree, &message, &author, created_at);
            let commit = CommitRow {
                id,
                parent: Some(ours),
                parents: parents.clone(),
                tree_id: tree,
                message: message.clone(),
                author,
                created_at,
            };
            self.db.transaction(|conn| {
                db::insert_tree(conn, &commit.tree_id, &merged.entries)?;
                db::insert_commit(conn, &commit)?;
                db::set_ref(conn, &head_ref, &commit.id)?;
                Ok(())
            })?;
            return Ok(MergeSummary {
                outcome: MergeOutcome::Clean,
                source: source.to_string(),
                commit: id,
                parents,
                entries: merged.entries.len(),
                applied,
                conflicts: Vec::new(),
                message: message.clone(),
            });
        }

        let base_map: HashMap<&RawPath, &EntryRow> = base_entries
            .iter()
            .map(|entry| (&entry.path, entry))
            .collect();
        let our_map: HashMap<&RawPath, &EntryRow> = our_entries
            .iter()
            .map(|entry| (&entry.path, entry))
            .collect();
        let their_map: HashMap<&RawPath, &EntryRow> = their_entries
            .iter()
            .map(|entry| (&entry.path, entry))
            .collect();

        let mut working = merged.entries.clone();
        for conflict in &merged.conflicts {
            if let Some(entry) = our_map.get(&conflict.path) {
                working.push((*entry).clone());
            }
        }
        working.sort_by(|left, right| left.path.cmp(&right.path));
        working.dedup_by(|left, right| left.path == right.path);

        let wanted: HashSet<&RawPath> = working.iter().map(|entry| &entry.path).collect();
        let stale = self.merge_stale(&wanted, &[&our_entries, &their_entries])?;
        let applied = self.apply_tree(&working, &stale)?;

        let state = MergeState {
            ours,
            theirs,
            base,
            message: message.clone(),
            created_at: db::now_secs(),
        };
        self.db.transaction(|conn| {
            db::insert_merge_state(conn, &state)?;
            for conflict in &merged.conflicts {
                db::insert_merge_conflict(conn, &conflict.path, &conflict.reason())?;
                for (side, map) in [(0u8, &base_map), (1, &our_map), (2, &their_map)] {
                    if let Some(entry) = map.get(&conflict.path) {
                        db::insert_merge_entry(conn, &conflict.path, side, entry)?;
                    }
                }
            }
            Ok(())
        })?;

        Ok(MergeSummary {
            outcome: MergeOutcome::Conflicts,
            source: source.to_string(),
            commit: ours,
            parents: vec![ours, theirs],
            entries: working.len(),
            applied,
            conflicts: merged
                .conflicts
                .into_iter()
                .map(|conflict| {
                    let reason = conflict.reason();
                    Conflict {
                        path: conflict.path,
                        reason,
                    }
                })
                .collect(),
            message,
        })
    }

    /// Unresolved paths of the current merge, if any.
    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        Ok(self
            .db
            .merge_conflicts()?
            .into_iter()
            .map(|(path, reason)| Conflict { path, reason })
            .collect())
    }

    /// Choose one side for the listed conflicted paths and stage it immediately.
    pub fn resolve(&mut self, side: ResolveSide, paths: &[PathBuf]) -> Result<ResolveSummary> {
        if self.db.merge_state()?.is_none() {
            return Err(Error::NoMergeInProgress);
        }
        let conflicted: HashSet<RawPath> =
            self.conflicts()?.into_iter().map(|row| row.path).collect();
        let mut targets = Vec::new();
        for path in paths {
            let normalized = worktree::normalize(&path.to_string_lossy())?;
            if !conflicted.contains(&normalized) {
                return Err(Error::PathNotConflicted(normalized.display()));
            }
            if !targets.contains(&normalized) {
                targets.push(normalized);
            }
        }
        self.resolve_paths(side, &targets)
    }

    /// Choose one side for every conflicted path.
    pub fn resolve_all(&mut self, side: ResolveSide) -> Result<ResolveSummary> {
        if self.db.merge_state()?.is_none() {
            return Err(Error::NoMergeInProgress);
        }
        let targets: Vec<RawPath> = self.conflicts()?.into_iter().map(|row| row.path).collect();
        self.resolve_paths(side, &targets)
    }

    fn resolve_paths(&mut self, side: ResolveSide, paths: &[RawPath]) -> Result<ResolveSummary> {
        let side_id = match side {
            ResolveSide::Ours => 1u8,
            ResolveSide::Theirs => 2u8,
        };
        let mut summary = ResolveSummary::default();
        for path in paths {
            match self.db.merge_entry(path, side_id)? {
                Some(entry) => {
                    self.apply_tree(std::slice::from_ref(&entry), &[])?;
                }
                None => {
                    // The chosen side deleted the path: drop it from index and worktree.
                    self.apply_tree(&[], std::slice::from_ref(path))?;
                    summary.removed += 1;
                }
            }
            summary.resolved += self.resolve_conflicts(std::slice::from_ref(path))?;
        }
        Ok(summary)
    }

    /// Optional diagnostic copies of each conflict's three sides, kept inside `.volt`.
    pub fn write_merge_stages(&self) -> Result<usize> {
        if self.db.merge_state()?.is_none() {
            return Err(Error::NoMergeInProgress);
        }
        let root = self.volt_dir.join("conflicts");
        if root.exists() {
            fs::remove_dir_all(&root)?;
        }
        fs::create_dir_all(&root)?;

        let mut written = 0;
        for (path, _) in self.db.merge_conflicts()? {
            let parent = match path.parent() {
                Some(parent) => worktree::absolute(&root, &parent)?,
                None => root.clone(),
            };
            fs::create_dir_all(&parent)?;
            let file_name = path.file_name().to_vec();
            for (label, side) in [("base", 0u8), ("ours", 1), ("theirs", 2)] {
                let Some(entry) = self.db.merge_entry(&path, side)? else {
                    continue;
                };
                let data = match entry.kind.as_str() {
                    "file" => self.read_file(&entry)?,
                    "symlink" => entry
                        .symlink_target
                        .clone()
                        .unwrap_or_default()
                        .into_bytes(),
                    _ => continue,
                };
                let mut name = file_name.clone();
                name.extend_from_slice(format!(".{label}").as_bytes());
                let name =
                    RawPath::from_bytes(name).map_err(|_| Error::InvalidPath(path.display()))?;
                fs::write(parent.join(name.to_os_string()), data)?;
                written += 1;
            }
        }
        Ok(written)
    }

    fn clear_merge_stages(&self) -> Result<()> {
        let root = self.volt_dir.join("conflicts");
        if root.exists() {
            fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    /// Commit the fully staged result of a conflicted merge.
    pub fn merge_continue(&mut self, message: Option<&str>) -> Result<MergeSummary> {
        let state = self.db.merge_state()?.ok_or(Error::NoMergeInProgress)?;
        let conflicts = self.conflicts()?;
        if !conflicts.is_empty() {
            return Err(Error::UnresolvedConflicts(conflicts.len()));
        }

        let message = match message {
            Some(text) if !text.trim().is_empty() => text.to_string(),
            Some(_) => {
                return Err(Error::Config("merge message must not be empty".to_string()));
            }
            None => state.message.clone(),
        };
        let entries = self.db.list_entries()?;
        let tree = history::tree_hash(&entries)?;
        let author = self.author();
        let created_at = db::now_secs();
        let parents = vec![state.ours, state.theirs];
        let id = history::commit_hash_parents(&parents, &tree, &message, &author, created_at);
        let commit = CommitRow {
            id,
            parent: Some(state.ours),
            parents: parents.clone(),
            tree_id: tree,
            message: message.clone(),
            author,
            created_at,
        };
        let head_ref = self.head_ref()?;
        self.db.transaction(|conn| {
            db::insert_tree(conn, &commit.tree_id, &entries)?;
            db::insert_commit(conn, &commit)?;
            db::set_ref(conn, &head_ref, &commit.id)?;
            db::clear_merge(conn)?;
            Ok(())
        })?;
        self.clear_merge_stages()?;

        Ok(MergeSummary {
            outcome: MergeOutcome::Clean,
            source: "MERGE_HEAD".to_string(),
            commit: id,
            parents,
            entries: entries.len(),
            applied: ApplySummary::default(),
            conflicts: Vec::new(),
            message,
        })
    }

    /// Discard merge state and restore the index/worktree to HEAD.
    pub fn merge_abort(&mut self) -> Result<MergeSummary> {
        let state = self.db.merge_state()?.ok_or(Error::NoMergeInProgress)?;
        let head_commit = self.db.commit(&state.ours)?;
        let entries = self.db.tree_entries(&head_commit.tree_id)?;
        let wanted: HashSet<&RawPath> = entries.iter().map(|entry| &entry.path).collect();
        let stale = self.merge_stale(&wanted, &[&entries])?;
        let applied = self.apply_tree(&entries, &stale)?;
        self.db.transaction(|conn| db::clear_merge(conn))?;
        self.clear_merge_stages()?;

        Ok(MergeSummary {
            outcome: MergeOutcome::Aborted,
            source: "HEAD".to_string(),
            commit: state.ours,
            parents: Vec::new(),
            entries: entries.len(),
            applied,
            conflicts: Vec::new(),
            message: String::new(),
        })
    }

    fn author(&self) -> String {
        std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "volt".to_string())
    }

    /// Switch HEAD to a branch and make the tree its new index/worktree state.
    pub fn checkout(&mut self, name: &str) -> Result<CheckoutSummary> {
        if self.db.merge_state()?.is_some() {
            return Err(Error::MergeInProgress);
        }
        let full = branch_ref(name)?;
        let short = short_branch(&full);
        let commit = self
            .db
            .ref_get(&full)?
            .ok_or_else(|| Error::BranchNotFound(short.clone()))?;
        if !self.status()?.is_clean() {
            return Err(Error::DirtyWorktree);
        }

        let tree = self.db.commit(&commit)?.tree_id;
        let entries = self.db.tree_entries(&tree)?;
        let wanted: HashSet<&RawPath> = entries.iter().map(|entry| &entry.path).collect();
        let stale: Vec<RawPath> = self
            .db
            .list_entries()?
            .into_iter()
            .map(|entry| entry.path)
            .filter(|path| !wanted.contains(path))
            .collect();
        let applied = self.apply_tree(&entries, &stale)?;

        let old_head = self.head_ref()?;
        self.db
            .transaction(|conn| db::set_ref(conn, &full, &commit))?;
        if let Err(error) = self.set_head_ref(&full) {
            let _ = self.set_head_ref(&old_head);
            return Err(error);
        }

        Ok(CheckoutSummary {
            branch: short,
            commit,
            applied,
        })
    }

    /// Restore paths (or the whole tracked tree) from a commit/branch.
    /// Local changes must be discarded explicitly with `force`.
    pub fn restore(
        &mut self,
        source: &str,
        paths: &[String],
        force: bool,
    ) -> Result<RestoreSummary> {
        let commit = self.resolve_commit(source)?;
        let tree = self.db.commit(&commit)?.tree_id;
        let all = self.db.tree_entries(&tree)?;
        let index = self.db.list_entries()?;
        let tracked: HashSet<&RawPath> = all
            .iter()
            .chain(index.iter())
            .map(|entry| &entry.path)
            .collect();

        let mut selected: HashSet<RawPath> = HashSet::new();
        let mut targets: Vec<EntryRow> = Vec::new();
        if paths.is_empty() {
            selected.extend(all.iter().map(|entry| entry.path.clone()));
            selected.extend(index.iter().map(|entry| entry.path.clone()));
            targets = all.clone();
        } else {
            for input in paths {
                let path = worktree::normalize(input)?;
                let matching: Vec<EntryRow> = all
                    .iter()
                    .filter(|entry| entry.path == path || entry.path.starts_with(&path))
                    .cloned()
                    .collect();
                if matching.is_empty() {
                    return Err(Error::PathNotInCommit(path.display()));
                }
                for entry in matching {
                    selected.insert(entry.path.clone());
                    targets.push(entry);
                }
            }
        }
        targets.sort_by(|left, right| left.path.cmp(&right.path));
        targets.dedup_by(|left, right| left.path == right.path);

        if !force {
            let indexed: Vec<EntryRow> = index
                .iter()
                .filter(|entry| selected.contains(&entry.path))
                .cloned()
                .collect();
            let ignores = VoltIgnore::load(&self.root)?;
            let working: Vec<EntryRow> = self
                .scan_worktree(&ignores, &tracked)?
                .into_iter()
                .filter(|entry| selected.contains(&entry.path))
                .collect();
            if !history::compare(&targets, &indexed)?.is_empty()
                || !history::compare(&targets, &working)?.is_empty()
            {
                return Err(Error::DirtyWorktree);
            }
        }

        let stale: Vec<RawPath> = selected
            .iter()
            .filter(|path| !targets.iter().any(|entry| &entry.path == *path))
            .cloned()
            .collect();
        let applied = self.apply_tree(&targets, &stale)?;
        Ok(RestoreSummary {
            source: source.to_string(),
            commit,
            applied,
        })
    }

    fn apply_tree(&mut self, targets: &[EntryRow], stale: &[RawPath]) -> Result<ApplySummary> {
        let mut summary = ApplySummary::default();

        let mut stale_paths = Vec::new();
        for path in stale {
            let clean = path.clone();
            stale_paths.push((clean.clone(), worktree::absolute(&self.root, &clean)?));
        }
        stale_paths.sort_by(|left, right| {
            right
                .0
                .depth()
                .cmp(&left.0.depth())
                .then_with(|| right.0.cmp(&left.0))
        });
        for (_, abs) in &stale_paths {
            if worktree::remove(&self.root, abs)? {
                summary.removed += 1;
            }
        }

        let mut ordered: Vec<&EntryRow> = targets.iter().collect();
        ordered.sort_by(|left, right| {
            left.path
                .depth()
                .cmp(&right.path.depth())
                .then_with(|| left.path.cmp(&right.path))
        });

        for entry in &ordered {
            if entry.kind == "dir" {
                let path = worktree::absolute(&self.root, &entry.path)?;
                fs::create_dir_all(path)?;
            }
        }

        for entry in &ordered {
            if entry.kind == "dir" {
                continue;
            }
            let path = worktree::absolute(&self.root, &entry.path)?;
            match entry.kind.as_str() {
                "file" => {
                    let data = self.read_file(entry)?;
                    worktree::write_file(&self.root, &path, &data)?;
                }
                "symlink" => {
                    let target = entry.symlink_target.as_deref().ok_or_else(|| {
                        Error::Integrity(format!("symlink {} has no target", entry.path))
                    })?;
                    worktree::create_symlink(&self.root, &path, target)?;
                }
                "gitlink" => {
                    // Git materializes a submodule as an empty directory; the
                    // submodule checkout itself is managed outside Volt.
                    worktree::remove(&self.root, &path)?;
                    fs::create_dir_all(&path)?;
                    summary.restored += 1;
                    continue;
                }
                other => return Err(Error::Config(format!("unknown entry kind {other}"))),
            }
            if worktree::apply_metadata(&path, entry)? > 0 {
                summary.metadata_skipped += 1;
            }
            summary.restored += 1;
        }

        // Directory mtimes are set last: creating children would otherwise change them.
        let mut dirs: Vec<&EntryRow> = ordered
            .iter()
            .copied()
            .filter(|entry| entry.kind == "dir")
            .collect();
        dirs.sort_by(|left, right| {
            right
                .path
                .depth()
                .cmp(&left.path.depth())
                .then_with(|| right.path.cmp(&left.path))
        });
        for entry in dirs {
            let path = worktree::absolute(&self.root, &entry.path)?;
            if worktree::apply_metadata(&path, entry)? > 0 {
                summary.metadata_skipped += 1;
            }
            summary.restored += 1;
        }

        self.db.transaction(|conn| {
            for path in &stale_paths {
                db::delete_entry(conn, &path.0)?;
            }
            for entry in targets {
                db::upsert_entry_row(conn, entry)?;
            }
            Ok(())
        })?;

        Ok(summary)
    }

    pub fn status(&self) -> Result<StatusReport> {
        let head = self.head_entries()?;
        let index = self.db.list_entries()?;
        let conflicts = self.conflicts()?;
        let conflict_paths: HashSet<&RawPath> =
            conflicts.iter().map(|conflict| &conflict.path).collect();
        let staged = history::compare(&head, &index)?
            .into_iter()
            .filter(|change| !conflict_paths.contains(&change.path))
            .collect();

        let tracked: HashSet<&RawPath> = head
            .iter()
            .chain(index.iter())
            .map(|entry| &entry.path)
            .collect();
        let ignores = VoltIgnore::load(&self.root)?;
        let worktree = self.scan_worktree(&ignores, &tracked)?;
        let before: Vec<EntryRow> = index
            .iter()
            .filter(|entry| tracked.contains(&entry.path))
            .cloned()
            .collect();
        let after: Vec<EntryRow> = worktree
            .iter()
            .filter(|entry| tracked.contains(&entry.path))
            .cloned()
            .collect();
        let unstaged = history::compare(&before, &after)?
            .into_iter()
            .filter(|change| !conflict_paths.contains(&change.path))
            .collect();
        let untracked = worktree
            .iter()
            .filter(|entry| {
                !tracked.contains(&entry.path)
                    && !conflict_paths.contains(&entry.path)
                    && entry.kind != "dir"
            })
            .map(|entry| entry.path.clone())
            .collect();

        Ok(StatusReport {
            staged,
            unstaged,
            untracked,
            conflicts,
        })
    }

    /// By default compare HEAD with the worktree; `--staged` compares HEAD with the index.
    pub fn diff(&self, staged: bool) -> Result<Vec<Change>> {
        let head = self.head_entries()?;
        if staged {
            return history::compare(&head, &self.db.list_entries()?);
        }

        let index = self.db.list_entries()?;
        let tracked: HashSet<&RawPath> = head
            .iter()
            .chain(index.iter())
            .map(|entry| &entry.path)
            .collect();
        let ignores = VoltIgnore::load(&self.root)?;
        let worktree = self.scan_worktree(&ignores, &tracked)?;
        let current: Vec<EntryRow> = worktree
            .into_iter()
            .filter(|entry| tracked.contains(&entry.path))
            .collect();
        history::compare(&head, &current)
    }

    pub fn inspect_file(&self, path: &Path) -> Result<(Hash, usize, u64)> {
        let abs = self.absolutize(path);
        if metadata::capture(&abs)?.kind != Kind::File {
            return Err(Error::UnsupportedKind(abs));
        }
        self.content_id(&abs)
    }

    /// Export a Volt commit and all of its ancestors into a bare Git
    /// repository. Content, paths, the executable bit and symlinks become Git
    /// objects; the full metadata snapshot (mode, uid/gid, mtime, xattrs,
    /// Windows attributes) travels in `refs/notes/volt`.
    pub fn git_export(
        &mut self,
        destination: &Path,
        source: &str,
        branch: Option<&str>,
        email: Option<&str>,
    ) -> Result<GitExportSummary> {
        if destination.exists() && fs::read_dir(destination)?.next().is_some() {
            return Err(Error::AlreadyExists(destination.to_path_buf()));
        }
        let start = self.resolve_commit(source)?;
        let branch = match branch {
            Some(name) => name.to_string(),
            None if source == "HEAD" => self.current_branch()?,
            None if source.starts_with("refs/heads/") => short_branch(source),
            None => source.to_string(),
        };
        validate_git_branch(&branch)?;
        let git = GitRepo::init(destination, &branch)?;
        let order = self.git_collect_commits(&start)?;
        let email = git_email(email);
        let mut mappings: Vec<(&'static str, Hash, Sha, String)> = Vec::new();
        let mut commit_shas: HashMap<Hash, Sha> = HashMap::new();
        let mut objects = 0usize;
        let mut bytes = 0u64;
        let mut notes = NotesWriter::new(&git);
        let mut notes_ident: Option<Ident> = None;

        for volt_id in &order {
            let commit = self.db.commit(volt_id)?;
            let rows = self.db.tree_entries(&commit.tree_id)?;
            let root = Self::git_tree(&rows)?;
            let tree_sha = self.git_write_node(
                &git,
                &root,
                &commit.tree_id,
                &[],
                &mut mappings,
                &mut objects,
                &mut bytes,
            )?;
            let mut parents = Vec::with_capacity(commit.parents.len());
            for parent in &commit.parents {
                let sha = match commit_shas.get(parent).copied() {
                    Some(sha) => sha,
                    None => self.db.git_mapping("commit", parent, "")?.ok_or_else(|| {
                        Error::Git(format!(
                            "no Git mapping for parent {}",
                            hash::to_hex(parent)
                        ))
                    })?,
                };
                parents.push(sha);
            }
            let ident = Ident {
                name: commit.author.clone(),
                email: email.clone(),
                timestamp: commit.created_at,
            };
            let sha = git.write_commit(&tree_sha, &parents, &ident, &ident, &commit.message)?;
            notes.record(&sha, &rows)?;
            notes_ident = Some(ident);
            objects += 1;
            bytes += commit.message.len() as u64 + 256;
            mappings.push(("commit", *volt_id, sha, String::new()));
            commit_shas.insert(*volt_id, sha);
        }

        let volt_commit = *order.last().ok_or(Error::NoCommits)?;
        let git_sha = commit_shas
            .get(&volt_commit)
            .copied()
            .ok_or_else(|| Error::Git("exported commit has no Git mapping".to_string()))?;
        self.db.transaction(|conn| {
            for (kind, id, sha, context) in &mappings {
                db::upsert_git_mapping(conn, kind, id, sha, context)?;
            }
            Ok(())
        })?;
        git.set_ref(&format!("refs/heads/{branch}"), &git_sha)?;
        if let Some(ident) = notes_ident.as_ref() {
            notes.finish(ident)?;
        }

        // Tags travel with the exported history. Tags pointing outside it are
        // skipped rather than failing the whole export.
        let mut tags = 0usize;
        for (refname, volt_target) in self.db.list_refs("refs/tags/")? {
            let Some(target_sha) = commit_shas.get(&volt_target).copied() else {
                continue;
            };
            let Some(short) = refname.strip_prefix("refs/tags/") else {
                continue;
            };
            let row = self.db.git_tag(&refname)?;
            let tag_sha = match row {
                Some(row) if row.annotated => {
                    let tagger = match (row.tagger_name, row.tagger_time) {
                        (Some(name), Some(timestamp)) => Some(Ident {
                            name,
                            email: row
                                .tagger_email
                                .filter(|email| !email.is_empty())
                                .unwrap_or_else(|| email.clone()),
                            timestamp,
                        }),
                        _ => None,
                    };
                    git.write_tag(
                        &target_sha,
                        "commit",
                        short,
                        tagger.as_ref(),
                        row.message.as_deref().unwrap_or_default(),
                    )?
                }
                _ => target_sha,
            };
            git.set_ref(&refname, &tag_sha)?;
            tags += 1;
        }

        Ok(GitExportSummary {
            commits: order.len(),
            objects,
            bytes,
            branch,
            git_sha,
            volt_commit,
            metadata: !notes.is_empty(),
            tags,
        })
    }

    /// Import a Git commit and its ancestors into a new Volt repository. Every
    /// imported commit receives fresh Volt IDs. When `refs/notes/volt` covers
    /// the imported history, the full metadata snapshot is restored and the
    /// bridge is lossless; otherwise the repository falls back to neutral
    /// metadata. The Git SHA-1s are kept only in the separate `git_sha_map`.
    pub fn git_import(
        source: &Path,
        destination: &Path,
        reference: &str,
        branch: Option<&str>,
        email: Option<&str>,
    ) -> Result<GitImportSummary> {
        if destination.exists() {
            return Err(Error::AlreadyExists(destination.to_path_buf()));
        }
        let _ = email; // Git authors are already carried in commit objects.
        let git = GitRepo::open(source)?;
        let tip = git.resolve_ref(reference)?;
        let branch = git_branch_name(&git, reference, branch)?;
        let order = Self::git_collect_git_commits(&git, &tip)?;
        let notes = git_bridge::read_notes(&git)?;
        // Partial notes would mix lossless and neutral commits in one repo.
        // Only enable metadata tracking when every imported commit is covered.
        let full_metadata = notes
            .as_ref()
            .is_some_and(|map| order.iter().all(|sha| map.contains_key(sha)));
        let mut repo = Repo::init(destination)?;
        // Without notes Git cannot carry these fields, so the imported
        // repository stops tracking them. Otherwise the freshly materialized
        // worktree would look dirty immediately after import.
        repo.config.metadata.track_uid_gid = full_metadata;
        repo.config.metadata.track_mtime = full_metadata;
        repo.config.metadata.track_xattrs = full_metadata;
        fs::write(
            repo.volt_dir.join(crate::config::CONFIG_FILE),
            repo.config.to_toml()?,
        )?;
        let mut by_git: HashMap<Sha, Hash> = HashMap::new();
        let mut summary = GitImportSummary {
            commits: 0,
            files: 0,
            symlinks: 0,
            dirs: 0,
            branch: branch.clone(),
            git_sha: tip,
            volt_commit: [0; 32],
            metadata: full_metadata,
            tags: 0,
        };

        for sha in &order {
            let data = git.read_commit(sha)?;
            let mut imported = Vec::new();
            Self::git_read_tree_recursive(&git, &data.tree, &[], &mut imported)?;
            summary.files += imported
                .iter()
                .filter(|entry| !entry.is_dir() && !entry.is_symlink() && !entry.is_gitlink())
                .count();
            summary.symlinks += imported.iter().filter(|entry| entry.is_symlink()).count();
            summary.dirs += imported.iter().filter(|entry| entry.is_dir()).count();
            Self::git_materialize(&repo, &git, &imported)?;
            Self::git_sync_gitlinks(&mut repo, &imported)?;
            if full_metadata {
                if let Some(metadata) = notes.as_ref().and_then(|map| map.get(sha)) {
                    Self::git_apply_bridge_metadata(&repo, metadata)?;
                }
            } else {
                repo.add_all()?;
                Self::git_neutralize(&mut repo, &imported)?;
                // Restage so the commit records the metadata the platform can
                // actually represent. On Windows that means directory modes
                // and the executable bit from Git cannot make a fresh import
                // dirty.
            }
            repo.add_all()?;
            let staged = repo.list_entries()?;

            let parents = data
                .parents
                .iter()
                .filter_map(|parent| by_git.get(parent).copied())
                .collect::<Vec<_>>();
            let tree = history::tree_hash(&staged)?;
            let author_name = if data.author.name.trim().is_empty() {
                "volt".to_string()
            } else {
                data.author.name.clone()
            };
            let id = history::commit_hash_imported(
                &parents,
                &tree,
                &data.message,
                &author_name,
                data.committer.timestamp,
            );
            let commit = CommitRow {
                id,
                parent: parents.first().copied(),
                parents,
                tree_id: tree,
                message: data.message.clone(),
                author: author_name,
                created_at: data.committer.timestamp,
            };

            let mut mappings: Vec<(&'static str, Hash, Sha, String)> = vec![
                ("commit", id, *sha, String::new()),
                ("commit", id, *sha, branch.clone()),
                ("tree", tree, data.tree, String::new()),
            ];
            for entry in &imported {
                if entry.is_dir() {
                    mappings.push(("tree", tree, entry.sha, entry.path.display()));
                }
            }
            for row in &staged {
                if row.kind != "file" {
                    continue;
                }
                let file_id = hash_from_blob(row.file_id.as_deref(), &row.path)?;
                let source = imported
                    .iter()
                    .find(|entry| entry.path == row.path && !entry.is_dir())
                    .ok_or_else(|| Error::Git(format!("no Git blob for {}", row.path)))?;
                mappings.push(("blob", file_id, source.sha, String::new()));
            }

            repo.db.transaction(|conn| {
                db::insert_tree(conn, &commit.tree_id, &staged)?;
                db::insert_commit(conn, &commit)?;
                db::set_ref(conn, &format!("refs/heads/{branch}"), &commit.id)?;
                for (kind, volt_id, git_sha, context) in &mappings {
                    db::upsert_git_mapping(conn, kind, volt_id, git_sha, context)?;
                }
                Ok(())
            })?;
            by_git.insert(*sha, id);
            summary.volt_commit = id;
            summary.commits += 1;
        }
        repo.set_head_ref(&format!("refs/heads/{branch}"))?;
        summary.tags = Self::git_import_tags(&mut repo, &git, &by_git)?;
        Ok(summary)
    }

    /// Import tags whose target commit is part of the imported history. Annotated
    /// tags keep their tagger and message in `git_tags`; lightweight tags only get
    /// a ref. Nested tags are flattened to their commit target, and tags pointing
    /// at trees, blobs or commits outside the imported history are skipped.
    fn git_import_tags(
        repo: &mut Repo,
        git: &GitRepo,
        by_git: &HashMap<Sha, Hash>,
    ) -> Result<usize> {
        let mut imported = 0usize;
        for (refname, tip) in git.list_refs("refs/tags/")? {
            if refname.strip_prefix("refs/tags/").is_none_or(str::is_empty) {
                continue;
            }
            let mut current = tip;
            let mut annotation: Option<GitTagData> = None;
            let mut target_kind = "commit".to_string();
            for _ in 0..16 {
                match git.read_tag(&current) {
                    Ok(tag) => {
                        let kind = tag.kind.clone();
                        current = tag.object;
                        if annotation.is_none() {
                            annotation = Some(tag);
                        }
                        if kind == "tag" {
                            continue;
                        }
                        target_kind = kind;
                        break;
                    }
                    // A lightweight tag ref points straight at the object.
                    Err(_) => break,
                }
            }
            if target_kind != "commit" {
                continue;
            }
            let Some(volt_target) = by_git.get(&current).copied() else {
                continue;
            };
            let row = match annotation {
                Some(tag) => GitTagRow {
                    name: refname.clone(),
                    annotated: true,
                    tagger_name: tag.tagger.as_ref().map(|ident| ident.name.clone()),
                    tagger_email: tag.tagger.as_ref().map(|ident| ident.email.clone()),
                    tagger_time: tag.tagger.as_ref().map(|ident| ident.timestamp),
                    message: Some(tag.message),
                },
                None => GitTagRow {
                    name: refname.clone(),
                    annotated: false,
                    tagger_name: None,
                    tagger_email: None,
                    tagger_time: None,
                    message: None,
                },
            };
            repo.db.transaction(|conn| {
                db::set_ref(conn, &refname, &volt_target)?;
                db::upsert_git_tag(conn, &row)?;
                Ok(())
            })?;
            imported += 1;
        }
        Ok(imported)
    }

    /// Open an empty initialized repository for import, or create a new one.
    /// Existing repositories are accepted only when they have no commits, no
    /// staged entries and no worktree files besides `.volt`.
    fn git_fetch_repo(destination: &Path) -> Result<Self> {
        let volt_dir = destination.join(layout::VOLT_DIR);
        if volt_dir.exists() {
            let repo = Self::discover(destination)?;
            if !repo.db.list_refs("")?.is_empty() || !repo.list_entries()?.is_empty() {
                return Err(Error::AlreadyExists(volt_dir));
            }
            for item in WalkDir::new(destination).min_depth(1).max_depth(1) {
                let item = item.map_err(|error| Error::Walk(error.to_string()))?;
                if item.file_name().to_string_lossy() == layout::VOLT_DIR {
                    continue;
                }
                return Err(Error::DestinationNotEmpty(destination.to_path_buf()));
            }
            return Ok(repo);
        }
        if destination.exists()
            && (!destination.is_dir() || fs::read_dir(destination)?.next().is_some())
        {
            return Err(Error::DestinationNotEmpty(destination.to_path_buf()));
        }
        Self::init(destination)
    }

    /// Fetch one commit snapshot from GitHub and convert it into a native Volt
    /// repository. This is intentionally snapshot-only: GitHub archives do not
    /// carry Git history, so the imported commit has no parents. The original
    /// SHA is kept in `git_sha_map`, never in the Volt commit ID.
    pub fn git_fetch(
        source: &str,
        destination: &Path,
        reference: Option<&str>,
        branch: Option<&str>,
        token: Option<&str>,
    ) -> Result<GitImportSummary> {
        let mut repo = Self::git_fetch_repo(destination)?;
        let target = git_remote::parse(source)?
            .ok_or_else(|| Error::Git(format!("not a GitHub repository URL: {source}")))?;
        let remote = git_remote::resolve(&target, reference, token)?;
        let git_sha = crate::git::from_hex(&remote.sha)?;

        let branch = match branch {
            Some(name) => {
                validate_git_branch(name)?;
                name.to_string()
            }
            None => {
                let candidate = if crate::git::from_hex(&remote.used_ref).is_ok() {
                    &remote.default_branch
                } else {
                    &remote.used_ref
                };
                validate_git_branch(candidate)?;
                candidate.clone()
            }
        };

        repo.config.metadata.track_uid_gid = false;
        repo.config.metadata.track_mtime = false;
        repo.config.metadata.track_xattrs = false;
        fs::write(repo.volt_dir.join(CONFIG_FILE), repo.config.to_toml()?)?;

        let response = git_remote::open_archive(&target, &remote.sha, token)?;
        let decoder = GzDecoder::new(response.into_reader());
        let mut archive = Archive::new(decoder);
        let mut imported = Vec::new();

        for item in archive.entries()? {
            let mut entry = item?;
            let source_path = entry.path()?.into_owned();
            let components: Vec<_> = source_path.components().collect();
            // GitHub archives wrap everything in `<repo>-<sha>/`.
            if components.len() <= 1 {
                continue;
            }
            let relative: PathBuf = components[1..]
                .iter()
                .map(|part| part.as_os_str())
                .collect();
            if relative.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            }) {
                return Err(Error::InvalidPath(relative.display().to_string()));
            }
            let relative = RawPath::from_worktree(&relative)?;
            let absolute = worktree::absolute(&repo.root, &relative)?;
            let header = entry.header();
            let entry_type = header.entry_type();
            let raw_mode = header.mode().unwrap_or(0o100_644);

            let mode = if entry_type.is_dir() {
                fs::create_dir_all(&absolute)?;
                0o40000
            } else if entry_type.is_symlink() {
                if let Some(parent) = absolute.parent() {
                    fs::create_dir_all(parent)?;
                }
                worktree::remove(&repo.root, &absolute)?;
                entry.unpack(&absolute)?;
                0o120000
            } else if entry_type.is_file() {
                if let Some(parent) = absolute.parent() {
                    fs::create_dir_all(parent)?;
                }
                worktree::remove(&repo.root, &absolute)?;
                entry.unpack(&absolute)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let permissions = if raw_mode & 0o111 == 0 { 0o644 } else { 0o755 };
                    fs::set_permissions(&absolute, fs::Permissions::from_mode(permissions))?;
                }
                #[cfg(windows)]
                if raw_mode & 0o222 == 0 {
                    let mut permissions = fs::metadata(&absolute)?.permissions();
                    permissions.set_readonly(true);
                    fs::set_permissions(&absolute, permissions)?;
                }
                if raw_mode & 0o111 == 0 {
                    0o100_644
                } else {
                    0o100_755
                }
            } else {
                continue;
            };

            imported.push(GitImportedEntry {
                path: relative,
                mode,
                sha: [0; 20],
            });
        }

        let mut summary = GitImportSummary {
            commits: 1,
            files: imported
                .iter()
                .filter(|entry| !entry.is_dir() && !entry.is_symlink())
                .count(),
            symlinks: imported.iter().filter(|entry| entry.is_symlink()).count(),
            dirs: imported.iter().filter(|entry| entry.is_dir()).count(),
            branch: branch.clone(),
            git_sha,
            volt_commit: [0; 32],
            metadata: false,
            tags: 0,
        };

        repo.add_all()?;
        Self::git_neutralize(&mut repo, &imported)?;
        // Restage once more so the commit carries the metadata of the
        // materialized worktree (notably Windows directory mode). Without this
        // the freshly imported tree would immediately look dirty.
        repo.add_all()?;
        let staged = repo.list_entries()?;
        let tree = history::tree_hash(&staged)?;
        let author = if remote.author.trim().is_empty() {
            "volt".to_string()
        } else {
            remote.author.clone()
        };
        let id =
            history::commit_hash_imported(&[], &tree, &remote.message, &author, remote.timestamp);
        let commit = CommitRow {
            id,
            parent: None,
            parents: Vec::new(),
            tree_id: tree,
            message: remote.message.clone(),
            author: author.clone(),
            created_at: remote.timestamp,
        };
        repo.db.transaction(|conn| {
            db::insert_tree(conn, &commit.tree_id, &staged)?;
            db::insert_commit(conn, &commit)?;
            db::set_ref(conn, &branch_ref(&branch)?, &commit.id)?;
            db::upsert_git_mapping(conn, "commit", &id, &git_sha, &branch)?;
            Ok(())
        })?;
        repo.set_head_ref(&branch_ref(&branch)?)?;
        summary.volt_commit = id;
        Ok(summary)
    }

    fn git_collect_commits(&self, start: &Hash) -> Result<Vec<Hash>> {
        let mut seen = HashSet::new();
        let mut order = Vec::new();
        let mut stack = vec![(*start, false)];
        while let Some((id, expanded)) = stack.pop() {
            if expanded {
                order.push(id);
                continue;
            }
            if !seen.insert(id) {
                continue;
            }
            stack.push((id, true));
            for parent in self.db.commit_parents(&id)? {
                if !seen.contains(&parent) {
                    stack.push((parent, false));
                }
            }
        }
        Ok(order)
    }

    fn git_collect_git_commits(git: &GitRepo, start: &Sha) -> Result<Vec<Sha>> {
        let mut seen = HashSet::new();
        let mut order = Vec::new();
        let mut stack = vec![(*start, false)];
        while let Some((sha, expanded)) = stack.pop() {
            if expanded {
                order.push(sha);
                continue;
            }
            if !seen.insert(sha) {
                continue;
            }
            stack.push((sha, true));
            for parent in git.read_commit(&sha)?.parents {
                if !seen.contains(&parent) {
                    stack.push((parent, false));
                }
            }
        }
        Ok(order)
    }

    fn git_tree(entries: &[EntryRow]) -> Result<GitNode> {
        let mut root = GitNode::default();
        for entry in entries {
            let parts = entry.path.components().collect::<Vec<_>>();
            if parts.is_empty() || parts.iter().any(|part| part.contains(&b'\\')) {
                return Err(Error::InvalidPath(entry.path.display()));
            }
            let component = |part: &[u8]| {
                RawPath::from_bytes(part.to_vec())
                    .map_err(|_| Error::InvalidPath(entry.path.display()))
            };
            let (name, parents) = parts.split_last().expect("split path is not empty");
            let name = component(name)?;
            let mut node = &mut root;
            for part in parents {
                node = node.dirs.entry(component(part)?).or_default();
            }
            match entry.kind.as_str() {
                "dir" => {
                    if node.leaves.contains_key(&name) {
                        return Err(Error::InvalidPath(entry.path.display()));
                    }
                    node.dirs.entry(name).or_default();
                }
                "file" | "symlink" | "gitlink" => {
                    if node.dirs.contains_key(&name) {
                        return Err(Error::InvalidPath(entry.path.display()));
                    }
                    node.leaves.insert(name, entry.clone());
                }
                other => {
                    return Err(Error::UnsupportedKind(PathBuf::from(format!(
                        "{} ({other})",
                        entry.path
                    ))))
                }
            }
        }
        Ok(root)
    }

    #[allow(clippy::too_many_arguments)]
    fn git_write_node(
        &self,
        git: &GitRepo,
        node: &GitNode,
        volt_tree: &Hash,
        prefix: &[u8],
        mappings: &mut Vec<(&'static str, Hash, Sha, String)>,
        objects: &mut usize,
        bytes: &mut u64,
    ) -> Result<Sha> {
        let mut entries = Vec::new();
        for (name, child) in &node.dirs {
            let mut path = prefix.to_vec();
            if !path.is_empty() {
                path.push(b'/');
            }
            path.extend_from_slice(name.as_bytes());
            let sha =
                self.git_write_node(git, child, volt_tree, &path, mappings, objects, bytes)?;
            entries.push(TreeEntry {
                mode: 0o40000,
                name: name.clone(),
                sha,
            });
        }
        for (name, entry) in &node.leaves {
            let (mode, sha) = match entry.kind.as_str() {
                "file" => {
                    let file_id = hash_from_blob(entry.file_id.as_deref(), &entry.path)?;
                    let sha = git.write_object_with("blob", entry.size, |output| {
                        self.stream_file_to(entry, output)
                    })?;
                    *objects += 1;
                    *bytes += entry.size;
                    mappings.push(("blob", file_id, sha, String::new()));
                    (
                        if entry.mode & 0o111 == 0 {
                            0o100644
                        } else {
                            0o100755
                        },
                        sha,
                    )
                }
                "symlink" => {
                    let target = entry.symlink_target.as_deref().ok_or_else(|| {
                        Error::Integrity(format!("symlink {} has no target", entry.path))
                    })?;
                    let sha = git.write_bytes("blob", target.as_bytes())?;
                    *objects += 1;
                    *bytes += target.len() as u64;
                    (0o120000, sha)
                }
                "gitlink" => {
                    let sha = entry.gitlink_sha.ok_or_else(|| {
                        Error::Integrity(format!("gitlink {} has no commit SHA", entry.path))
                    })?;
                    (0o160000, sha)
                }
                other => {
                    return Err(Error::UnsupportedKind(PathBuf::from(format!(
                        "{} ({other})",
                        entry.path
                    ))))
                }
            };
            entries.push(TreeEntry {
                mode,
                name: name.clone(),
                sha,
            });
        }
        let sha = git.write_tree(&entries)?;
        *objects += 1;
        *bytes += entries.len() as u64 * 64;
        let context = if prefix.is_empty() {
            String::new()
        } else {
            RawPath::from_bytes(prefix.to_vec())
                .map(|path| path.display())
                .unwrap_or_else(|_| String::from_utf8_lossy(prefix).into_owned())
        };
        mappings.push(("tree", *volt_tree, sha, context));
        Ok(sha)
    }

    fn git_read_tree_recursive(
        git: &GitRepo,
        tree: &Sha,
        prefix: &[u8],
        output: &mut Vec<GitImportedEntry>,
    ) -> Result<()> {
        for entry in git.read_tree(tree)? {
            let mut joined = prefix.to_vec();
            if !joined.is_empty() {
                joined.push(b'/');
            }
            joined.extend_from_slice(entry.name.as_bytes());
            let path = RawPath::from_bytes(joined)
                .map_err(|_| Error::InvalidPath(entry.name.display()))?;
            if path.components().any(|part| part.contains(&b'\\')) {
                return Err(Error::InvalidPath(path.display()));
            }
            match entry.mode {
                0o40000 => {
                    output.push(GitImportedEntry {
                        path: path.clone(),
                        mode: entry.mode,
                        sha: entry.sha,
                    });
                    Self::git_read_tree_recursive(git, &entry.sha, path.as_bytes(), output)?;
                }
                0o100644 | 0o100755 | 0o120000 | 0o160000 => output.push(GitImportedEntry {
                    path,
                    mode: entry.mode,
                    sha: entry.sha,
                }),
                other => return Err(Error::Git(format!("unsupported Git tree mode {other:o}"))),
            }
        }
        Ok(())
    }

    fn git_materialize(repo: &Repo, git: &GitRepo, entries: &[GitImportedEntry]) -> Result<()> {
        let mut previous = repo
            .list_entries()?
            .into_iter()
            .map(|row| row.path)
            .collect::<Vec<_>>();
        previous.sort_by_key(|path| Reverse(path.depth()));
        for path in previous {
            let abs = worktree::absolute(&repo.root, &path)?;
            make_writable(&abs)?;
            worktree::remove(&repo.root, &abs)?;
        }

        for entry in entries {
            let abs = worktree::absolute(&repo.root, &entry.path)?;
            if entry.is_dir() {
                make_writable(&abs)?;
                worktree::remove(&repo.root, &abs)?;
                fs::create_dir_all(&abs)?;
            } else if entry.is_symlink() {
                worktree::remove(&repo.root, &abs)?;
                let target = git.read_blob_text(&entry.sha, 64 * 1024)?;
                worktree::create_symlink(&repo.root, &abs, &target)?;
            } else if entry.is_gitlink() {
                make_writable(&abs)?;
                worktree::remove(&repo.root, &abs)?;
                fs::create_dir_all(&abs)?;
            } else {
                make_writable(&abs)?;
                worktree::remove(&repo.root, &abs)?;
                let mut file = File::create(&abs)?;
                git.copy_blob_to(&entry.sha, &mut file)?;
                file.flush()?;
                file.sync_all()?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = if entry.mode & 0o111 == 0 {
                        0o644
                    } else {
                        0o755
                    };
                    fs::set_permissions(&abs, fs::Permissions::from_mode(mode))?;
                }
                #[cfg(windows)]
                if entry.mode & 0o222 == 0 {
                    let mut permissions = fs::metadata(&abs)?.permissions();
                    permissions.set_readonly(true);
                    fs::set_permissions(&abs, permissions)?;
                }
            }
        }
        Ok(())
    }

    /// Replace the index's gitlink rows with exactly the gitlinks of an
    /// imported Git tree. Removing stale rows matters when a path changes from
    /// a submodule to a regular file (or the reverse).
    fn git_sync_gitlinks(repo: &mut Repo, entries: &[GitImportedEntry]) -> Result<()> {
        let wanted: HashMap<&RawPath, [u8; 20]> = entries
            .iter()
            .filter(|entry| entry.is_gitlink())
            .map(|entry| (&entry.path, entry.sha))
            .collect();
        let existing = repo.gitlink_paths()?;
        if wanted.is_empty() && existing.is_empty() {
            return Ok(());
        }
        repo.db.transaction(|conn| {
            for path in &existing {
                if !wanted.contains_key(path) {
                    db::delete_entry(conn, path)?;
                }
            }
            for (path, sha) in &wanted {
                let row = EntryRow {
                    path: (*path).clone(),
                    file_id: None,
                    kind: "gitlink".to_string(),
                    mode: 0o160000,
                    uid: None,
                    gid: None,
                    mtime_ns: 0,
                    size: 0,
                    symlink_target: None,
                    xattrs: None,
                    gitlink_sha: Some(*sha),
                };
                db::upsert_entry_row(conn, &row)?;
            }
            Ok(())
        })
    }

    fn git_apply_bridge_metadata(repo: &Repo, metadata: &BridgeMetadata) -> Result<()> {
        let mut entries = metadata.entries.iter().collect::<Vec<_>>();
        // Creating a child updates its parent directory, so restore the
        // deepest paths first and leave every directory mtime for last.
        entries.sort_by(|left, right| {
            right
                .path
                .depth()
                .cmp(&left.path.depth())
                .then_with(|| right.path.cmp(&left.path))
        });
        for entry in entries {
            let abs = worktree::absolute(&repo.root, &entry.path)?;
            make_writable(&abs)?;
            worktree::apply_metadata(&abs, &entry.to_row())?;
        }
        Ok(())
    }

    fn git_neutralize(repo: &mut Repo, entries: &[GitImportedEntry]) -> Result<Vec<EntryRow>> {
        let by_path = entries
            .iter()
            .map(|entry| (&entry.path, entry))
            .collect::<HashMap<_, _>>();
        let current = repo.list_entries()?;
        let mut neutral = Vec::with_capacity(current.len());
        repo.db.transaction(|conn| {
            for row in current {
                let imported = by_path
                    .get(&row.path)
                    .ok_or_else(|| Error::Git(format!("unexpected staged path {}", row.path)))?;
                if imported.is_gitlink() {
                    neutral.push(row);
                    continue;
                }
                let (kind, mode, size, symlink_target) = if imported.is_dir() {
                    (Kind::Dir, 0o040755, 0, None)
                } else if imported.is_symlink() {
                    (
                        Kind::Symlink,
                        0o120777,
                        row.size,
                        row.symlink_target.clone(),
                    )
                } else {
                    (
                        Kind::File,
                        if imported.mode & 0o111 == 0 {
                            0o100644
                        } else {
                            0o100755
                        },
                        row.size,
                        None,
                    )
                };
                let meta = FileMeta {
                    kind,
                    mode,
                    uid: None,
                    gid: None,
                    mtime_ns: 0,
                    size,
                    symlink_target: symlink_target.clone(),
                    xattrs: None,
                };
                let file_id = hash_from_blob_option(row.file_id.as_deref(), &row.path)?;
                db::upsert_entry(conn, &row.path, file_id.as_ref(), &meta)?;
                neutral.push(EntryRow {
                    path: row.path,
                    file_id: row.file_id,
                    kind: meta.kind.as_str().to_string(),
                    mode: meta.mode,
                    uid: None,
                    gid: None,
                    mtime_ns: 0,
                    size: meta.size,
                    symlink_target,
                    xattrs: None,
                    gitlink_sha: None,
                });
            }
            Ok(())
        })?;
        Ok(neutral)
    }

    /// Write a full v1 bundle of all repository metadata and objects.
    /// Unfinished merge state is intentionally excluded.
    pub fn bundle_create(&self, path: &Path) -> Result<BundleReport> {
        self.bundle_create_with_secret(path, &[], None)
    }

    /// Write a bundle relative to a verified chain of previous bundles.
    /// Metadata is always written in full; object entries already present in
    /// the base chain are skipped by `(kind, path, BLAKE3)`.
    pub fn bundle_create_with_base(&self, path: &Path, base: &[PathBuf]) -> Result<BundleReport> {
        self.bundle_create_with_secret(path, base, None)
    }

    /// Write a bundle, encrypting the published file when a passphrase is set.
    /// Encrypted base bundles are decrypted into a temporary file while the
    /// chain is read; plaintext v1/v2 files are used directly.
    pub fn bundle_create_with_secret(
        &self,
        path: &Path,
        base: &[PathBuf],
        passphrase: Option<&str>,
    ) -> Result<BundleReport> {
        let target = absolute(path);
        if target.exists() {
            return Err(Error::AlreadyExists(target));
        }
        let parent = target
            .parent()
            .ok_or_else(|| Error::Bundle("bundle path has no parent".to_string()))?;
        fs::create_dir_all(parent)?;
        let prepared = bundle::PreparedChain::prepare(base, passphrase)?;
        let bases = &prepared.indexes;

        let staging = tempfile::tempdir()?;
        let staged_bundle = staging.path().join("repository.volt");
        let file = fs::File::create(&staged_bundle)?;
        let mut writer = if bases.is_empty() {
            BundleWriter::new(BufWriter::new(file))?
        } else {
            let immediate = bases
                .last()
                .map(|index| index.manifest)
                .ok_or_else(|| Error::Bundle("missing base manifest".to_string()))?;
            BundleWriter::new_v2(BufWriter::new(file), Some(immediate))?
        };

        writer.copy_file(
            BundleEntryKind::Config,
            "config.toml",
            &self.volt_dir.join(CONFIG_FILE),
        )?;
        writer.copy_file(BundleEntryKind::Head, "HEAD", &self.volt_dir.join("HEAD"))?;
        bundle::copy_tree(
            &mut writer,
            BundleEntryKind::Ref,
            &self.volt_dir.join("refs"),
            "refs",
        )?;

        let db_copy = staging.path().join("meta.sqlite3");
        self.db.snapshot_to(&db_copy)?;
        writer.copy_file(BundleEntryKind::Database, "meta.sqlite3", &db_copy)?;

        for (kind, directory) in [
            (BundleEntryKind::Chunk, layout::CHUNKS_DIR),
            (BundleEntryKind::Pack, "packs"),
            (BundleEntryKind::Delta, layout::DELTAS_DIR),
        ] {
            bundle::copy_tree_with_base(
                &mut writer,
                kind,
                &self.volt_dir.join(layout::OBJECTS_DIR).join(directory),
                &format!("objects/{directory}"),
                bases,
            )?;
        }

        let report = writer.finish()?;
        let published = match passphrase {
            Some(secret) => {
                let encrypted_path = staging.path().join("repository.volt.enc");
                encrypted::encrypt_file(&staged_bundle, &encrypted_path, secret)?;
                encrypted_path
            }
            None => staged_bundle,
        };
        fs::rename(&published, &target)?;
        Ok(report)
    }

    /// Import a verified bundle into a new destination directory.
    pub fn bundle_import(path: &Path, destination: &Path) -> Result<BundleReport> {
        Self::bundle_import_chain(&[path.to_path_buf()], destination)
    }

    /// Import a verified root → incremental chain into a new destination.
    /// Each link must reference the previous bundle's manifest exactly.
    pub fn bundle_import_chain(paths: &[PathBuf], destination: &Path) -> Result<BundleReport> {
        Self::bundle_import_chain_with_secret(paths, destination, None)
    }

    /// Import a plaintext or encrypted chain, decrypting into temp files.
    pub fn bundle_import_chain_with_secret(
        paths: &[PathBuf],
        destination: &Path,
        passphrase: Option<&str>,
    ) -> Result<BundleReport> {
        if paths.is_empty() {
            return Err(Error::Bundle("empty bundle chain".to_string()));
        }
        for path in paths {
            if !path.is_file() {
                return Err(Error::Bundle(format!(
                    "bundle {} is not a file",
                    path.display()
                )));
            }
        }
        let prepared = bundle::PreparedChain::prepare(paths, passphrase)?;
        let target = absolute(destination);
        if target.exists() {
            return Err(Error::AlreadyExists(target));
        }
        let parent = target
            .parent()
            .ok_or_else(|| Error::Bundle("import path has no parent".to_string()))?;
        fs::create_dir_all(parent)?;

        let staging = tempfile::Builder::new()
            .prefix(".volt-import-")
            .tempdir_in(parent)?;
        let staged_repo = staging.path().join("repo");
        let mut report = bundle::extract_with_mode(
            &prepared.paths[0],
            &staged_repo,
            bundle::ExtractMode::Fresh,
        )?;
        for path in &prepared.paths[1..] {
            let part = bundle::extract_with_mode(path, &staged_repo, bundle::ExtractMode::Overlay)?;
            add_bundle_report(&mut report, &part);
        }
        if report.manifest != prepared.indexes.last().unwrap().manifest {
            return Err(Error::Bundle("bundle chain manifest mismatch".to_string()));
        }
        fs::rename(&staged_repo, &target)?;
        Ok(report)
    }

    pub fn bundle_verify(path: &Path) -> Result<BundleReport> {
        bundle::verify_with_secret(path, None)
    }

    pub fn bundle_verify_with_secret(
        path: &Path,
        passphrase: Option<&str>,
    ) -> Result<BundleReport> {
        bundle::verify_with_secret(path, passphrase)
    }

    pub fn bundle_verify_chain(paths: &[PathBuf]) -> Result<BundleReport> {
        Self::bundle_verify_chain_with_secret(paths, None)
    }

    pub fn bundle_verify_chain_with_secret(
        paths: &[PathBuf],
        passphrase: Option<&str>,
    ) -> Result<BundleReport> {
        if paths.is_empty() {
            return Err(Error::Bundle("empty bundle chain".to_string()));
        }
        let prepared = bundle::PreparedChain::prepare(paths, passphrase)?;
        let mut total = BundleReport::default();
        for path in &prepared.paths {
            let part = bundle::verify(path)?;
            add_bundle_report(&mut total, &part);
        }
        Ok(total)
    }

    pub fn doctor(&self) -> Result<DoctorReport> {
        let mut report = DoctorReport::default();
        for hash in self.db.chunk_hashes()? {
            report.checked += 1;
            match self.verify_chunk(&hash)? {
                ChunkStatus::Ok => {}
                ChunkStatus::Missing => report.missing += 1,
                ChunkStatus::Corrupt => report.corrupt += 1,
            }
        }
        Ok(report)
    }

    /// Collect loose chunks into pack files; idempotent and crash-safe.
    pub fn gc(&mut self) -> Result<PackReport> {
        packs::pack_loose(
            &mut self.db,
            &self.chunks,
            &self.packs,
            self.config.storage.pack_chunks,
        )
    }

    pub fn delta_stats(&self) -> Result<(usize, u64)> {
        self.db.delta_stats()
    }

    /// Build or reuse a VCDIFF cache entry for a freshly staged file.
    /// Full chunks remain the source of truth; a missing or broken delta is harmless.
    fn stage_deltas(&mut self, plans: &[FilePlan]) -> Result<DeltaSummary> {
        let mut output = DeltaSummary::default();
        let policy = &self.config.storage;

        for plan in plans {
            if plan.size < policy.delta_min_bytes || plan.size > policy.delta_max_bytes {
                continue;
            }
            let Some(target_id) = self.db.entry_file_id(&plan.path)? else {
                continue;
            };
            let target_chunks = self.db.file_chunks(&target_id)?;
            if target_chunks.is_empty() || target_chunks.len() > 4096 {
                continue;
            }
            let Some(base) = self.db.find_delta_base(
                &target_id,
                &target_chunks,
                plan.size,
                policy.delta_min_similarity,
                policy.delta_min_bytes,
                policy.delta_max_bytes,
            )?
            else {
                continue;
            };

            let target = self.read_content(&target_id, plan.size, &plan.path.display())?;
            let base_data = self.read_content(&base.id, base.size, "<delta base>")?;

            if self.deltas.exists(&base.id, &target_id) {
                let cached = self.deltas.get(&base.id, &target_id).ok();
                let reusable = cached.as_ref().is_some_and(|delta| {
                    delta::apply(&base_data, delta)
                        .map(|restored| restored == target)
                        .unwrap_or(false)
                });
                if let Some(delta) = cached.filter(|_| reusable) {
                    output.reused += 1;
                    output.bytes += delta.len() as u64;
                    continue;
                }
                self.deltas.remove(&base.id, &target_id)?;
            }

            let delta = delta::encode(&base_data, &target)?;
            let limit = target.len() as f64 * (1.0 - policy.delta_min_saving);
            if delta.len() as f64 > limit {
                continue;
            }
            self.deltas.put(&base.id, &target_id, &delta)?;
            let stored = self.deltas.path(&base.id, &target_id).metadata()?.len();
            self.db.transaction(|conn| {
                db::insert_delta(conn, &base.id, &target_id, delta.len() as u64, stored)
            })?;
            output.created += 1;
            output.bytes += stored;
        }

        Ok(output)
    }

    fn read_chunk(&self, hash: &Hash) -> Result<Vec<u8>> {
        // A pack is an index optimization, not the only copy. If its frame is
        // damaged, fall back to the loose object (which `add` can heal).
        let mut pack_failed = false;
        if let Some(location) = self.db.pack_location(hash)? {
            match self.packs.read(&location) {
                Ok(frame) => match Self::decode_chunk(&frame, hash) {
                    Ok(data) => return Ok(data),
                    Err(_) => pack_failed = true,
                },
                Err(_) => pack_failed = true,
            }
        }
        let frame = match self.chunks.get_compressed(hash) {
            Ok(frame) => frame,
            Err(_) if pack_failed => {
                return Err(Error::Integrity(format!(
                    "chunk {} has a damaged pack frame and no loose copy",
                    hash::to_hex(hash)
                )))
            }
            Err(error) => return Err(error),
        };
        Self::decode_chunk(&frame, hash)
    }

    fn decode_chunk(frame: &[u8], hash: &Hash) -> Result<Vec<u8>> {
        let data = zstd::stream::decode_all(frame)
            .map_err(|error| Error::Integrity(format!("chunk {}: {error}", hash::to_hex(hash))))?;
        if hash::chunk_hash(&data) != *hash {
            return Err(Error::Integrity(format!(
                "chunk {} has wrong content",
                hash::to_hex(hash)
            )));
        }
        Ok(data)
    }

    fn read_file(&self, entry: &EntryRow) -> Result<Vec<u8>> {
        let bytes = entry.file_id.as_ref().ok_or_else(|| {
            Error::Integrity(format!("file entry {} has no content id", entry.path))
        })?;
        let file_id: Hash = bytes.as_slice().try_into().map_err(|_| {
            Error::Integrity(format!("file entry {} has a malformed id", entry.path))
        })?;
        self.read_content(&file_id, entry.size, &entry.path.display())
    }

    /// Stream one staged file into any writer without buffering it whole.
    fn stream_file_to<W: Write + ?Sized>(&self, entry: &EntryRow, output: &mut W) -> Result<()> {
        let bytes = entry.file_id.as_ref().ok_or_else(|| {
            Error::Integrity(format!("file entry {} has no content id", entry.path))
        })?;
        let file_id: Hash = bytes.as_slice().try_into().map_err(|_| {
            Error::Integrity(format!("file entry {} has a malformed id", entry.path))
        })?;
        let mut builder = FileIdBuilder::new(entry.size);
        let mut written = 0u64;
        for hash in self.db.file_chunks(&file_id)? {
            let chunk = self.read_chunk(&hash)?;
            builder.push(&hash::chunk_hash(&chunk));
            output.write_all(&chunk)?;
            written = written
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| Error::Integrity(format!("file {} is too large", entry.path)))?;
        }
        if written != entry.size || builder.finish() != file_id {
            return Err(Error::Integrity(format!(
                "file {} does not match its content id",
                entry.path
            )));
        }
        Ok(())
    }

    fn read_content(&self, file_id: &Hash, size: u64, path: &str) -> Result<Vec<u8>> {
        let capacity = usize::try_from(size)
            .map_err(|_| Error::Integrity(format!("file {path} is too large")))?;
        let mut data = Vec::with_capacity(capacity);
        let mut builder = FileIdBuilder::new(size);
        for hash in self.db.file_chunks(file_id)? {
            let chunk = self.read_chunk(&hash)?;
            builder.push(&hash::chunk_hash(&chunk));
            data.extend_from_slice(&chunk);
        }
        if data.len() != capacity || builder.finish() != *file_id {
            return Err(Error::Integrity(format!(
                "file {path} does not match its content id"
            )));
        }
        Ok(data)
    }

    fn verify_chunk(&self, hash: &Hash) -> Result<ChunkStatus> {
        match self.read_chunk(hash) {
            Ok(_) => Ok(ChunkStatus::Ok),
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ChunkStatus::Missing)
            }
            Err(Error::Io(_)) | Err(Error::Integrity(_)) => Ok(ChunkStatus::Corrupt),
            Err(error) => Err(error),
        }
    }

    fn absolutize(&self, path: &Path) -> PathBuf {
        absolute(&if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        })
    }

    fn relative_path(&self, abs: &Path) -> Result<RawPath> {
        let relative = abs
            .strip_prefix(&self.root)
            .map_err(|_| Error::OutsideRepo(abs.to_path_buf()))?;
        RawPath::from_worktree(relative)
    }
}

fn process_chunk(
    data: Vec<u8>,
    context: &ChunkContext,
    known: &Arc<RwLock<HashMap<Hash, bool>>>,
) -> Result<ProcessedChunk> {
    let hash = hash::chunk_hash(&data);
    let (already_known, needs_check) = {
        let mut set = known
            .write()
            .map_err(|_| Error::Pipeline("chunk dedup lock poisoned".to_string()))?;
        match set.get_mut(&hash) {
            Some(checked) => {
                let needs_check = !*checked;
                *checked = true;
                (true, needs_check)
            }
            None => {
                set.insert(hash, true);
                (false, false)
            }
        }
    };

    let mut healed = false;
    let is_new = if already_known {
        // SQL already knows this chunk, but the object may have been damaged.
        if needs_check && !context.available(&hash)? {
            context.store.put(&hash, &data)?;
            healed = true;
        }
        false
    } else {
        context.store.put(&hash, &data)?
    };
    let stored_len = if !already_known || healed {
        context.store.path(&hash).metadata()?.len()
    } else {
        0
    };

    Ok(ProcessedChunk {
        hash,
        raw_len: data.len() as u64,
        stored_len,
        is_new,
        healed,
    })
}

fn run_writer(
    receiver: Receiver<ResultItem>,
    db_path: &Path,
    plans: Arc<Vec<FilePlan>>,
    codec: &str,
) -> Result<WriterOutput> {
    let mut db = Db::open(db_path)?;
    let mut output = WriterOutput::default();
    let mut states: HashMap<usize, FileState> = HashMap::new();

    for item in receiver.iter() {
        match item {
            ResultItem::Failed(message) => {
                output.error = Some(message);
                break;
            }
            ResultItem::FileDone { file, count } => {
                let state = states.entry(file).or_default();
                state.expected = Some(count);
                if state.slots.len() != count {
                    state.slots.resize_with(count, || None);
                }
            }
            ResultItem::Chunk {
                file,
                ordinal,
                info,
            } => {
                let state = states.entry(file).or_default();
                if state.slots.len() <= ordinal {
                    state.slots.resize_with(ordinal + 1, || None);
                }
                state.slots[ordinal] = Some(info);
            }
        }
    }

    if output.error.is_some() {
        return Ok(output);
    }

    for (index, state) in &states {
        let complete =
            state.expected == Some(state.slots.len()) && state.slots.iter().all(Option::is_some);
        if !complete {
            return Err(Error::Pipeline(format!(
                "incomplete chunk stream for file #{}",
                index
            )));
        }
        finalize_file(&mut db, &plans[*index], &state.slots, codec)?;

        output.files += 1;
        for slot in state.slots.iter().flatten() {
            output.total_chunks += 1;
            if slot.is_new {
                output.new_chunks += 1;
            }
            if slot.healed {
                output.healed_chunks += 1;
            }
            output.stored_bytes += slot.stored_len;
        }
    }

    Ok(output)
}

fn finalize_file(
    db: &mut Db,
    plan: &FilePlan,
    slots: &[Option<ProcessedChunk>],
    codec: &str,
) -> Result<()> {
    let hashes: Vec<Hash> = slots
        .iter()
        .map(|slot| slot.as_ref().map(|chunk| chunk.hash).unwrap())
        .collect();
    let id = hash::file_id(plan.size, &hashes);

    db.transaction(|conn| {
        db::insert_file(conn, &id, plan.size, hashes.len())?;
        for (ordinal, slot) in slots.iter().enumerate() {
            let chunk = slot.as_ref().unwrap();
            db::insert_chunk(conn, &chunk.hash, chunk.raw_len, chunk.stored_len, codec)?;
            if chunk.healed {
                db::mark_chunk_repaired(conn, &chunk.hash, chunk.stored_len)?;
            }
            db::link_file_chunk(conn, &id, ordinal, &chunk.hash)?;
        }
        db::upsert_entry(conn, &plan.path, Some(&id), &plan.meta)?;
        Ok(())
    })
}

fn validate_git_branch(name: &str) -> Result<()> {
    validate_branch_name(name)?;
    if name.chars().any(|character| "~^:?*[".contains(character)) {
        return Err(Error::InvalidRef(name.to_string()));
    }
    Ok(())
}

fn git_email(explicit: Option<&str>) -> String {
    explicit
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var("VOLT_GIT_EMAIL").ok())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "volt@localhost".to_string())
}

/// Windows refuses to delete a read-only file. Git import restores the
/// read-only bit from bridge notes, so clear it before replacing the path.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)] // Windows has no Unix mode bits.
fn make_writable(abs: &Path) -> Result<()> {
    match fs::symlink_metadata(abs) {
        Ok(metadata) if metadata.file_type().is_file() && metadata.permissions().readonly() => {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(false);
            fs::set_permissions(abs, permissions)?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(not(windows))]
fn make_writable(_abs: &Path) -> Result<()> {
    Ok(())
}

fn git_branch_name(git: &GitRepo, reference: &str, explicit: Option<&str>) -> Result<String> {
    if let Some(name) = explicit {
        validate_git_branch(name)?;
        return Ok(name.to_string());
    }
    let name = if reference == "HEAD" {
        let text = fs::read_to_string(git.git_dir().join("HEAD"))?;
        match text.trim().strip_prefix("ref: refs/heads/") {
            Some(name) => name.to_string(),
            None => "main".to_string(),
        }
    } else {
        reference
            .strip_prefix("refs/heads/")
            .unwrap_or(reference)
            .to_string()
    };
    validate_git_branch(&name)?;
    Ok(name)
}

fn hash_from_blob_option(bytes: Option<&[u8]>, path: &RawPath) -> Result<Option<Hash>> {
    bytes
        .map(|blob| {
            blob.try_into()
                .map_err(|_| Error::Integrity(format!("{} has a malformed content id", path)))
        })
        .transpose()
}

fn hash_from_blob(bytes: Option<&[u8]>, path: &RawPath) -> Result<Hash> {
    hash_from_blob_option(bytes, path)?
        .ok_or_else(|| Error::Integrity(format!("{} has no content id", path)))
}

fn absolute(path: &Path) -> PathBuf {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    normalize(candidate)
}

fn normalize(path: PathBuf) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_export_preserves_non_utf8_tree_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let mut repo = Repo::init(&root).unwrap();
        let row = EntryRow {
            path: RawPath::from_bytes(b"caf\xe9.txt".to_vec()).unwrap(),
            file_id: None,
            kind: "symlink".to_string(),
            mode: 0o120777,
            uid: None,
            gid: None,
            mtime_ns: 0,
            size: 6,
            symlink_target: Some("target".to_string()),
            xattrs: None,
            gitlink_sha: None,
        };
        repo.db
            .transaction(|conn| db::upsert_entry_row(conn, &row))
            .unwrap();
        repo.commit("non-utf8 tree name").unwrap();

        let git_dir = dir.path().join("export.git");
        let summary = repo
            .git_export(&git_dir, "HEAD", Some("main"), None)
            .unwrap();
        let git = GitRepo::open(&git_dir).unwrap();
        let commit = git.read_commit(&summary.git_sha).unwrap();
        let entries = git.read_tree(&commit.tree).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name.as_bytes(), b"caf\xe9.txt");
        assert_eq!(entries[0].mode, 0o120000);
    }

    #[test]
    fn history_reads_survive_deleted_worktree_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let mut repo = Repo::init(&root).unwrap();
        fs::write(root.join("notes.txt"), b"first version").unwrap();
        repo.add(&[PathBuf::from("notes.txt")]).unwrap();
        repo.commit("first").unwrap();

        let head = repo.head_commit().unwrap().unwrap();
        let indexed = repo.entries_at(None).unwrap();
        assert_eq!(indexed.len(), 1);
        assert_eq!(repo.read_entry(&indexed[0]).unwrap(), b"first version");

        fs::remove_file(root.join("notes.txt")).unwrap();
        repo.add_all().unwrap();
        repo.commit("drop notes").unwrap();
        assert!(repo.entries_at(None).unwrap().is_empty());

        let historical = repo.entries_at(Some(&head)).unwrap();
        assert_eq!(historical.len(), 1);
        assert_eq!(historical[0].path.display(), "notes.txt");
        assert_eq!(repo.read_entry(&historical[0]).unwrap(), b"first version");
    }

    #[test]
    fn merge_stays_in_progress_after_conflicts_are_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let mut repo = Repo::init(&root).unwrap();
        fs::write(root.join("conflict.txt"), b"base").unwrap();
        repo.add(&[PathBuf::from("conflict.txt")]).unwrap();
        repo.commit("base").unwrap();
        assert!(!repo.merge_in_progress().unwrap());

        repo.create_branch("other").unwrap();
        repo.checkout("other").unwrap();
        fs::write(root.join("conflict.txt"), b"theirs").unwrap();
        repo.add(&[PathBuf::from("conflict.txt")]).unwrap();
        repo.commit("theirs").unwrap();
        repo.checkout("main").unwrap();
        fs::write(root.join("conflict.txt"), b"ours").unwrap();
        repo.add(&[PathBuf::from("conflict.txt")]).unwrap();
        repo.commit("ours").unwrap();

        let summary = repo.merge("other", None).unwrap();
        assert!(!summary.conflicts.is_empty());
        assert!(repo.merge_in_progress().unwrap());

        repo.resolve_all(ResolveSide::Ours).unwrap();
        assert!(repo.merge_in_progress().unwrap());

        repo.merge_continue(None).unwrap();
        assert!(!repo.merge_in_progress().unwrap());
        assert_eq!(fs::read(root.join("conflict.txt")).unwrap(), b"ours");
    }
}
