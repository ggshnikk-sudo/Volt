//! Immutable trees, commits and the comparison logic behind `status`/`diff`.
//! The mutable `entries` table is the index; committed `tree_entries` never change.

use std::collections::{BTreeSet, HashMap};

use blake3::Hasher;

use crate::error::Result;
use crate::hash::Hash;
use crate::meta::db::EntryRow;
use crate::path::RawPath;

const TREE_DOMAIN: &[u8] = b"volt-tree-v1\0";
const COMMIT_DOMAIN: &[u8] = b"volt-commit-v1\0";
/// Imported commits use a separate domain so their IDs are always fresh, even
/// when Git metadata happens to match a native Volt commit exactly.
const IMPORT_COMMIT_DOMAIN: &[u8] = b"volt-git-import-commit-v1\0";

fn optional_hash(bytes: Option<&[u8]>) -> Option<Hash> {
    bytes.and_then(|slice| slice.try_into().ok())
}

fn update_text(hasher: &mut Hasher, text: &str) {
    hasher.update(&(text.len() as u64).to_le_bytes());
    hasher.update(text.as_bytes());
}

fn update_bytes(hasher: &mut Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn update_option_text(hasher: &mut Hasher, value: Option<&str>) {
    match value {
        Some(text) => {
            hasher.update(&[1]);
            update_text(hasher, text);
        }
        None => {
            hasher.update(&[0]);
        }
    }
}

fn update_option_bytes(hasher: &mut Hasher, value: Option<&[u8]>) {
    match value {
        Some(bytes) => {
            hasher.update(&[1]);
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        None => {
            hasher.update(&[0]);
        }
    }
}

fn update_option_i64(hasher: &mut Hasher, value: Option<i64>) {
    match value {
        Some(number) => {
            hasher.update(&[1]);
            hasher.update(&number.to_le_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
}

/// Deterministic ID of a committed snapshot: sorted paths + full stored metadata.
pub fn tree_hash(entries: &[EntryRow]) -> Result<Hash> {
    let mut sorted: Vec<&EntryRow> = entries.iter().collect();
    sorted.sort_by(|left, right| left.path.cmp(&right.path));

    let mut hasher = Hasher::new();
    hasher.update(TREE_DOMAIN);
    for entry in sorted {
        update_bytes(&mut hasher, entry.path.as_bytes());
        update_text(&mut hasher, &entry.kind);
        update_option_bytes(&mut hasher, entry.file_id.as_deref());
        hasher.update(&entry.mode.to_le_bytes());
        update_option_i64(&mut hasher, entry.uid);
        update_option_i64(&mut hasher, entry.gid);
        hasher.update(&entry.mtime_ns.to_le_bytes());
        hasher.update(&entry.size.to_le_bytes());
        update_option_text(&mut hasher, entry.symlink_target.as_deref());
        update_option_bytes(&mut hasher, entry.xattrs.as_deref());
        update_option_bytes(
            &mut hasher,
            entry.gitlink_sha.as_ref().map(|sha| sha.as_slice()),
        );
    }
    Ok(hasher.finalize().into())
}

/// Commit ID includes history and message, so the same tree can have many commits.
///
/// Kept as a wrapper so every existing single-parent commit ID stays byte-identical.
pub fn commit_hash(
    parent: Option<&Hash>,
    tree: &Hash,
    message: &str,
    author: &str,
    created_at: i64,
) -> Hash {
    let parents: &[Hash] = match parent {
        Some(hash) => std::slice::from_ref(hash),
        None => &[],
    };
    commit_hash_parents(parents, tree, message, author, created_at)
}

/// Multi-parent commit IDs use a distinct marker so they can never collide with
/// the legacy `[0]`/`[1]` single-parent encodings.
pub fn commit_hash_parents(
    parents: &[Hash],
    tree: &Hash,
    message: &str,
    author: &str,
    created_at: i64,
) -> Hash {
    commit_hash_domain(COMMIT_DOMAIN, parents, tree, message, author, created_at)
}

/// Commit ID for a Git import. The different domain guarantees a fresh Volt ID.
pub fn commit_hash_imported(
    parents: &[Hash],
    tree: &Hash,
    message: &str,
    author: &str,
    created_at: i64,
) -> Hash {
    commit_hash_domain(
        IMPORT_COMMIT_DOMAIN,
        parents,
        tree,
        message,
        author,
        created_at,
    )
}

fn commit_hash_domain(
    domain: &[u8],
    parents: &[Hash],
    tree: &Hash,
    message: &str,
    author: &str,
    created_at: i64,
) -> Hash {
    let mut hasher = Hasher::new();
    hasher.update(domain);
    match parents {
        [] => {
            hasher.update(&[0]);
        }
        [only] => {
            hasher.update(&[1]);
            hasher.update(only);
        }
        many => {
            hasher.update(&[2]);
            let count = u32::try_from(many.len()).unwrap_or(u32::MAX);
            hasher.update(&count.to_le_bytes());
            for parent in many {
                hasher.update(parent);
            }
        }
    }
    hasher.update(tree);
    update_text(&mut hasher, message);
    update_text(&mut hasher, author);
    hasher.update(&created_at.to_le_bytes());
    hasher.finalize().into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Deleted,
    Content,
    Metadata,
    Type,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: RawPath,
    pub kind: ChangeKind,
    pub old: Option<EntryRow>,
    pub new: Option<EntryRow>,
}

impl Change {
    pub fn old_id(&self) -> Option<Hash> {
        optional_hash(self.old.as_ref()?.file_id.as_deref())
    }

    pub fn new_id(&self) -> Option<Hash> {
        optional_hash(self.new.as_ref()?.file_id.as_deref())
    }
}

/// Compare two snapshots. Order is deterministic: paths sorted lexicographically.
pub fn compare(old: &[EntryRow], new: &[EntryRow]) -> Result<Vec<Change>> {
    let old_map: HashMap<&RawPath, &EntryRow> =
        old.iter().map(|entry| (&entry.path, entry)).collect();
    let new_map: HashMap<&RawPath, &EntryRow> =
        new.iter().map(|entry| (&entry.path, entry)).collect();

    let mut paths: BTreeSet<&RawPath> = BTreeSet::new();
    paths.extend(old_map.keys());
    paths.extend(new_map.keys());

    let mut changes = Vec::new();
    for path in paths {
        match (old_map.get(path), new_map.get(path)) {
            (Some(before), Some(after)) if before == after => {}
            (Some(before), Some(after)) => {
                let kind = if before.kind != after.kind {
                    ChangeKind::Type
                } else if before.file_id != after.file_id || before.gitlink_sha != after.gitlink_sha
                {
                    ChangeKind::Content
                } else {
                    ChangeKind::Metadata
                };
                changes.push(Change {
                    path: (*path).clone(),
                    kind,
                    old: Some((*before).clone()),
                    new: Some((*after).clone()),
                });
            }
            (None, Some(after)) => changes.push(Change {
                path: (*path).clone(),
                kind: ChangeKind::Added,
                old: None,
                new: Some((*after).clone()),
            }),
            (Some(before), None) => changes.push(Change {
                path: (*path).clone(),
                kind: ChangeKind::Deleted,
                old: Some((*before).clone()),
                new: None,
            }),
            (None, None) => {}
        }
    }
    Ok(changes)
}

/// Which part of one path both sides changed incompatibly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictField {
    Kind,
    Content,
    Mode,
    Uid,
    Gid,
    Mtime,
    SymlinkTarget,
    Xattrs,
    DeleteModify,
    AddAdd,
}

impl ConflictField {
    /// Stable token used in SQL and translated by the CLI.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kind => "kind",
            Self::Content => "content",
            Self::Mode => "mode",
            Self::Uid => "uid",
            Self::Gid => "gid",
            Self::Mtime => "mtime",
            Self::SymlinkTarget => "symlink_target",
            Self::Xattrs => "xattrs",
            Self::DeleteModify => "delete_modify",
            Self::AddAdd => "add_add",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeConflict {
    pub path: RawPath,
    pub fields: Vec<ConflictField>,
}

impl MergeConflict {
    /// Comma-separated stable tokens, e.g. `content,mode`.
    pub fn reason(&self) -> String {
        self.fields
            .iter()
            .map(|field| field.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[derive(Debug, Default)]
pub struct MergeResult {
    /// Entries that can be staged directly. Conflict paths are intentionally absent.
    pub entries: Vec<EntryRow>,
    pub conflicts: Vec<MergeConflict>,
}

fn push_conflict(field: ConflictField, fields: &mut Vec<ConflictField>) {
    if !fields.contains(&field) {
        fields.push(field);
    }
}

/// Field-level three-way choice. A field changed by only one side wins; both
/// sides changing it differently is reported instead of silently overwritten.
fn merge_field<T: Clone + PartialEq>(
    base: &T,
    ours: &T,
    theirs: &T,
    field: ConflictField,
    slot: &mut T,
    fields: &mut Vec<ConflictField>,
) {
    if ours == base {
        *slot = theirs.clone();
    } else if theirs != base && ours != theirs {
        push_conflict(field, fields);
    }
}

fn merge_present(
    base: &EntryRow,
    ours: &EntryRow,
    theirs: &EntryRow,
) -> (Option<EntryRow>, Vec<ConflictField>) {
    if base == ours {
        return (Some(theirs.clone()), Vec::new());
    }
    if base == theirs || ours == theirs {
        return (Some(ours.clone()), Vec::new());
    }
    if ours.kind != theirs.kind {
        return (None, vec![ConflictField::Kind]);
    }

    let mut merged = ours.clone();
    let mut fields = Vec::new();
    // Writing different content almost always changes mtime. Reporting that as a
    // second conflict would only duplicate the content conflict.
    let mut content_conflict = false;

    match ours.kind.as_str() {
        "file" => {
            let base_content = (&base.file_id, base.size);
            let our_content = (&ours.file_id, ours.size);
            let their_content = (&theirs.file_id, theirs.size);
            if our_content == base_content {
                merged.file_id = theirs.file_id.clone();
                merged.size = theirs.size;
            } else if their_content != base_content && our_content != their_content {
                push_conflict(ConflictField::Content, &mut fields);
                content_conflict = true;
            }
        }
        "symlink" => merge_field(
            &base.symlink_target,
            &ours.symlink_target,
            &theirs.symlink_target,
            ConflictField::SymlinkTarget,
            &mut merged.symlink_target,
            &mut fields,
        ),
        "gitlink" => {
            if ours.gitlink_sha == base.gitlink_sha {
                merged.gitlink_sha = theirs.gitlink_sha;
            } else if theirs.gitlink_sha != base.gitlink_sha
                && ours.gitlink_sha != theirs.gitlink_sha
            {
                push_conflict(ConflictField::Content, &mut fields);
                content_conflict = true;
            }
        }
        _ => {}
    }

    merge_field(
        &base.mode,
        &ours.mode,
        &theirs.mode,
        ConflictField::Mode,
        &mut merged.mode,
        &mut fields,
    );
    merge_field(
        &base.uid,
        &ours.uid,
        &theirs.uid,
        ConflictField::Uid,
        &mut merged.uid,
        &mut fields,
    );
    merge_field(
        &base.gid,
        &ours.gid,
        &theirs.gid,
        ConflictField::Gid,
        &mut merged.gid,
        &mut fields,
    );
    if !content_conflict {
        merge_field(
            &base.mtime_ns,
            &ours.mtime_ns,
            &theirs.mtime_ns,
            ConflictField::Mtime,
            &mut merged.mtime_ns,
            &mut fields,
        );
    }
    merge_field(
        &base.xattrs,
        &ours.xattrs,
        &theirs.xattrs,
        ConflictField::Xattrs,
        &mut merged.xattrs,
        &mut fields,
    );

    if fields.is_empty() {
        (Some(merged), fields)
    } else {
        (None, fields)
    }
}

/// Three-way merge over immutable tree entries. Paths are handled as whole
/// entries (no line-level text merge), but file content and each metadata field
/// are combined independently when only one side touched them.
pub fn merge_trees(
    base: &[EntryRow],
    ours: &[EntryRow],
    theirs: &[EntryRow],
) -> Result<MergeResult> {
    let base_map: HashMap<&RawPath, &EntryRow> = base.iter().map(|e| (&e.path, e)).collect();
    let our_map: HashMap<&RawPath, &EntryRow> = ours.iter().map(|e| (&e.path, e)).collect();
    let their_map: HashMap<&RawPath, &EntryRow> = theirs.iter().map(|e| (&e.path, e)).collect();

    let mut paths: BTreeSet<&RawPath> = BTreeSet::new();
    paths.extend(base_map.keys());
    paths.extend(our_map.keys());
    paths.extend(their_map.keys());

    let mut result = MergeResult::default();
    for path in paths {
        let base_entry = base_map.get(path).copied();
        let our_entry = our_map.get(path).copied();
        let their_entry = their_map.get(path).copied();

        match (base_entry, our_entry, their_entry) {
            (_, Some(ours), Some(theirs)) if ours == theirs => {
                result.entries.push(ours.clone());
            }
            (Some(base), Some(ours), Some(theirs)) => {
                let (merged, fields) = merge_present(base, ours, theirs);
                match merged {
                    Some(entry) => result.entries.push(entry),
                    None => result.conflicts.push(MergeConflict {
                        path: (*path).clone(),
                        fields,
                    }),
                }
            }
            (None, Some(ours), None) => result.entries.push(ours.clone()),
            (None, None, Some(theirs)) => result.entries.push(theirs.clone()),
            (None, Some(_), Some(_)) => result.conflicts.push(MergeConflict {
                path: (*path).clone(),
                fields: vec![ConflictField::AddAdd],
            }),
            (Some(base), Some(ours), None) if ours == base => result.entries.push(ours.clone()),
            (Some(_), Some(_), None) => result.conflicts.push(MergeConflict {
                path: (*path).clone(),
                fields: vec![ConflictField::DeleteModify],
            }),
            (Some(base), None, Some(theirs)) if theirs == base => {}
            (Some(_), None, Some(_)) => result.conflicts.push(MergeConflict {
                path: (*path).clone(),
                fields: vec![ConflictField::DeleteModify],
            }),
            (Some(_), None, None) => {}
            (None, None, None) => {}
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, file_id: Option<Hash>, mode: u32) -> EntryRow {
        EntryRow {
            path: RawPath::from_text(path).unwrap(),
            file_id: file_id.map(|hash| hash.to_vec()),
            kind: "file".to_string(),
            mode,
            uid: None,
            gid: None,
            mtime_ns: 0,
            size: 5,
            symlink_target: None,
            xattrs: None,
            gitlink_sha: None,
        }
    }

    #[test]
    fn tree_hash_depends_on_order_independent_paths_and_metadata() {
        let a = entry("a", Some([1; 32]), 0o100644);
        let b = entry("b", Some([2; 32]), 0o100755);
        assert_eq!(
            tree_hash(&[a.clone(), b.clone()]).unwrap(),
            tree_hash(&[b.clone(), a.clone()]).unwrap()
        );

        let mut changed = b.clone();
        changed.mode = 0o100644;
        assert_ne!(
            tree_hash(&[a.clone(), b]).unwrap(),
            tree_hash(&[a, changed]).unwrap()
        );
    }

    #[test]
    fn tree_hash_and_compare_see_xattr_changes() {
        let base = entry("a", Some([1; 32]), 0o100644);
        let mut with_xattrs = base.clone();
        with_xattrs.xattrs = Some(vec![1, 2, 3]);

        assert_ne!(
            tree_hash(std::slice::from_ref(&base)).unwrap(),
            tree_hash(std::slice::from_ref(&with_xattrs)).unwrap()
        );

        let changes = compare(
            std::slice::from_ref(&base),
            std::slice::from_ref(&with_xattrs),
        )
        .unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Metadata);
        assert_eq!(changes[0].old.as_ref().unwrap().xattrs, None);
        assert_eq!(changes[0].new.as_ref().unwrap().xattrs, with_xattrs.xattrs);
    }

    #[test]
    fn compare_classifies_content_and_metadata() {
        let before = entry("a", Some([1; 32]), 0o100644);
        let mut content = before.clone();
        content.file_id = Some([2; 32].to_vec());
        let mut metadata = before.clone();
        metadata.mode = 0o100755;

        let changes = compare(std::slice::from_ref(&before), &[content, metadata.clone()]).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Metadata);
        assert_eq!(changes[0].new.as_ref().unwrap(), &metadata);

        let added = compare(&[], std::slice::from_ref(&before)).unwrap();
        assert_eq!(added[0].kind, ChangeKind::Added);
        let deleted = compare(std::slice::from_ref(&before), &[]).unwrap();
        assert_eq!(deleted[0].kind, ChangeKind::Deleted);
    }

    #[test]
    fn multi_parent_commit_hash_keeps_single_parent_encoding() {
        let tree = [3; 32];
        let parent = [4; 32];
        let second = [5; 32];
        let legacy = commit_hash(Some(&parent), &tree, "m", "a", 7);
        assert_eq!(
            legacy,
            commit_hash_parents(std::slice::from_ref(&parent), &tree, "m", "a", 7)
        );
        assert_ne!(
            legacy,
            commit_hash_parents(&[parent, second], &tree, "m", "a", 7)
        );
        assert_eq!(
            commit_hash(None, &tree, "m", "a", 7),
            commit_hash_parents(&[], &tree, "m", "a", 7)
        );
    }

    #[test]
    fn merge_trees_combines_independent_content_and_metadata_changes() {
        let base = entry("a", Some([1; 32]), 0o100644);
        let mut ours = base.clone();
        ours.file_id = Some([2; 32].to_vec());
        let mut theirs = base.clone();
        theirs.mode = 0o100755;

        let result = merge_trees(
            std::slice::from_ref(&base),
            std::slice::from_ref(&ours),
            std::slice::from_ref(&theirs),
        )
        .unwrap();
        assert!(result.conflicts.is_empty());
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].file_id, ours.file_id);
        assert_eq!(result.entries[0].mode, theirs.mode);
    }

    #[test]
    fn merge_trees_reports_content_and_delete_modify_conflicts() {
        let base = entry("a", Some([1; 32]), 0o100644);
        let mut ours = base.clone();
        ours.file_id = Some([2; 32].to_vec());
        ours.mtime_ns = 1;
        let mut theirs = base.clone();
        theirs.file_id = Some([3; 32].to_vec());
        theirs.mtime_ns = 2;

        let both_changed = merge_trees(
            std::slice::from_ref(&base),
            std::slice::from_ref(&ours),
            std::slice::from_ref(&theirs),
        )
        .unwrap();
        assert_eq!(both_changed.conflicts.len(), 1);
        assert_eq!(both_changed.conflicts[0].path, "a");
        assert_eq!(
            both_changed.conflicts[0].fields,
            vec![ConflictField::Content]
        );
        assert!(both_changed.entries.is_empty());

        let deleted_theirs = merge_trees(
            std::slice::from_ref(&base),
            std::slice::from_ref(&ours),
            &[],
        )
        .unwrap();
        assert_eq!(deleted_theirs.conflicts.len(), 1);
        assert_eq!(
            deleted_theirs.conflicts[0].fields,
            vec![ConflictField::DeleteModify]
        );
    }
}
