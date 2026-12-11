use crate::AppState;
use crate::dto::*;
use std::path::PathBuf;
use tauri::State;
use volt::hash::Hash;
use volt::history;
use volt::path::RawPath;
use volt::repo::{Repo, ResolveSide};

/// Preview budget for text files. Larger files are still openable from disk.
const TEXT_LIMIT: usize = 512 * 1024;

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn parse_hash(text: &str) -> Result<Hash, String> {
    volt::hash::from_hex(text.trim()).ok_or_else(|| format!("invalid commit id: {text}"))
}

fn snapshot(repo: &Repo) -> Result<RepoSnapshot, String> {
    let status = repo.status().map_err(err)?;
    Ok(RepoSnapshot {
        path: repo.root.display().to_string(),
        branch: repo.current_branch().map_err(err)?,
        head: repo.head_commit().map_err(err)?.map(|id| hex(&id)),
        clean: status.is_clean(),
    })
}

fn with_repo<T>(
    state: &State<'_, AppState>,
    action: impl FnOnce(&mut Repo) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = state
        .open
        .lock()
        .map_err(|_| "repository lock is poisoned".to_string())?;
    let open = guard
        .as_mut()
        .ok_or_else(|| "no repository is open".to_string())?;
    action(&mut open.repo)
}

fn selected_commit(commit: &Option<String>) -> Result<Option<Hash>, String> {
    commit.as_deref().map(parse_hash).transpose()
}

#[tauri::command(async)]
pub fn open_repo(state: State<'_, AppState>, path: String) -> Result<RepoSnapshot, String> {
    let repo = Repo::discover(&PathBuf::from(&path)).map_err(err)?;
    let snapshot = snapshot(&repo)?;
    let mut guard = state
        .open
        .lock()
        .map_err(|_| "repository lock is poisoned".to_string())?;
    *guard = Some(crate::OpenRepo { repo });
    Ok(snapshot)
}

#[tauri::command(async)]
pub fn init_repo(state: State<'_, AppState>, path: String) -> Result<RepoSnapshot, String> {
    let repo = Repo::init(&PathBuf::from(&path)).map_err(err)?;
    let snapshot = snapshot(&repo)?;
    let mut guard = state
        .open
        .lock()
        .map_err(|_| "repository lock is poisoned".to_string())?;
    *guard = Some(crate::OpenRepo { repo });
    Ok(snapshot)
}

#[tauri::command(async)]
pub fn close_repo(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state
        .open
        .lock()
        .map_err(|_| "repository lock is poisoned".to_string())?;
    *guard = None;
    Ok(())
}

#[tauri::command(async)]
pub fn current_repo(state: State<'_, AppState>) -> Result<Option<RepoSnapshot>, String> {
    let mut guard = state
        .open
        .lock()
        .map_err(|_| "repository lock is poisoned".to_string())?;
    match guard.as_mut() {
        Some(open) => Ok(Some(snapshot(&open.repo)?)),
        None => Ok(None),
    }
}

#[tauri::command(async)]
pub fn repo_status(state: State<'_, AppState>) -> Result<StatusDto, String> {
    with_repo(&state, |repo| {
        let report = repo.status().map_err(err)?;
        Ok(StatusDto {
            branch: repo.current_branch().map_err(err)?,
            head: repo.head_commit().map_err(err)?.map(|id| hex(&id)),
            clean: report.is_clean(),
            staged: report.staged.iter().map(ChangeDto::from).collect(),
            unstaged: report.unstaged.iter().map(ChangeDto::from).collect(),
            untracked: report.untracked.iter().map(|path| path.display()).collect(),
            conflicts: report.conflicts.iter().map(ConflictDto::from).collect(),
            merging: repo.merge_in_progress().map_err(err)?,
        })
    })
}

#[tauri::command(async)]
pub fn commit_log(state: State<'_, AppState>) -> Result<Vec<CommitDto>, String> {
    with_repo(&state, |repo| {
        let mut rows: Vec<CommitDto> = repo
            .log()
            .map_err(err)?
            .iter()
            .map(CommitDto::from)
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.timestamp));
        Ok(rows)
    })
}

#[tauri::command(async)]
pub fn commit_detail(state: State<'_, AppState>, hash: String) -> Result<CommitDetailDto, String> {
    with_repo(&state, |repo| {
        let id = parse_hash(&hash)?;
        let rows = repo.log().map_err(err)?;
        let row = rows
            .iter()
            .find(|row| row.id == id)
            .ok_or_else(|| format!("commit {hash} was not found"))?;
        let current = repo.entries_at(Some(&id)).map_err(err)?;
        let base = match row.parents.first() {
            Some(parent) => repo.entries_at(Some(parent)).map_err(err)?,
            None => Vec::new(),
        };
        let mut changes: Vec<ChangeDto> = history::compare(&base, &current)
            .map_err(err)?
            .iter()
            .map(ChangeDto::from)
            .collect();
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(CommitDetailDto {
            commit: CommitDto::from(row),
            changes,
        })
    })
}

#[tauri::command(async)]
pub fn list_files(
    state: State<'_, AppState>,
    commit: Option<String>,
) -> Result<Vec<FileDto>, String> {
    with_repo(&state, |repo| {
        let id = selected_commit(&commit)?;
        let mut files: Vec<FileDto> = repo
            .entries_at(id.as_ref())
            .map_err(err)?
            .iter()
            .map(|entry| file_dto(&repo.root, entry))
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    })
}

#[tauri::command(async)]
pub fn read_file(
    state: State<'_, AppState>,
    commit: Option<String>,
    path: String,
) -> Result<FileContentDto, String> {
    with_repo(&state, |repo| {
        let id = selected_commit(&commit)?;
        let wanted = RawPath::from_text(&path).map_err(err)?;
        let entries = repo.entries_at(id.as_ref()).map_err(err)?;
        let entry = entries
            .iter()
            .find(|entry| entry.path == wanted)
            .ok_or_else(|| format!("{path} is not in the selected tree"))?;
        let absolute = repo.root.join(entry.path.to_os_string());
        let mut content = FileContentDto {
            path: entry.path.display(),
            kind: entry.kind.clone(),
            size: entry.size,
            absolute: absolute.display().to_string(),
            exists: absolute.exists(),
            text: None,
            binary: false,
            truncated: false,
        };
        if entry.kind == "symlink" {
            content.text = entry.symlink_target.clone();
            return Ok(content);
        }
        if entry.kind == "gitlink" {
            content.text = entry
                .gitlink_sha
                .map(|sha| format!("submodule {}", volt::hash::to_hex(&sha)));
            return Ok(content);
        }
        let bytes = repo.read_entry(entry).map_err(err)?;
        if bytes.contains(&0) {
            content.binary = true;
            return Ok(content);
        }
        match String::from_utf8(bytes) {
            Ok(text) => content.text = Some(text),
            Err(error) => {
                let bytes = error.into_bytes();
                if bytes.len() > TEXT_LIMIT {
                    content.truncated = true;
                    content.text = Some(String::from_utf8_lossy(&bytes[..TEXT_LIMIT]).to_string());
                } else {
                    content.binary = true;
                }
            }
        }
        if let Some(text) = &content.text
            && text.len() > TEXT_LIMIT
        {
            let mut cut = TEXT_LIMIT;
            while cut > 0 && !text.is_char_boundary(cut) {
                cut -= 1;
            }
            content.text = Some(text[..cut].to_string());
            content.truncated = true;
        }
        Ok(content)
    })
}

#[tauri::command(async)]
pub fn stage_all(state: State<'_, AppState>) -> Result<AddResultDto, String> {
    with_repo(&state, |repo| {
        let summary = repo.add_all().map_err(err)?;
        Ok(AddResultDto {
            files: summary.files,
            dirs: summary.dirs,
            symlinks: summary.symlinks,
            new_chunks: summary.new_chunks,
            stored_bytes: summary.stored_bytes,
            removed: summary.removed,
        })
    })
}

#[tauri::command(async)]
pub fn commit_changes(
    state: State<'_, AppState>,
    message: String,
) -> Result<CommitResultDto, String> {
    with_repo(&state, |repo| {
        let summary = repo.commit(&message).map_err(err)?;
        Ok(CommitResultDto {
            id: hex(&summary.id),
            short: short(&summary.id),
            entries: summary.entries,
            message: summary.message,
        })
    })
}

#[tauri::command(async)]
pub fn list_branches(state: State<'_, AppState>) -> Result<Vec<BranchDto>, String> {
    with_repo(&state, |repo| {
        let current = repo.current_branch().map_err(err)?;
        Ok(repo
            .list_branches()
            .map_err(err)?
            .into_iter()
            .map(|(name, commit)| BranchDto {
                name,
                commit: hex(&commit),
                current: false,
            })
            .map(|mut branch| {
                branch.current = branch.name == current;
                branch
            })
            .collect())
    })
}

#[tauri::command(async)]
pub fn create_branch(state: State<'_, AppState>, name: String) -> Result<String, String> {
    with_repo(&state, |repo| {
        let summary = repo.create_branch(name.trim()).map_err(err)?;
        Ok(format!("{} at {}", summary.name, short(&summary.commit)))
    })
}

#[tauri::command(async)]
pub fn checkout_branch(state: State<'_, AppState>, name: String) -> Result<String, String> {
    with_repo(&state, |repo| {
        let summary = repo.checkout(name.trim()).map_err(err)?;
        Ok(format!(
            "Switched to {} at {}",
            summary.branch,
            short(&summary.commit)
        ))
    })
}

#[tauri::command(async)]
pub fn delete_branch(state: State<'_, AppState>, name: String) -> Result<(), String> {
    with_repo(&state, |repo| repo.delete_branch(name.trim()).map_err(err))
}

#[tauri::command(async)]
pub fn list_tags(state: State<'_, AppState>) -> Result<Vec<TagDto>, String> {
    with_repo(&state, |repo| {
        Ok(repo
            .list_tags()
            .map_err(err)?
            .iter()
            .map(TagDto::from)
            .collect())
    })
}

#[tauri::command(async)]
pub fn create_tag(
    state: State<'_, AppState>,
    name: String,
    message: Option<String>,
) -> Result<TagDto, String> {
    with_repo(&state, |repo| {
        let summary = repo
            .create_tag(name.trim(), "HEAD", message.as_deref())
            .map_err(err)?;
        Ok(TagDto {
            name: summary.name,
            commit: hex(&summary.commit),
            annotated: summary.annotated,
            message,
        })
    })
}

#[tauri::command(async)]
pub fn delete_tag(state: State<'_, AppState>, name: String) -> Result<(), String> {
    with_repo(&state, |repo| repo.delete_tag(name.trim()).map_err(err))
}

#[tauri::command(async)]
pub fn merge_branch(state: State<'_, AppState>, source: String) -> Result<MergeDto, String> {
    with_repo(&state, |repo| {
        let summary = repo.merge(source.trim(), None).map_err(err)?;
        Ok(MergeDto {
            outcome: merge_outcome(summary.outcome).to_string(),
            source: summary.source,
            commit: hex(&summary.commit),
            entries: summary.entries,
            conflicts: summary.conflicts.iter().map(ConflictDto::from).collect(),
            message: summary.message,
        })
    })
}

#[tauri::command(async)]
pub fn resolve_conflicts(state: State<'_, AppState>, side: String) -> Result<ResolveDto, String> {
    with_repo(&state, |repo| {
        let side = match side.as_str() {
            "ours" => ResolveSide::Ours,
            "theirs" => ResolveSide::Theirs,
            other => return Err(format!("unknown side: {other}")),
        };
        let summary = repo.resolve_all(side).map_err(err)?;
        Ok(ResolveDto {
            resolved: summary.resolved,
            removed: summary.removed,
        })
    })
}

#[tauri::command(async)]
pub fn merge_continue(
    state: State<'_, AppState>,
    message: Option<String>,
) -> Result<MergeDto, String> {
    with_repo(&state, |repo| {
        let summary = repo.merge_continue(message.as_deref()).map_err(err)?;
        Ok(MergeDto {
            outcome: merge_outcome(summary.outcome).to_string(),
            source: summary.source,
            commit: hex(&summary.commit),
            entries: summary.entries,
            conflicts: summary.conflicts.iter().map(ConflictDto::from).collect(),
            message: summary.message,
        })
    })
}

#[tauri::command(async)]
pub fn merge_abort(state: State<'_, AppState>) -> Result<String, String> {
    with_repo(&state, |repo| {
        let summary = repo.merge_abort().map_err(err)?;
        Ok(format!(
            "Merge aborted, {} path(s) restored",
            summary.applied.restored
        ))
    })
}
