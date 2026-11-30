//! Safe worktree mutations used by `restore` and `checkout`.
//! Every path is validated before it touches the filesystem: no absolute paths,
//! no `..`, no traversal through symlinked parent directories.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tempfile::NamedTempFile;

use crate::error::{Error, Result};
use crate::meta::db::EntryRow;
use crate::meta::xattrs;

/// Normalize a user- or SQL-supplied path to the stored `/` form.
pub fn normalize(input: &str) -> Result<String> {
    let mut parts = Vec::new();
    for component in Path::new(input).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(piece) => {
                let text = piece.to_string_lossy();
                if parts.is_empty() && text == ".volt" {
                    return Err(Error::InvalidPath(input.to_string()));
                }
                parts.push(text.into_owned());
            }
            _ => return Err(Error::InvalidPath(input.to_string())),
        }
    }
    if parts.is_empty() {
        return Err(Error::InvalidPath(input.to_string()));
    }
    Ok(parts.join("/"))
}

pub fn absolute(root: &Path, normalized: &str) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for part in normalized.split('/') {
        path.push(part);
    }
    Ok(path)
}

fn ensure_parents(root: &Path, abs: &Path) -> Result<()> {
    let relative = abs
        .strip_prefix(root)
        .map_err(|_| Error::OutsideRepo(abs.to_path_buf()))?;
    let parent = relative.parent().unwrap_or(Path::new(""));
    let mut current = root.to_path_buf();
    for component in parent.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(Error::InvalidPath(current.to_string_lossy().into_owned()));
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(Error::InvalidPath(current.to_string_lossy().into_owned()));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => fs::create_dir(&current)?,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Remove a file, symlink or directory tree. Returns `true` when something was removed.
pub fn remove(root: &Path, abs: &Path) -> Result<bool> {
    ensure_parents(root, abs)?;
    let metadata = match fs::symlink_metadata(abs) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if metadata.file_type().is_dir() {
        fs::remove_dir_all(abs)?;
    } else {
        fs::remove_file(abs)?;
    }
    Ok(true)
}

pub fn write_file(root: &Path, abs: &Path, data: &[u8]) -> Result<()> {
    ensure_parents(root, abs)?;
    remove(root, abs)?;

    let parent = abs
        .parent()
        .ok_or_else(|| Error::InvalidPath(abs.to_string_lossy().into_owned()))?;
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(data)?;
    temp.as_file_mut().sync_all()?;
    temp.persist(abs).map_err(|error| Error::Io(error.error))?;
    Ok(())
}

pub fn create_symlink(root: &Path, abs: &Path, target: &str) -> Result<()> {
    ensure_parents(root, abs)?;
    remove(root, abs)?;

    #[cfg(unix)]
    std::os::unix::fs::symlink(target, abs)?;

    #[cfg(windows)]
    {
        let target_path = Path::new(target);
        let resolved = if target_path.is_absolute() {
            target_path.to_path_buf()
        } else {
            abs.parent().unwrap_or(root).join(target_path)
        };
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(target, abs)?;
        } else {
            std::os::windows::fs::symlink_file(target, abs)?;
        }
    }

    #[cfg(not(any(unix, windows)))]
    let _ = target;

    Ok(())
}

/// Apply stored ownership, mtime, permissions and extended attributes.
/// Permissions are set after mtime: a read-only file cannot be opened for
/// writing to update its timestamp. Returns the number of paths whose metadata
/// could not be fully applied because of filesystem or privilege limits.
pub fn apply_metadata(abs: &Path, entry: &EntryRow) -> Result<usize> {
    let mut skipped = 0;

    #[cfg(unix)]
    {
        let ownership = if entry.kind != "symlink" {
            entry
                .uid
                .and_then(|value| u32::try_from(value).ok())
                .zip(entry.gid.and_then(|value| u32::try_from(value).ok()))
        } else {
            None
        };
        if let Some((uid, gid)) = ownership {
            match std::os::unix::fs::chown(abs, Some(uid), Some(gid)) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::PermissionDenied => skipped += 1,
                Err(error) => return Err(error.into()),
            }
        }
    }

    if !set_mtime(abs, entry)? {
        skipped += 1;
    }

    #[cfg(unix)]
    if entry.kind != "symlink" {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(abs, fs::Permissions::from_mode(entry.mode & 0o7777))?;
    }

    #[cfg(windows)]
    if entry.kind != "symlink" {
        let readonly = entry.mode & 0o222 == 0;
        let mut permissions = fs::metadata(abs)?.permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(abs, permissions)?;
    }

    if !xattrs::restore(abs, entry.xattrs.as_deref(), &entry.kind)? {
        skipped += 1;
    }

    Ok(skipped)
}

fn set_mtime(abs: &Path, entry: &EntryRow) -> Result<bool> {
    if entry.kind == "symlink" {
        return Ok(false);
    }
    let Some(time) = system_time(entry.mtime_ns) else {
        return Ok(false);
    };

    // Rust's File::open cannot open directories on Windows. Use the Win32
    // handle directly: FILE_FLAG_BACKUP_SEMANTICS allows directories and
    // FILE_WRITE_ATTRIBUTES permits SetFileTime.
    #[cfg(windows)]
    if entry.kind == "dir" {
        return win_dir_mtime::set(abs, entry.mtime_ns);
    }

    #[cfg(unix)]
    let file = if entry.kind == "dir" {
        fs::File::open(abs)?
    } else {
        fs::File::options().write(true).open(abs)?
    };

    #[cfg(not(any(unix, windows)))]
    if entry.kind == "dir" {
        return Ok(false);
    }

    #[cfg(not(unix))]
    let file = fs::File::options().write(true).open(abs)?;

    match file.set_modified(time) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
mod win_dir_mtime {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use crate::error::Result;

    const FILE_WRITE_ATTRIBUTES: u32 = 0x0000_0100;
    const FILE_SHARE_ALL: u32 = 0x0000_0007;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *mut c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: *mut c_void,
        ) -> *mut c_void;
        fn SetFileTime(
            file: *mut c_void,
            creation: *const FileTime,
            last_access: *const FileTime,
            last_write: *const FileTime,
        ) -> i32;
        fn CloseHandle(file: *mut c_void) -> i32;
    }

    pub(super) fn set(path: &Path, mtime_ns: i64) -> Result<bool> {
        // FILETIME counts 100 ns ticks since 1601-01-01; Unix counts seconds
        // since 1970-01-01. Reject timestamps outside the Win32 range.
        const UNIX_TO_WINDOWS_TICKS: i128 = 11_644_473_600i128 * 10_000_000;
        let ticks = UNIX_TO_WINDOWS_TICKS + i128::from(mtime_ns) / 100;
        if ticks < 0 || ticks > i128::from(u64::MAX) {
            return Ok(false);
        }
        let filetime = FileTime {
            low: ticks as u32,
            high: (ticks >> 32) as u32,
        };

        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated and lives for the whole call.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_WRITE_ATTRIBUTES,
                FILE_SHARE_ALL,
                null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                null_mut(),
            )
        };
        if handle == usize::MAX as *mut c_void {
            return Err(std::io::Error::last_os_error().into());
        }

        // SAFETY: `handle` is a valid file handle and `filetime` has the
        // layout expected by Win32.
        let written = unsafe { SetFileTime(handle, null(), null(), &filetime) };
        let error = (written == 0).then(std::io::Error::last_os_error);
        // SAFETY: the handle was returned by CreateFileW and closed exactly once.
        let closed = unsafe { CloseHandle(handle) };

        if let Some(error) = error {
            return Err(error.into());
        }
        if closed == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(true)
    }
}

fn system_time(nanoseconds: i64) -> Option<SystemTime> {
    if nanoseconds >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_nanos(nanoseconds as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_nanos(nanoseconds.unsigned_abs()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_accepts_relative_paths() {
        assert_eq!(normalize("./dir/file.txt").unwrap(), "dir/file.txt");
        assert!(matches!(normalize("a/b/../c"), Err(Error::InvalidPath(_))));
    }

    #[test]
    fn normalize_rejects_escapes_and_volt_dir() {
        for input in ["../x", "/etc/passwd", ".volt/config.toml", ""] {
            assert!(matches!(normalize(input), Err(Error::InvalidPath(_))));
        }
    }

    #[test]
    fn system_time_handles_both_epoch_sides() {
        assert!(system_time(0).is_some());
        assert!(system_time(1_000_000_000).is_some());
        assert!(system_time(-1).is_some());
    }
}
