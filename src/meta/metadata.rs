use std::fs::{self, Metadata};
use std::path::Path;

use crate::error::{Error, Result};
use crate::meta::xattrs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Symlink,
    Dir,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Symlink => "symlink",
            Self::Dir => "dir",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub kind: Kind,
    /// Full Unix mode, not just the executable bit.
    pub mode: u32,
    pub uid: Option<i64>,
    pub gid: Option<i64>,
    pub mtime_ns: i64,
    pub size: u64,
    pub symlink_target: Option<String>,
    /// Canonical xattr BLOB, or synthetic Windows attributes; `None` when empty.
    pub xattrs: Option<Vec<u8>>,
}

/// Use `symlink_metadata`: links are recorded, never followed.
pub fn capture(path: &Path) -> Result<FileMeta> {
    let metadata = fs::symlink_metadata(path)?;
    let file_type = metadata.file_type();

    let kind = if file_type.is_symlink() {
        Kind::Symlink
    } else if file_type.is_dir() {
        Kind::Dir
    } else if file_type.is_file() {
        Kind::File
    } else {
        return Err(Error::UnsupportedKind(path.to_path_buf()));
    };

    let (mode, uid, gid, mut mtime_ns) = platform_fields(&metadata);
    // Symlink timestamps are not restorable without dedicated APIs; recording
    // them would make every checkout look dirty.
    if kind == Kind::Symlink {
        mtime_ns = 0;
    }
    let xattrs = xattrs::capture(path, kind)?;
    let (size, symlink_target) = match kind {
        Kind::File => (metadata.len(), None),
        Kind::Symlink => {
            let target = fs::read_link(path)?;
            let text = target.to_string_lossy().into_owned();
            (text.len() as u64, Some(text))
        }
        Kind::Dir => (0, None),
    };

    Ok(FileMeta {
        kind,
        mode,
        uid,
        gid,
        mtime_ns,
        size,
        symlink_target,
        xattrs,
    })
}

#[cfg(unix)]
fn platform_fields(metadata: &Metadata) -> (u32, Option<i64>, Option<i64>, i64) {
    use std::os::unix::fs::MetadataExt;

    let seconds = metadata.mtime();
    let nanos = metadata.mtime_nsec();
    let mtime_ns = seconds.saturating_mul(1_000_000_000).saturating_add(nanos);
    (
        metadata.mode(),
        Some(i64::from(metadata.uid())),
        Some(i64::from(metadata.gid())),
        mtime_ns,
    )
}

#[cfg(windows)]
fn platform_fields(metadata: &Metadata) -> (u32, Option<i64>, Option<i64>, i64) {
    use std::time::UNIX_EPOCH;

    let mode = if metadata.file_type().is_symlink() {
        0o120_777
    } else if metadata.is_dir() {
        0o040_755
    } else if metadata.permissions().readonly() {
        0o100_444
    } else {
        0o100_644
    };
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_nanos()).ok())
        .unwrap_or(0);
    (mode, None, None, mtime_ns)
}

#[cfg(not(any(unix, windows)))]
fn platform_fields(metadata: &Metadata) -> (u32, Option<i64>, Option<i64>, i64) {
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_nanos()).ok())
        .unwrap_or(0);
    (0o100_644, None, None, mtime_ns)
}
