//! Repository paths are raw bytes separated by `/`, matching Git tree names.
//! `RawPath` keeps non-UTF-8 names lossless instead of replacing them with
//! U+FFFD. Display output escapes invalid bytes so terminals still work.

use std::fmt;
use std::path::{Component, Path};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RawPath(Vec<u8>);

impl RawPath {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        if bytes.is_empty() {
            return Err(Error::InvalidPath(String::new()));
        }
        if bytes.contains(&0) {
            return Err(Error::InvalidPath(escape(&bytes)));
        }
        let mut first = true;
        for component in bytes.split(|byte| *byte == b'/') {
            if component.is_empty()
                || component == b"."
                || component == b".."
                || (first && component == b".volt")
            {
                return Err(Error::InvalidPath(escape(&bytes)));
            }
            first = false;
        }
        Ok(Self(bytes))
    }

    pub fn from_text(text: &str) -> Result<Self> {
        Self::from_bytes(text.as_bytes().to_vec())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    pub fn is_utf8(&self) -> bool {
        std::str::from_utf8(&self.0).is_ok()
    }

    pub fn to_string_lossy(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.0)
    }

    /// Escaped form for CLI/TUI output: valid UTF-8 is printed as-is,
    /// invalid bytes become `\xNN`.
    pub fn display(&self) -> String {
        escape(&self.0)
    }

    /// Filesystem name. On Unix the bytes are preserved exactly. On Windows
    /// filenames are UTF-16, so invalid UTF-8 cannot be represented; the lossy
    /// conversion is used instead.
    pub fn to_os_string(&self) -> std::ffi::OsString {
        os_string(&self.0)
    }

    /// Build a path from a worktree-relative `Path` without losing bytes on Unix.
    pub fn from_worktree(relative: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        let mut first = true;
        for component in relative.components() {
            let piece = match component {
                Component::Normal(piece) => piece,
                // `Path::components` keeps a leading `./`; it is harmless.
                Component::CurDir => continue,
                _ => return Err(Error::InvalidPath(relative.to_string_lossy().into_owned())),
            };
            if !bytes.is_empty() {
                bytes.push(b'/');
            }
            let piece = component_bytes(piece);
            if piece.is_empty() || piece == b"." || piece == b".." || (first && piece == b".volt") {
                return Err(Error::InvalidPath(relative.to_string_lossy().into_owned()));
            }
            bytes.extend_from_slice(&piece);
            first = false;
        }
        Self::from_bytes(bytes)
    }

    pub fn depth(&self) -> usize {
        self.0.iter().filter(|byte| **byte == b'/').count() + 1
    }

    /// Raw components between `/` separators, in order.
    pub fn components(&self) -> impl Iterator<Item = &[u8]> {
        self.0.split(|byte| *byte == b'/')
    }

    pub fn file_name(&self) -> &[u8] {
        match self.0.iter().rposition(|byte| *byte == b'/') {
            Some(index) => &self.0[index + 1..],
            None => &self.0,
        }
    }

    pub fn parent(&self) -> Option<RawPath> {
        let index = self.0.iter().rposition(|byte| *byte == b'/')?;
        RawPath::from_bytes(self.0[..index].to_vec()).ok()
    }

    pub fn join_child(&self, child: &[u8]) -> Result<RawPath> {
        let mut bytes = self.0.clone();
        bytes.push(b'/');
        bytes.extend_from_slice(child);
        RawPath::from_bytes(bytes)
    }

    pub fn join_text(&self, child: &str) -> Result<RawPath> {
        self.join_child(child.as_bytes())
    }

    /// Component-aware prefix test: `a/b` starts with `a` but not with `ab`.
    pub fn starts_with(&self, prefix: &RawPath) -> bool {
        self.0.starts_with(prefix.as_bytes())
            && (self.0.len() == prefix.0.len() || self.0[prefix.0.len()] == b'/')
    }

    pub fn strip_prefix(&self, prefix: &RawPath) -> Option<RawPath> {
        if !self.starts_with(prefix) {
            return None;
        }
        if self.0.len() == prefix.0.len() {
            return None;
        }
        RawPath::from_bytes(self.0[prefix.0.len() + 1..].to_vec()).ok()
    }
}

impl fmt::Display for RawPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display())
    }
}

impl std::str::FromStr for RawPath {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        Self::from_text(text)
    }
}

impl TryFrom<&str> for RawPath {
    type Error = Error;

    fn try_from(text: &str) -> Result<Self> {
        Self::from_text(text)
    }
}

impl PartialEq<str> for RawPath {
    fn eq(&self, other: &str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl PartialEq<&str> for RawPath {
    fn eq(&self, other: &&str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl PartialEq<RawPath> for str {
    fn eq(&self, other: &RawPath) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<RawPath> for &str {
    fn eq(&self, other: &RawPath) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

fn escape(bytes: &[u8]) -> String {
    let mut output = String::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(text) => {
                output.push_str(text);
                break;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                if valid > 0 {
                    // SAFETY: `valid_up_to` is the length of a valid prefix.
                    output.push_str(unsafe { std::str::from_utf8_unchecked(&rest[..valid]) });
                }
                let bad = error.error_len().unwrap_or(rest.len() - valid);
                for byte in &rest[valid..valid + bad] {
                    output.push_str(&format!("\\x{byte:02x}"));
                }
                rest = &rest[valid + bad..];
            }
        }
    }
    output
}

#[cfg(unix)]
fn os_string(bytes: &[u8]) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(bytes.to_vec())
}

#[cfg(windows)]
fn os_string(bytes: &[u8]) -> std::ffi::OsString {
    std::ffi::OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(not(any(unix, windows)))]
fn os_string(bytes: &[u8]) -> std::ffi::OsString {
    std::ffi::OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(unix)]
fn component_bytes(piece: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    piece.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn component_bytes(piece: &std::ffi::OsStr) -> Vec<u8> {
    piece.to_string_lossy().into_owned().into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_paths() {
        for path in ["", "/a", "a/", "a//b", "./a", "a/../b", ".volt/x", "a\0b"] {
            assert!(RawPath::from_text(path).is_err(), "accepted {path:?}");
        }
    }

    #[test]
    fn keeps_non_utf8_bytes_and_escapes_display() {
        let path = RawPath::from_bytes(b"caf\xe9.txt".to_vec()).unwrap();
        assert_eq!(path.as_bytes(), b"caf\xe9.txt");
        assert_eq!(path.display(), "caf\\xe9.txt");
        assert_eq!(path.to_string_lossy(), "caf\u{fffd}.txt");
    }

    #[test]
    fn component_prefixes_do_not_match_partial_names() {
        let path = RawPath::from_text("a/bc").unwrap();
        let a = RawPath::from_text("a").unwrap();
        let ab = RawPath::from_text("ab").unwrap();
        assert!(path.starts_with(&a));
        assert!(!path.starts_with(&ab));
        assert_eq!(path.strip_prefix(&a).unwrap(), "bc");
    }
}
