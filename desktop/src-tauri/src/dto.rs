use serde::Serialize;
use std::path::Path;
use volt::hash;
use volt::history::{Change, ChangeKind};
use volt::meta::db::{CommitRow, EntryRow};
use volt::repo::{Conflict, MergeOutcome, TagEntry};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoSnapshot {
    pub path: String,
    pub branch: String,
    pub head: Option<String>,
    pub clean: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDto {
    pub branch: String,
    pub head: Option<String>,
    pub clean: bool,
    pub staged: Vec<ChangeDto>,
    pub unstaged: Vec<ChangeDto>,
    pub untracked: Vec<String>,
    pub conflicts: Vec<ConflictDto>,
    pub merging: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDto {
    pub path: String,
    pub reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeDto {
    pub path: String,
    pub kind: String,
    pub old_kind: Option<String>,
    pub new_kind: Option<String>,
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitDto {
    pub id: String,
    pub short: String,
    pub parents: Vec<String>,
    pub author: String,
    pub message: String,
    pub timestamp: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitDetailDto {
    pub commit: CommitDto,
    pub changes: Vec<ChangeDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchDto {
    pub name: String,
    pub commit: String,
    pub current: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagDto {
    pub name: String,
    pub commit: String,
    pub annotated: bool,
    pub message: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDto {
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub mode: u32,
    pub absolute: String,
    pub exists: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContentDto {
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub absolute: String,
    pub exists: bool,
    pub text: Option<String>,
    pub binary: bool,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddResultDto {
    pub files: usize,
    pub dirs: usize,
    pub symlinks: usize,
    pub new_chunks: usize,
    pub stored_bytes: u64,
    pub removed: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResultDto {
    pub id: String,
    pub short: String,
    pub entries: usize,
    pub message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeDto {
    pub outcome: String,
    pub source: String,
    pub commit: String,
    pub entries: usize,
    pub conflicts: Vec<ConflictDto>,
    pub message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveDto {
    pub resolved: usize,
    pub removed: usize,
}

pub fn hex(id: &hash::Hash) -> String {
    hash::to_hex(id)
}

pub fn short(id: &hash::Hash) -> String {
    hex(id)[..8].to_string()
}

pub fn change_kind(kind: &ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "added",
        ChangeKind::Deleted => "deleted",
        ChangeKind::Content => "content",
        ChangeKind::Metadata => "metadata",
        ChangeKind::Type => "type",
    }
}

pub fn merge_outcome(outcome: MergeOutcome) -> &'static str {
    match outcome {
        MergeOutcome::FastForward => "fast-forward",
        MergeOutcome::UpToDate => "up-to-date",
        MergeOutcome::Clean => "clean",
        MergeOutcome::Conflicts => "conflicts",
        MergeOutcome::Aborted => "aborted",
    }
}

impl From<&Change> for ChangeDto {
    fn from(change: &Change) -> Self {
        Self {
            path: change.path.display(),
            kind: change_kind(&change.kind).to_string(),
            old_kind: change.old.as_ref().map(|entry| entry.kind.clone()),
            new_kind: change.new.as_ref().map(|entry| entry.kind.clone()),
            old_size: change.old.as_ref().map(|entry| entry.size),
            new_size: change.new.as_ref().map(|entry| entry.size),
        }
    }
}

impl From<&Conflict> for ConflictDto {
    fn from(conflict: &Conflict) -> Self {
        Self {
            path: conflict.path.display(),
            reason: conflict.reason.clone(),
        }
    }
}

impl From<&CommitRow> for CommitDto {
    fn from(row: &CommitRow) -> Self {
        Self {
            id: hex(&row.id),
            short: short(&row.id),
            parents: row.parents.iter().map(hex).collect(),
            author: row.author.clone(),
            message: row.message.clone(),
            timestamp: row.created_at,
        }
    }
}

impl From<&TagEntry> for TagDto {
    fn from(tag: &TagEntry) -> Self {
        Self {
            name: tag.name.clone(),
            commit: hex(&tag.commit),
            annotated: tag.annotated,
            message: tag.message.clone(),
        }
    }
}

pub fn file_dto(root: &Path, entry: &EntryRow) -> FileDto {
    let absolute = root.join(entry.path.to_os_string());
    FileDto {
        path: entry.path.display(),
        kind: entry.kind.clone(),
        size: entry.size,
        mode: entry.mode,
        exists: absolute.exists(),
        absolute: absolute.display().to_string(),
    }
}
