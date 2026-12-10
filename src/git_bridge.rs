//! Metadata sidecar for the Git bridge.
//!
//! Git trees cannot carry ownership, timestamps, extended attributes or the
//! full Unix mode. Volt stores that snapshot in `refs/notes/volt`, keyed by the
//! Git commit SHA. The notes ref travels with ordinary pushes and clones, so an
//! export/import round trip preserves the metadata that Git itself drops.
//!
//! The payload is a compact binary blob. Paths, symlink targets and xattr
//! blobs are length-prefixed byte strings, so a later non-UTF-8 path milestone
//! can reuse the format without changing the framing.

use std::collections::BTreeMap;

use crate::error::{Error, Result};
use crate::git::{from_hex, to_hex, GitRepo, Ident, Sha, TreeEntry};
use crate::meta::db::EntryRow;
use crate::path::RawPath;

/// Ref used for the metadata sidecar. The `volt` namespace keeps it separate
/// from `refs/notes/commits` and other note writers.
pub const NOTES_REF: &str = "refs/notes/volt";
pub const FORMAT: &[u8] = b"volt-bridge-v1\0";

const MAX_ENTRIES: usize = 1_000_000;
const MAX_FIELD: usize = 64 * 1024 * 1024;

fn malformed(message: impl Into<String>) -> Error {
    Error::Git(format!(
        "malformed Volt bridge metadata: {}",
        message.into()
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeKind {
    File,
    Symlink,
    Dir,
}

impl BridgeKind {
    fn code(self) -> u8 {
        match self {
            Self::File => 0,
            Self::Symlink => 1,
            Self::Dir => 2,
        }
    }

    fn from_code(code: u8) -> Result<Self> {
        match code {
            0 => Ok(Self::File),
            1 => Ok(Self::Symlink),
            2 => Ok(Self::Dir),
            other => Err(malformed(format!("unknown entry kind {other}"))),
        }
    }

    fn from_row_kind(kind: &str) -> Result<Self> {
        match kind {
            "file" => Ok(Self::File),
            "symlink" => Ok(Self::Symlink),
            "dir" => Ok(Self::Dir),
            other => Err(malformed(format!("unknown entry kind {other:?}"))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Symlink => "symlink",
            Self::Dir => "dir",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeEntry {
    pub path: RawPath,
    pub kind: BridgeKind,
    pub mode: u32,
    pub uid: Option<i64>,
    pub gid: Option<i64>,
    pub mtime_ns: i64,
    pub size: u64,
    pub symlink_target: Option<String>,
    pub xattrs: Option<Vec<u8>>,
}

impl BridgeEntry {
    pub fn to_row(&self) -> EntryRow {
        EntryRow {
            path: self.path.clone(),
            file_id: None,
            kind: self.kind.as_str().to_string(),
            mode: self.mode,
            uid: self.uid,
            gid: self.gid,
            mtime_ns: self.mtime_ns,
            size: self.size,
            symlink_target: self.symlink_target.clone(),
            xattrs: self.xattrs.clone(),
            gitlink_sha: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BridgeMetadata {
    pub entries: Vec<BridgeEntry>,
}

impl BridgeMetadata {
    pub fn from_rows(rows: &[EntryRow]) -> Result<Self> {
        let mut entries = Vec::with_capacity(rows.len());
        for row in rows {
            // Gitlinks carry their own commit SHA in the Git tree, so they do
            // not need the metadata sidecar (and the wire format stays v1).
            if row.kind == "gitlink" {
                continue;
            }
            entries.push(BridgeEntry {
                path: row.path.clone(),
                kind: BridgeKind::from_row_kind(&row.kind)?,
                mode: row.mode,
                uid: row.uid,
                gid: row.gid,
                mtime_ns: row.mtime_ns,
                size: row.size,
                symlink_target: row.symlink_target.clone(),
                xattrs: row.xattrs.clone(),
            });
        }
        Ok(Self { entries })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut blob = Vec::new();
        blob.extend_from_slice(FORMAT);
        write_len(&mut blob, self.entries.len())?;
        for entry in &self.entries {
            blob.push(entry.kind.code());
            blob.extend_from_slice(&entry.mode.to_le_bytes());
            write_option_i64(&mut blob, entry.uid);
            write_option_i64(&mut blob, entry.gid);
            blob.extend_from_slice(&entry.mtime_ns.to_le_bytes());
            blob.extend_from_slice(&entry.size.to_le_bytes());
            write_bytes(&mut blob, entry.path.as_bytes())?;
            match entry.symlink_target.as_deref() {
                Some(target) => {
                    blob.push(1);
                    write_bytes(&mut blob, target.as_bytes())?;
                }
                None => blob.push(0),
            }
            match entry.xattrs.as_deref() {
                Some(value) => {
                    blob.push(1);
                    write_bytes(&mut blob, value)?;
                }
                None => blob.push(0),
            }
        }
        Ok(blob)
    }

    pub fn decode(blob: &[u8]) -> Result<Self> {
        if !blob.starts_with(FORMAT) {
            return Err(malformed("unknown format marker"));
        }
        let mut cursor = Cursor {
            bytes: blob,
            position: FORMAT.len(),
        };
        let count = cursor.len()?;
        if count > MAX_ENTRIES {
            return Err(malformed("too many entries"));
        }
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let kind = BridgeKind::from_code(cursor.u8()?)?;
            let mode = cursor.u32()?;
            let uid = cursor.option_i64()?;
            let gid = cursor.option_i64()?;
            let mtime_ns = cursor.i64()?;
            let size = cursor.u64()?;
            let path = RawPath::from_bytes(cursor.bytes()?.to_vec())
                .map_err(|_| malformed("invalid path"))?;
            let symlink_target = cursor
                .option_bytes()?
                .map(|bytes| {
                    std::str::from_utf8(bytes)
                        .map(str::to_string)
                        .map_err(|_| malformed("non-UTF-8 symlink target"))
                })
                .transpose()?;
            let xattrs = cursor.option_bytes()?.map(<[u8]>::to_vec);
            entries.push(BridgeEntry {
                path,
                kind,
                mode,
                uid,
                gid,
                mtime_ns,
                size,
                symlink_target,
                xattrs,
            });
        }
        if cursor.position != blob.len() {
            return Err(malformed("trailing bytes"));
        }
        Ok(Self { entries })
    }
}

fn write_len(blob: &mut Vec<u8>, length: usize) -> Result<()> {
    let length = u32::try_from(length).map_err(|_| malformed("field is too long"))?;
    blob.extend_from_slice(&length.to_le_bytes());
    Ok(())
}

fn write_bytes(blob: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_FIELD {
        return Err(malformed("field is too large"));
    }
    write_len(blob, bytes.len())?;
    blob.extend_from_slice(bytes);
    Ok(())
}

fn write_option_i64(blob: &mut Vec<u8>, value: Option<i64>) {
    match value {
        Some(value) => {
            blob.push(1);
            blob.extend_from_slice(&value.to_le_bytes());
        }
        None => blob.push(0),
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self
            .position
            .checked_add(count)
            .ok_or_else(|| malformed("offset overflow"))?;
        let slice = self
            .bytes
            .get(self.position..end)
            .ok_or_else(|| malformed("truncated payload"))?;
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("exactly four bytes"),
        ))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("exactly eight bytes"),
        ))
    }

    fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(
            self.take(8)?.try_into().expect("exactly eight bytes"),
        ))
    }

    fn len(&mut self) -> Result<usize> {
        Ok(self.u32()? as usize)
    }

    fn bytes(&mut self) -> Result<&'a [u8]> {
        let length = self.len()?;
        if length > MAX_FIELD {
            return Err(malformed("field is too large"));
        }
        self.take(length)
    }

    fn option_i64(&mut self) -> Result<Option<i64>> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.i64()?)),
            other => Err(malformed(format!("invalid option marker {other}"))),
        }
    }

    fn option_bytes(&mut self) -> Result<Option<&'a [u8]>> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.bytes()?)),
            other => Err(malformed(format!("invalid option marker {other}"))),
        }
    }
}

/// Accumulates one metadata snapshot per exported Git commit and writes the
/// contiguous notes tree after the commit walk.
pub struct NotesWriter<'a> {
    git: &'a GitRepo,
    notes: BTreeMap<Sha, Vec<u8>>,
}

impl<'a> NotesWriter<'a> {
    pub fn new(git: &'a GitRepo) -> Self {
        Self {
            git,
            notes: BTreeMap::new(),
        }
    }

    pub fn record(&mut self, commit: &Sha, rows: &[EntryRow]) -> Result<()> {
        let metadata = BridgeMetadata::from_rows(rows)?;
        self.notes.insert(*commit, metadata.encode()?);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    pub fn finish(&self, ident: &Ident) -> Result<()> {
        if self.notes.is_empty() {
            return Ok(());
        }
        let mut entries = Vec::with_capacity(self.notes.len());
        for (commit, bytes) in &self.notes {
            let sha = self.git.write_bytes("blob", bytes)?;
            entries.push(TreeEntry {
                mode: 0o100644,
                name: RawPath::from_text(&to_hex(commit)).unwrap(),
                sha,
            });
        }
        let tree = self.git.write_tree(&entries)?;
        let commit =
            self.git
                .write_commit(&tree, &[], ident, ident, "volt: Git bridge metadata\n")?;
        self.git.set_ref(NOTES_REF, &commit)
    }
}

/// Read the notes sidecar. A missing ref is not an error: plain Git
/// repositories have no bridge metadata.
pub fn read_notes(git: &GitRepo) -> Result<Option<BTreeMap<Sha, BridgeMetadata>>> {
    let notes_commit = match git.resolve_ref(NOTES_REF) {
        Ok(sha) => sha,
        Err(_) => return Ok(None),
    };
    let data = git.read_commit(&notes_commit)?;
    let mut blobs = Vec::new();
    collect_notes(git, &data.tree, b"", &mut blobs)?;
    let mut notes = BTreeMap::new();
    for (commit, blob) in blobs {
        let bytes = git.read_blob_bytes(&blob)?;
        if bytes.len() > MAX_FIELD {
            return Err(malformed("note is too large"));
        }
        notes.insert(commit, BridgeMetadata::decode(&bytes)?);
    }
    Ok(Some(notes))
}

fn collect_notes(
    git: &GitRepo,
    tree: &Sha,
    prefix: &[u8],
    output: &mut Vec<(Sha, Sha)>,
) -> Result<()> {
    for entry in git.read_tree(tree)? {
        let mut name = prefix.to_vec();
        name.extend_from_slice(entry.name.as_bytes());
        if entry.is_tree() {
            collect_notes(git, &entry.sha, &name, output)?;
            continue;
        }
        // Notes trees may be flat (one 40-hex name) or fanned out
        // (`ab/cdef...`). Concatenating path components accepts both.
        if name.len() != 40 {
            continue;
        }
        let name = std::str::from_utf8(&name).map_err(|_| malformed("non-UTF-8 note name"))?;
        let commit = from_hex(name)?;
        output.push((commit, entry.sha));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> BridgeMetadata {
        BridgeMetadata {
            entries: vec![
                BridgeEntry {
                    path: RawPath::from_text("dir").unwrap(),
                    kind: BridgeKind::Dir,
                    mode: 0o040755,
                    uid: Some(1000),
                    gid: Some(1000),
                    mtime_ns: 1_700_000_000_123_456_700,
                    size: 0,
                    symlink_target: None,
                    xattrs: None,
                },
                BridgeEntry {
                    path: RawPath::from_text("dir/file.bin").unwrap(),
                    kind: BridgeKind::File,
                    mode: 0o100640,
                    uid: None,
                    gid: None,
                    mtime_ns: 0,
                    size: 42,
                    symlink_target: None,
                    xattrs: Some(b"volt-xattrs-v1\0data".to_vec()),
                },
                BridgeEntry {
                    path: RawPath::from_text("link").unwrap(),
                    kind: BridgeKind::Symlink,
                    mode: 0o120777,
                    uid: None,
                    gid: None,
                    mtime_ns: 0,
                    size: 8,
                    symlink_target: Some("dir/file.bin".to_string()),
                    xattrs: None,
                },
            ],
        }
    }

    #[test]
    fn metadata_roundtrips() {
        let metadata = sample();
        let blob = metadata.encode().unwrap();
        assert!(blob.starts_with(FORMAT));
        assert_eq!(BridgeMetadata::decode(&blob).unwrap(), metadata);
    }

    #[test]
    fn decode_rejects_truncated_and_trailing_payloads() {
        let blob = sample().encode().unwrap();
        assert!(BridgeMetadata::decode(&blob[..blob.len() - 1]).is_err());
        let mut longer = blob.clone();
        longer.push(0);
        assert!(BridgeMetadata::decode(&longer).is_err());
        assert!(BridgeMetadata::decode(b"not-volt").is_err());
    }

    #[test]
    fn rows_roundtrip_through_the_wire_format() {
        let rows = vec![EntryRow {
            path: RawPath::from_text("nested/file").unwrap(),
            file_id: Some(vec![7; 32]),
            kind: "file".to_string(),
            mode: 0o100755,
            uid: Some(501),
            gid: None,
            mtime_ns: 12,
            size: 3,
            symlink_target: None,
            xattrs: Some(vec![1, 2, 3]),
            gitlink_sha: None,
        }];
        let metadata = BridgeMetadata::from_rows(&rows).unwrap();
        let decoded = BridgeMetadata::decode(&metadata.encode().unwrap()).unwrap();
        assert_eq!(decoded.entries[0].to_row().path, "nested/file");
        assert_eq!(decoded.entries[0].uid, Some(501));
        assert_eq!(decoded.entries[0].xattrs.as_deref(), Some(&[1, 2, 3][..]));
    }

    #[test]
    fn notes_roundtrip_in_a_bare_repository() {
        let dir = tempfile::tempdir().unwrap();
        let git = GitRepo::init(dir.path(), "main").unwrap();
        let commit = [9u8; 20];
        let rows = vec![EntryRow {
            path: RawPath::from_text("a").unwrap(),
            file_id: None,
            kind: "dir".to_string(),
            mode: 0o040755,
            uid: None,
            gid: None,
            mtime_ns: 5,
            size: 0,
            symlink_target: None,
            xattrs: None,
            gitlink_sha: None,
        }];
        let mut writer = NotesWriter::new(&git);
        writer.record(&commit, &rows).unwrap();
        let ident = Ident {
            name: "Volt".to_string(),
            email: "volt@example.test".to_string(),
            timestamp: 1_700_000_000,
        };
        writer.finish(&ident).unwrap();

        let notes = read_notes(&git).unwrap().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes.get(&commit).unwrap(),
            &BridgeMetadata::from_rows(&rows).unwrap()
        );
    }
}
