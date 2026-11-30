//! Capture and restore filesystem attributes that do not fit into `mode`.
//!
//! On Unix these are POSIX xattrs, read/written with the `l*` syscalls so that
//! symlinks are never followed. On Windows there are no POSIX xattrs, so we
//! store the restorable `FILE_ATTRIBUTE_*` bits under one reserved name.
//!
//! Both platforms use the same deterministic BLOB:
//!
//! ```text
//! b"volt-xattrs-v1\0" | u32_le count |
//!   (u32_le name_len | name | u32_le value_len | value) * count
//! ```
//!
//! Names are unique, non-empty and sorted bytewise. Empty attribute sets are
//! represented as SQL `NULL`, not as an empty BLOB.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use crate::error::{Error, Result};
use crate::meta::metadata::Kind;

const DOMAIN: &[u8] = b"volt-xattrs-v1\0";
const MAX_ENTRIES: usize = 65_536;
const MAX_NAME: usize = 64 * 1024;
const MAX_VALUE: usize = 16 * 1024 * 1024;

/// Reserved name of the synthetic Windows attribute entry.
#[cfg(windows)]
pub const WINDOWS_ATTRIBUTES_NAME: &[u8] = b"volt.windows.attributes";

#[cfg(windows)]
const ATTR_READONLY: u32 = 0x0000_0001;
#[cfg(windows)]
const ATTR_HIDDEN: u32 = 0x0000_0002;
#[cfg(windows)]
const ATTR_SYSTEM: u32 = 0x0000_0004;
#[cfg(windows)]
const ATTR_DIRECTORY: u32 = 0x0000_0010;
#[cfg(windows)]
const ATTR_ARCHIVE: u32 = 0x0000_0020;
#[cfg(windows)]
const ATTR_NORMAL: u32 = 0x0000_0080;
#[cfg(windows)]
const ATTR_NOT_CONTENT_INDEXED: u32 = 0x0000_2000;
#[cfg(windows)]
const RESTORABLE_ATTRIBUTES: u32 =
    ATTR_READONLY | ATTR_HIDDEN | ATTR_SYSTEM | ATTR_ARCHIVE | ATTR_NOT_CONTENT_INDEXED;

/// Canonical encoding: sorted names, duplicate names collapsed to the
/// lexicographically smallest value so the result never depends on the order
/// in which the filesystem returned the attributes.
pub fn encode(attributes: &[(Vec<u8>, Vec<u8>)]) -> Result<Option<Vec<u8>>> {
    let mut sorted: Vec<&(Vec<u8>, Vec<u8>)> = attributes.iter().collect();
    sorted.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));

    let mut map: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    for (name, value) in sorted {
        if name.is_empty() {
            return Err(Error::Config("xattr name must not be empty".to_string()));
        }
        if name.len() > MAX_NAME || value.len() > MAX_VALUE {
            return Err(Error::Config(
                "xattr name or value is too large".to_string(),
            ));
        }
        map.entry(name.clone()).or_insert_with(|| value.clone());
    }
    if map.is_empty() {
        return Ok(None);
    }
    if map.len() > MAX_ENTRIES {
        return Err(Error::Config("too many xattrs".to_string()));
    }

    let mut blob = Vec::with_capacity(DOMAIN.len() + 4);
    blob.extend_from_slice(DOMAIN);
    blob.extend_from_slice(&(map.len() as u32).to_le_bytes());
    for (name, value) in map {
        blob.extend_from_slice(&(name.len() as u32).to_le_bytes());
        blob.extend_from_slice(&name);
        blob.extend_from_slice(&(value.len() as u32).to_le_bytes());
        blob.extend_from_slice(&value);
    }
    Ok(Some(blob))
}

/// Parse a committed BLOB. Rejects non-canonical data so tree hashes cannot
/// depend on two different encodings of the same attribute set.
pub fn decode(blob: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let invalid = || Error::Config("malformed xattr blob".to_string());
    if blob.len() < DOMAIN.len() + 4 || &blob[..DOMAIN.len()] != DOMAIN {
        return Err(invalid());
    }
    let mut cursor = DOMAIN.len();
    let count = read_len(blob, &mut cursor)?;
    if count > MAX_ENTRIES {
        return Err(invalid());
    }

    let mut attributes = Vec::with_capacity(count);
    let mut previous: Option<&[u8]> = None;
    for _ in 0..count {
        let name = read_bytes(blob, &mut cursor, MAX_NAME)?;
        if name.is_empty() || previous.is_some_and(|last| last >= name) {
            return Err(invalid());
        }
        let value = read_bytes(blob, &mut cursor, MAX_VALUE)?;
        previous = Some(name);
        attributes.push((name.to_vec(), value.to_vec()));
    }
    if cursor != blob.len() {
        return Err(invalid());
    }
    Ok(attributes)
}

fn read_len(blob: &[u8], cursor: &mut usize) -> Result<usize> {
    let start = *cursor;
    let end = start
        .checked_add(4)
        .ok_or_else(|| Error::Config("malformed xattr blob: length overflow".to_string()))?;
    let bytes: [u8; 4] = blob
        .get(start..end)
        .ok_or_else(|| Error::Config("malformed xattr blob: truncated length".to_string()))?
        .try_into()
        .map_err(|_| Error::Config("malformed xattr blob".to_string()))?;
    *cursor = end;
    Ok(u32::from_le_bytes(bytes) as usize)
}

fn read_bytes<'a>(blob: &'a [u8], cursor: &mut usize, limit: usize) -> Result<&'a [u8]> {
    let len = read_len(blob, cursor)?;
    if len > limit {
        return Err(Error::Config(
            "malformed xattr blob: field too large".to_string(),
        ));
    }
    let end = cursor
        .checked_add(len)
        .ok_or_else(|| Error::Config("malformed xattr blob: offset overflow".to_string()))?;
    let bytes = blob
        .get(*cursor..end)
        .ok_or_else(|| Error::Config("malformed xattr blob: truncated field".to_string()))?;
    *cursor = end;
    Ok(bytes)
}

/// Capture attributes of a path, never following symlinks.
pub fn capture(path: &Path, kind: Kind) -> Result<Option<Vec<u8>>> {
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "netbsd"
    ))]
    {
        let _ = kind;
        capture_unix(path)
    }
    #[cfg(windows)]
    {
        capture_windows(path, kind)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "netbsd",
        windows
    )))]
    {
        let _ = (path, kind);
        Ok(None)
    }
}

/// Restore attributes from a committed BLOB. Returns `false` when the
/// filesystem refused some values (unsupported namespace, permissions, ...);
/// the caller reports that as a warning instead of failing the whole restore.
pub fn restore(path: &Path, blob: Option<&[u8]>, kind: &str) -> Result<bool> {
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "netbsd"
    ))]
    {
        let _ = kind;
        restore_unix(path, blob)
    }
    #[cfg(windows)]
    {
        restore_windows(path, blob, kind)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "netbsd",
        windows
    )))]
    {
        let _ = (path, blob, kind);
        Ok(blob.is_none())
    }
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "netbsd"))]
mod sys {
    use libc::{c_char, c_int, c_void, size_t, ssize_t};

    pub(super) unsafe fn list(path: *const c_char, buf: *mut c_char, size: size_t) -> ssize_t {
        libc::llistxattr(path, buf, size)
    }

    pub(super) unsafe fn get(
        path: *const c_char,
        name: *const c_char,
        value: *mut c_void,
        size: size_t,
    ) -> ssize_t {
        libc::lgetxattr(path, name, value, size)
    }

    pub(super) unsafe fn set(
        path: *const c_char,
        name: *const c_char,
        value: *const c_void,
        size: size_t,
    ) -> c_int {
        libc::lsetxattr(path, name, value, size, 0)
    }

    pub(super) unsafe fn remove(path: *const c_char, name: *const c_char) -> c_int {
        libc::lremovexattr(path, name)
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use libc::{c_char, c_int, c_void, size_t, ssize_t};

    pub(super) unsafe fn list(path: *const c_char, buf: *mut c_char, size: size_t) -> ssize_t {
        libc::listxattr(path, buf, size, libc::XATTR_NOFOLLOW)
    }

    pub(super) unsafe fn get(
        path: *const c_char,
        name: *const c_char,
        value: *mut c_void,
        size: size_t,
    ) -> ssize_t {
        libc::getxattr(path, name, value, size, 0, libc::XATTR_NOFOLLOW)
    }

    pub(super) unsafe fn set(
        path: *const c_char,
        name: *const c_char,
        value: *const c_void,
        size: size_t,
    ) -> c_int {
        libc::setxattr(path, name, value, size, 0, libc::XATTR_NOFOLLOW)
    }

    pub(super) unsafe fn remove(path: *const c_char, name: *const c_char) -> c_int {
        libc::removexattr(path, name, libc::XATTR_NOFOLLOW)
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "netbsd"
))]
fn c_path(path: &Path) -> Result<std::ffi::CString> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::InvalidPath(path.to_string_lossy().into_owned()))
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "netbsd"
))]
fn xattr_error(action: &str, path: &Path, error: io::Error) -> Error {
    Error::Xattr(format!("{action} on {}: {error}", path.display()))
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "netbsd"
))]
fn is_unsupported(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(code)
            if code == libc::ENOTSUP
                || code == libc::EOPNOTSUPP
                || code == libc::ENOSYS
                || code == libc::EINVAL
    )
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "netbsd"
))]
fn is_skippable(error: &io::Error) -> bool {
    is_unsupported(error)
        || matches!(error.kind(), io::ErrorKind::PermissionDenied)
        || matches!(error.raw_os_error(), Some(code) if code == libc::EROFS || code == libc::ENOENT)
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "netbsd"
))]
fn capture_unix(path: &Path) -> Result<Option<Vec<u8>>> {
    use std::ffi::c_void;

    let path_c = c_path(path)?;
    let needed = unsafe { sys::list(path_c.as_ptr(), std::ptr::null_mut(), 0) };
    if needed < 0 {
        let error = io::Error::last_os_error();
        return if is_unsupported(&error) {
            Ok(None)
        } else {
            Err(xattr_error("listing xattrs", path, error))
        };
    }
    if needed == 0 {
        return Ok(None);
    }

    let mut buffer = vec![0u8; needed as usize];
    let written = unsafe {
        sys::list(
            path_c.as_ptr(),
            buffer.as_mut_ptr().cast::<libc::c_char>(),
            buffer.len(),
        )
    };
    if written < 0 {
        let error = io::Error::last_os_error();
        return if is_unsupported(&error) {
            Ok(None)
        } else {
            Err(xattr_error("listing xattrs", path, error))
        };
    }
    buffer.truncate(written as usize);

    let mut attributes = Vec::new();
    for raw_name in buffer.split(|byte| *byte == 0) {
        if raw_name.is_empty() {
            continue;
        }
        let name = std::ffi::CString::new(raw_name)
            .map_err(|_| Error::Config("xattr name contains NUL".to_string()))?;
        let size = unsafe { sys::get(path_c.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if size < 0 {
            let error = io::Error::last_os_error();
            if is_unsupported(&error) || error.raw_os_error() == Some(libc::ENOENT) {
                continue;
            }
            return Err(xattr_error("reading xattr", path, error));
        }
        let mut value = vec![0u8; size as usize];
        let read = unsafe {
            sys::get(
                path_c.as_ptr(),
                name.as_ptr(),
                value.as_mut_ptr().cast::<c_void>(),
                value.len(),
            )
        };
        if read < 0 {
            let error = io::Error::last_os_error();
            if is_unsupported(&error) || error.raw_os_error() == Some(libc::ENOENT) {
                continue;
            }
            return Err(xattr_error("reading xattr", path, error));
        }
        value.truncate(read as usize);
        attributes.push((raw_name.to_vec(), value));
    }
    encode(&attributes)
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "netbsd"
))]
fn restore_unix(path: &Path, blob: Option<&[u8]>) -> Result<bool> {
    use std::collections::HashSet;
    use std::ffi::c_void;

    let target = match blob {
        Some(blob) => decode(blob)?,
        None => Vec::new(),
    };

    let path_c = c_path(path)?;
    let needed = unsafe { sys::list(path_c.as_ptr(), std::ptr::null_mut(), 0) };
    if needed < 0 {
        let error = io::Error::last_os_error();
        return if is_unsupported(&error) || error.kind() == io::ErrorKind::NotFound {
            Ok(target.is_empty())
        } else {
            Err(xattr_error("listing xattrs", path, error))
        };
    }

    let mut buffer = vec![0u8; needed as usize];
    if needed > 0 {
        let written = unsafe {
            sys::list(
                path_c.as_ptr(),
                buffer.as_mut_ptr().cast::<libc::c_char>(),
                buffer.len(),
            )
        };
        if written < 0 {
            let error = io::Error::last_os_error();
            return Err(xattr_error("listing xattrs", path, error));
        }
        buffer.truncate(written as usize);
    }

    let wanted: HashSet<&[u8]> = target.iter().map(|(name, _)| name.as_slice()).collect();
    let mut skipped = false;
    for raw_name in buffer.split(|byte| *byte == 0) {
        if raw_name.is_empty() || wanted.contains(raw_name) {
            continue;
        }
        let Ok(name) = std::ffi::CString::new(raw_name) else {
            continue;
        };
        if unsafe { sys::remove(path_c.as_ptr(), name.as_ptr()) } != 0 {
            let error = io::Error::last_os_error();
            if !is_skippable(&error) {
                return Err(xattr_error("removing xattr", path, error));
            }
            skipped = true;
        }
    }

    for (raw_name, value) in &target {
        let name = std::ffi::CString::new(raw_name.as_slice())
            .map_err(|_| Error::Config("xattr name contains NUL".to_string()))?;
        if unsafe {
            sys::set(
                path_c.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast::<c_void>(),
                value.len(),
            )
        } != 0
        {
            let error = io::Error::last_os_error();
            if !is_skippable(&error) {
                return Err(xattr_error("setting xattr", path, error));
            }
            skipped = true;
        }
    }
    Ok(!skipped)
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetFileAttributesW(lp_file_name: *const u16, dw_file_attributes: u32) -> i32;
}

/// Set raw Win32 file attributes. Exposed for tests and for the restore path.
#[cfg(windows)]
pub fn set_file_attributes(path: &Path, attributes: u32) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    if unsafe { SetFileAttributesW(wide.as_ptr(), attributes) } == 0 {
        return Err(Error::Xattr(format!(
            "setting Windows attributes on {}: {}",
            path.display(),
            io::Error::last_os_error()
        )));
    }
    Ok(())
}

#[cfg(windows)]
fn capture_windows(path: &Path, kind: Kind) -> Result<Option<Vec<u8>>> {
    use std::os::windows::fs::MetadataExt;

    // A reparse point's own attributes are not meaningfully restorable.
    if kind == Kind::Symlink {
        return Ok(None);
    }
    let attributes = fs_metadata(path)?.file_attributes() & RESTORABLE_ATTRIBUTES;
    if attributes == 0 {
        return Ok(None);
    }
    encode(&[(
        WINDOWS_ATTRIBUTES_NAME.to_vec(),
        attributes.to_le_bytes().to_vec(),
    )])
}

#[cfg(windows)]
fn fs_metadata(path: &Path) -> Result<std::fs::Metadata> {
    Ok(std::fs::symlink_metadata(path)?)
}

#[cfg(windows)]
fn restore_windows(path: &Path, blob: Option<&[u8]>, kind: &str) -> Result<bool> {
    if kind == "symlink" {
        return Ok(blob.is_none());
    }

    let mut desired = 0;
    if let Some(blob) = blob {
        for (name, value) in decode(blob)? {
            if name == WINDOWS_ATTRIBUTES_NAME {
                if value.len() != 4 {
                    return Err(Error::Config(
                        "malformed Windows attribute value".to_string(),
                    ));
                }
                desired = u32::from_le_bytes([value[0], value[1], value[2], value[3]]);
                break;
            }
        }
    }

    let mut native = desired & RESTORABLE_ATTRIBUTES;
    if native == 0 {
        native = ATTR_NORMAL;
    }
    if kind == "dir" {
        native |= ATTR_DIRECTORY;
    }
    match set_file_attributes(path, native) {
        Ok(()) => Ok(true),
        Err(Error::Xattr(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_is_canonical_and_roundtrips() {
        let first = (b"user.one".to_vec(), b"a".to_vec());
        let second = (b"user.two".to_vec(), b"bb".to_vec());
        let forward = encode(&[first.clone(), second.clone()]).unwrap().unwrap();
        let backward = encode(&[second, first]).unwrap().unwrap();
        assert_eq!(forward, backward);
        assert!(forward.starts_with(DOMAIN));
        assert_eq!(decode(&forward).unwrap().len(), 2);
    }

    #[test]
    fn duplicate_names_keep_the_smallest_value() {
        let blob = encode(&[
            (b"user.k".to_vec(), b"z".to_vec()),
            (b"user.k".to_vec(), b"a".to_vec()),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(
            decode(&blob).unwrap(),
            vec![(b"user.k".to_vec(), b"a".to_vec())]
        );
    }

    #[test]
    fn empty_attribute_sets_are_null() {
        assert_eq!(encode(&[]).unwrap(), None);
    }

    #[test]
    fn decode_rejects_noncanonical_blobs() {
        let mut blob = encode(&[(b"user.k".to_vec(), b"v".to_vec())])
            .unwrap()
            .unwrap();
        blob[DOMAIN.len()] = 2;
        assert!(decode(&blob).is_err());

        let valid = encode(&[(b"user.k".to_vec(), b"v".to_vec())])
            .unwrap()
            .unwrap();
        assert!(decode(&valid[..valid.len() - 1]).is_err());
        assert!(decode(b"not-a-volt-blob").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_attributes_roundtrip() {
        let blob = encode(&[(
            WINDOWS_ATTRIBUTES_NAME.to_vec(),
            0x0000_0022u32.to_le_bytes().to_vec(),
        )])
        .unwrap()
        .unwrap();
        let decoded = decode(&blob).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].0, WINDOWS_ATTRIBUTES_NAME);
        assert_eq!(
            u32::from_le_bytes(decoded[0].1.clone().try_into().unwrap()),
            0x22
        );
    }
}
