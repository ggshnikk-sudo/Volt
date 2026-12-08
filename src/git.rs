//! Minimal, streaming reader/writer for Git's loose-object format.
//!
//! This module is only used by the optional lossy bridge. Volt's native
//! format stays the source of truth: Git objects carry content, paths, the
//! executable bit and symlinks, but not uid/gid, mtime or xattrs.
//!
//! Objects are written through zlib into a temporary file and renamed into
//! `.git/objects/xx/yyyy` only after the whole stream has been hashed. Blobs
//! are read back as streams, so large files are never buffered in memory.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use tempfile::NamedTempFile;

use crate::error::{Error, Result};

pub type Sha = [u8; 20];

const MAX_SMALL_OBJECT: u64 = 64 * 1024 * 1024;

fn bad(message: impl Into<String>) -> Error {
    Error::Git(message.into())
}

pub fn to_hex(sha: &Sha) -> String {
    let mut text = String::with_capacity(40);
    for byte in sha {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

pub fn from_hex(text: &str) -> Result<Sha> {
    if text.len() != 40 {
        return Err(bad(format!("invalid Git SHA {text}")));
    }
    let bytes = text.as_bytes();
    let mut sha = [0u8; 20];
    for (index, chunk) in bytes.chunks_exact(2).enumerate() {
        let pair =
            std::str::from_utf8(chunk).map_err(|_| bad(format!("invalid Git SHA {text}")))?;
        sha[index] =
            u8::from_str_radix(pair, 16).map_err(|_| bad(format!("invalid Git SHA {text}")))?;
    }
    Ok(sha)
}

/// Incremental SHA-1. Git's object ID is SHA-1 of `kind length\0content`.
struct Sha1 {
    state: [u32; 5],
    length: u64,
    buffer: [u8; 64],
    buffered: usize,
}

impl Sha1 {
    fn new() -> Self {
        Self {
            state: [
                0x6745_2301,
                0xEFCD_AB89,
                0x98BA_DCFE,
                0x1032_5476,
                0xC3D2_E1F0,
            ],
            length: 0,
            buffer: [0; 64],
            buffered: 0,
        }
    }

    fn process(&mut self, block: &[u8; 64]) {
        let mut words = [0u32; 80];
        for (index, chunk) in block.chunks_exact(4).enumerate() {
            words[index] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = self.state;
        for (index, word) in words.into_iter().enumerate() {
            let (function, constant) = match index {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(function)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
    }

    fn finish(mut self) -> Sha {
        let bit_length = self.length.wrapping_mul(8);
        let mut block = [0u8; 64];
        block[..self.buffered].copy_from_slice(&self.buffer[..self.buffered]);
        let mut index = self.buffered;
        block[index] = 0x80;
        index += 1;

        // The final block must leave eight bytes for the bit length. When the
        // marker does not fit, process this block and use a fresh one.
        if index > 56 {
            self.process(&block);
            block = [0u8; 64];
        }
        block[56..64].copy_from_slice(&bit_length.to_be_bytes());
        self.process(&block);

        let mut digest = [0u8; 20];
        for (index, word) in self.state.into_iter().enumerate() {
            digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        digest
    }
}

impl Write for Sha1 {
    fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
        let written = buf.len();
        self.length = self.length.wrapping_add(written as u64);

        if self.buffered > 0 {
            let needed = 64 - self.buffered;
            let count = needed.min(buf.len());
            self.buffer[self.buffered..self.buffered + count].copy_from_slice(&buf[..count]);
            self.buffered += count;
            buf = &buf[count..];
            if self.buffered == 64 {
                let block = self.buffer;
                self.process(&block);
                self.buffered = 0;
            } else {
                // The buffered tail is still incomplete; do not overwrite it.
                return Ok(written);
            }
        }
        while buf.len() >= 64 {
            let block: &[u8; 64] = buf[..64].try_into().expect("slice of exactly 64 bytes");
            self.process(block);
            buf = &buf[64..];
        }
        self.buffer[..buf.len()].copy_from_slice(buf);
        self.buffered = buf.len();
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct HashingWriter<'a, W> {
    inner: W,
    hasher: &'a mut Sha1,
}

impl<W: Write> Write for HashingWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.write_all(&buf[..written])?;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ident {
    pub name: String,
    pub email: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone)]
pub struct GitCommitData {
    pub tree: Sha,
    pub parents: Vec<Sha>,
    pub author: Ident,
    pub committer: Ident,
    pub message: String,
}

/// Annotated tag object. `object` is the tagged object and `kind` is its Git
/// type (`commit`, `tree`, `blob` or `tag` for nested tags).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitTagData {
    pub object: Sha,
    pub kind: String,
    pub tag: String,
    pub tagger: Option<Ident>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// Git mode as written in the tree object (100644, 100755, 120000, 40000).
    pub mode: u32,
    pub name: String,
    pub sha: Sha,
}

impl TreeEntry {
    pub fn is_tree(&self) -> bool {
        self.mode == 0o40000
    }

    pub fn is_gitlink(&self) -> bool {
        self.mode == 0o160000
    }
}

#[derive(Debug)]
pub struct GitRepo {
    git_dir: PathBuf,
}

impl GitRepo {
    /// Create an empty bare repository. A non-empty destination is rejected.
    pub fn init(path: &Path, branch: &str) -> Result<Self> {
        if path.exists() && fs::read_dir(path)?.next().is_some() {
            return Err(bad(format!(
                "Git destination {} is not empty",
                path.display()
            )));
        }
        let git_dir = path.to_path_buf();
        fs::create_dir_all(git_dir.join("objects/pack"))?;
        fs::create_dir_all(git_dir.join("objects/info"))?;
        fs::create_dir_all(git_dir.join("refs/heads"))?;
        fs::create_dir_all(git_dir.join("refs/tags"))?;
        fs::write(git_dir.join("HEAD"), format!("ref: refs/heads/{branch}\n"))?;
        fs::write(
            git_dir.join("config"),
            "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = true\n",
        )?;
        fs::write(
            git_dir.join("description"),
            "Volt bridge export (unmanaged repository)\n",
        )?;
        Ok(Self { git_dir })
    }

    /// Accept a worktree with `.git`, a bare repository, or a `.git` directory.
    pub fn open(path: &Path) -> Result<Self> {
        let candidates = [
            path.to_path_buf(),
            path.join(".git"),
            path.parent().unwrap_or(path).to_path_buf(),
        ];
        for candidate in candidates {
            if candidate.join("objects").is_dir() && candidate.join("HEAD").is_file() {
                return Ok(Self { git_dir: candidate });
            }
        }
        Err(bad(format!("not a Git repository: {}", path.display())))
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// Write one loose object, hashing the uncompressed stream while it is
    /// compressed into a temporary file. The object only becomes visible
    /// after a successful atomic rename.
    pub fn write_object<R: Read>(
        &self,
        kind: &str,
        expected_len: u64,
        mut reader: R,
    ) -> Result<Sha> {
        self.write_object_with(kind, expected_len, |output| {
            io::copy(&mut reader.by_ref().take(expected_len), output)?;
            let mut extra = [0u8; 1];
            if reader.read(&mut extra)? != 0 {
                return Err(bad(format!("{kind} object is longer than its header")));
            }
            Ok(())
        })
    }

    /// Variant for producers that write into a `Write` instead of exposing a
    /// `Read` (Volt's chunk store streams content through a writer).
    pub fn write_object_with<F>(&self, kind: &str, expected_len: u64, write: F) -> Result<Sha>
    where
        F: FnOnce(&mut dyn Write) -> Result<()>,
    {
        let directory = self.git_dir.join("objects");
        fs::create_dir_all(&directory)?;
        let temporary = NamedTempFile::new_in(&directory)?;
        let file = temporary.reopen()?;
        let writer = BufWriter::new(file);
        let mut hasher = Sha1::new();
        {
            let encoder = ZlibEncoder::new(writer, Compression::default());
            let mut hashing = HashingWriter {
                inner: encoder,
                hasher: &mut hasher,
            };
            write!(hashing, "{kind} {expected_len}\0")?;
            write(&mut hashing)?;
            hashing.flush()?;
            let encoder = hashing.inner;
            let mut file = encoder
                .finish()?
                .into_inner()
                .map_err(|error| Error::Io(error.into_error()))?;
            file.flush()?;
        }
        let sha = hasher.finish();
        let target = self.object_path(&sha);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if !target.exists() {
            if let Err(error) = temporary.persist(&target) {
                if !target.exists() {
                    return Err(error.error.into());
                }
            }
        }
        Ok(sha)
    }

    pub fn write_bytes(&self, kind: &str, bytes: &[u8]) -> Result<Sha> {
        self.write_object(kind, bytes.len() as u64, io::Cursor::new(bytes))
    }

    pub fn write_tree(&self, entries: &[TreeEntry]) -> Result<Sha> {
        let mut sorted = entries.to_vec();
        sorted.sort_by_key(tree_key);
        let mut bytes = Vec::with_capacity(sorted.len() * 64);
        for entry in &sorted {
            if entry.name.is_empty()
                || entry.name.contains('/')
                || entry.name == "."
                || entry.name == ".."
            {
                return Err(bad(format!("invalid tree entry name {}", entry.name)));
            }
            let mode = match entry.mode {
                0o40000 | 0o100644 | 0o100755 | 0o120000 | 0o160000 => entry.mode,
                other => return Err(bad(format!("unsupported Git tree mode {other:o}"))),
            };
            bytes.extend_from_slice(format!("{mode:o} ").as_bytes());
            bytes.extend_from_slice(entry.name.as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(&entry.sha);
        }
        self.write_bytes("tree", &bytes)
    }

    pub fn write_commit(
        &self,
        tree: &Sha,
        parents: &[Sha],
        author: &Ident,
        committer: &Ident,
        message: &str,
    ) -> Result<Sha> {
        let mut text = format!("tree {}\n", to_hex(tree));
        for parent in parents {
            text.push_str(&format!("parent {}\n", to_hex(parent)));
        }
        text.push_str(&format!("author {}\n", format_ident(author)));
        text.push_str(&format!("committer {}\n", format_ident(committer)));
        text.push('\n');
        text.push_str(message);
        if !message.ends_with('\n') {
            text.push('\n');
        }
        self.write_bytes("commit", text.as_bytes())
    }

    /// Write an annotated tag object. The tag name is stored inside the object
    /// without the `refs/tags/` prefix.
    pub fn write_tag(
        &self,
        target: &Sha,
        kind: &str,
        name: &str,
        tagger: Option<&Ident>,
        message: &str,
    ) -> Result<Sha> {
        if name.is_empty() || name.contains(['\n', '\r']) {
            return Err(bad("invalid Git tag name"));
        }
        if !matches!(kind, "commit" | "tree" | "blob" | "tag") {
            return Err(bad(format!("unsupported Git tag target type {kind}")));
        }
        let mut text = format!("object {}\ntype {}\ntag {}\n", to_hex(target), kind, name);
        if let Some(tagger) = tagger {
            text.push_str(&format!("tagger {}\n", format_ident(tagger)));
        }
        text.push('\n');
        text.push_str(message);
        if !message.ends_with('\n') {
            text.push('\n');
        }
        self.write_bytes("tag", text.as_bytes())
    }

    pub fn set_ref(&self, name: &str, sha: &Sha) -> Result<()> {
        if name == "HEAD" || !name.starts_with("refs/") || name.contains("..") {
            return Err(bad(format!("invalid ref name {name}")));
        }
        let path = self.git_dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, format!("{}\n", to_hex(sha)))?;
        Ok(())
    }

    pub fn set_head(&self, name: &str) -> Result<()> {
        fs::write(
            self.git_dir.join("HEAD"),
            format!("ref: refs/heads/{name}\n"),
        )?;
        Ok(())
    }

    /// List refs under `prefix` (for example `refs/tags/`). Loose refs override
    /// packed ones. This is used by the bridge to import tags, which libgit2 may
    /// leave either packed or loose depending on how the repository was fetched.
    pub fn list_refs(&self, prefix: &str) -> Result<Vec<(String, Sha)>> {
        let mut refs = std::collections::BTreeMap::new();
        let packed = self.git_dir.join("packed-refs");
        if packed.is_file() {
            for line in fs::read_to_string(&packed)?.lines() {
                if line.starts_with('#') || line.starts_with('^') {
                    continue;
                }
                let mut parts = line.splitn(2, ' ');
                let (Some(sha), Some(name)) = (parts.next(), parts.next()) else {
                    continue;
                };
                if name.starts_with(prefix) {
                    refs.insert(name.to_string(), from_hex(sha)?);
                }
            }
        }
        let root = self.git_dir.join(prefix);
        if root.is_dir() {
            self.collect_loose_refs(prefix, &root, &mut refs)?;
        }
        Ok(refs.into_iter().collect())
    }

    fn collect_loose_refs(
        &self,
        prefix: &str,
        directory: &Path,
        refs: &mut std::collections::BTreeMap<String, Sha>,
    ) -> Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            let name = entry
                .file_name()
                .to_str()
                .ok_or_else(|| bad("non-UTF-8 Git ref name"))?
                .to_string();
            let full = format!("{prefix}{name}");
            if file_type.is_dir() {
                self.collect_loose_refs(&format!("{full}/"), &entry.path(), refs)?;
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            refs.insert(full.clone(), self.read_ref(&full)?);
        }
        Ok(())
    }

    fn packed_ref(&self, name: &str) -> Result<Option<Sha>> {
        let path = self.git_dir.join("packed-refs");
        if !path.is_file() {
            return Ok(None);
        }
        for line in fs::read_to_string(path)?.lines() {
            if line.starts_with('#') || line.starts_with('^') {
                continue;
            }
            let mut parts = line.splitn(2, ' ');
            let (Some(sha), Some(found)) = (parts.next(), parts.next()) else {
                continue;
            };
            if found == name {
                return Ok(Some(from_hex(sha)?));
            }
        }
        Ok(None)
    }

    fn read_ref(&self, name: &str) -> Result<Sha> {
        let mut current = name.to_string();
        for _ in 0..8 {
            let path = self.git_dir.join(&current);
            if path.is_file() {
                let text = fs::read_to_string(path)?;
                let value = text.trim();
                if let Some(target) = value.strip_prefix("ref: ") {
                    current = target.to_string();
                    continue;
                }
                return from_hex(value);
            }
            if let Some(sha) = self.packed_ref(&current)? {
                return Ok(sha);
            }
            return Err(bad(format!("Git ref {current} not found")));
        }
        Err(bad(format!("Git ref {name} has a symbolic loop")))
    }

    pub fn resolve_ref(&self, input: &str) -> Result<Sha> {
        if let Ok(sha) = from_hex(input) {
            return Ok(sha);
        }
        if input == "HEAD" {
            return self.read_ref("HEAD");
        }
        let candidates = [
            format!("refs/heads/{input}"),
            format!("refs/tags/{input}"),
            input.to_string(),
        ];
        for candidate in candidates {
            if let Ok(sha) = self.read_ref(&candidate) {
                return Ok(sha);
            }
        }
        Err(bad(format!("Git ref {input} not found")))
    }

    /// Hand one Git object to `consume` as a bounded-memory stream.
    fn with_object<T>(
        &self,
        sha: &Sha,
        expected: &str,
        consume: impl FnOnce(u64, &mut dyn BufRead) -> Result<T>,
    ) -> Result<T> {
        let path = self.object_path(sha);
        if path.is_file() {
            let decoder = ZlibDecoder::new(BufReader::new(File::open(path)?));
            let mut reader = BufReader::new(decoder);
            let mut header = Vec::new();
            reader.read_until(0, &mut header)?;
            if !header.ends_with(&[0]) {
                return Err(bad(format!("Git object {} has no header", to_hex(sha))));
            }
            let text = std::str::from_utf8(&header[..header.len() - 1])
                .map_err(|_| bad(format!("Git object {} has a binary header", to_hex(sha))))?;
            let mut parts = text.splitn(2, ' ');
            let kind = parts
                .next()
                .ok_or_else(|| bad(format!("Git object {} has an empty header", to_hex(sha))))?;
            let length_text = parts
                .next()
                .ok_or_else(|| bad(format!("Git object {} has no length", to_hex(sha))))?;
            if kind != expected {
                return Err(bad(format!(
                    "Git object {} is {kind}, expected {expected}",
                    to_hex(sha)
                )));
            }
            let length = length_text
                .parse::<u64>()
                .map_err(|_| bad(format!("Git object {} has a bad length", to_hex(sha))))?;
            return consume(length, &mut reader);
        }
        crate::git_pack::with_object(&self.git_dir, sha, expected, consume)
    }

    fn read_small(&self, sha: &Sha, expected: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.with_object(sha, expected, |length, reader| {
            if length > MAX_SMALL_OBJECT {
                return Err(bad(format!("Git {expected} object is too large")));
            }
            let size = usize::try_from(length)
                .map_err(|_| bad(format!("Git {expected} object is too large")))?;
            bytes.resize(size, 0);
            reader.read_exact(&mut bytes)?;
            Ok(bytes)
        })
    }

    pub fn object_path(&self, sha: &Sha) -> PathBuf {
        let hex = to_hex(sha);
        self.git_dir.join("objects").join(&hex[..2]).join(&hex[2..])
    }

    /// Stream one blob into `writer` with a fixed buffer.
    pub fn copy_blob_to<W: Write>(&self, sha: &Sha, writer: &mut W) -> Result<u64> {
        self.with_object(sha, "blob", |length, reader| {
            let mut buffer = [0u8; 64 * 1024];
            let mut written = 0u64;
            loop {
                let count = reader.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                writer.write_all(&buffer[..count])?;
                written += count as u64;
            }
            if written != length {
                return Err(bad("truncated Git blob object"));
            }
            Ok(written)
        })
    }

    /// Read a small blob into memory. Used for symlink targets and bridge
    /// notes; large file contents still stream through `copy_blob_to`.
    pub fn read_blob_bytes(&self, sha: &Sha) -> Result<Vec<u8>> {
        self.read_small(sha, "blob")
    }

    /// Symlink targets must stay small so Git import remains bounded-memory.
    pub fn read_blob_text(&self, sha: &Sha, limit: u64) -> Result<String> {
        let bytes = self.read_small(sha, "blob")?;
        if bytes.len() as u64 > limit {
            return Err(bad("Git symlink target is too large"));
        }
        String::from_utf8(bytes).map_err(|_| bad("non-UTF-8 Git symlink target"))
    }

    fn parse_ident(line: &str, prefix: &str) -> Result<Ident> {
        let value = line
            .strip_prefix(prefix)
            .ok_or_else(|| bad(format!("malformed Git {prefix} line")))?;
        let end = value
            .find('>')
            .ok_or_else(|| bad(format!("malformed Git {prefix} line")))?;
        let start = value
            .find('<')
            .ok_or_else(|| bad(format!("malformed Git {prefix} line")))?;
        if start > end {
            return Err(bad(format!("malformed Git {prefix} line")));
        }
        let name = value[..start].trim().to_string();
        let email = value[start + 1..end].to_string();
        let rest = value[end + 1..].trim();
        let timestamp = rest
            .split_whitespace()
            .next()
            .ok_or_else(|| bad(format!("malformed Git {prefix} line")))?
            .parse::<i64>()
            .map_err(|_| bad(format!("malformed Git {prefix} timestamp")))?;
        Ok(Ident {
            name,
            email,
            timestamp,
        })
    }

    pub fn read_commit(&self, sha: &Sha) -> Result<GitCommitData> {
        let bytes = self.read_small(sha, "commit")?;
        let text = String::from_utf8_lossy(&bytes);
        let (header, message) = match text.find("\n\n") {
            Some(index) => (&text[..index], text[index + 2..].to_string()),
            None => (text.as_ref(), String::new()),
        };
        let mut tree = None;
        let mut parents = Vec::new();
        let mut author = None;
        let mut committer = None;
        for line in header.lines() {
            if let Some(value) = line.strip_prefix("tree ") {
                tree = Some(from_hex(value.trim())?);
            } else if let Some(value) = line.strip_prefix("parent ") {
                parents.push(from_hex(value.trim())?);
            } else if line.starts_with("author ") {
                author = Some(Self::parse_ident(line, "author ")?.name);
            } else if line.starts_with("committer ") {
                committer = Some(Self::parse_ident(line, "committer ")?);
            }
        }
        let committer = committer.ok_or_else(|| bad("Git commit has no committer"))?;
        let author = author.ok_or_else(|| bad("Git commit has no author"))?;
        Ok(GitCommitData {
            tree: tree.ok_or_else(|| bad("Git commit has no tree"))?,
            parents,
            author: Ident {
                name: author,
                email: committer.email.clone(),
                timestamp: committer.timestamp,
            },
            committer,
            message,
        })
    }

    pub fn read_tag(&self, sha: &Sha) -> Result<GitTagData> {
        let bytes = self.read_small(sha, "tag")?;
        let text = String::from_utf8_lossy(&bytes);
        let (header, message) = match text.find("\n\n") {
            Some(index) => (&text[..index], text[index + 2..].to_string()),
            None => (text.as_ref(), String::new()),
        };
        let mut object = None;
        let mut kind = None;
        let mut tag = None;
        let mut tagger = None;
        for line in header.lines() {
            if let Some(value) = line.strip_prefix("object ") {
                object = Some(from_hex(value.trim())?);
            } else if let Some(value) = line.strip_prefix("type ") {
                kind = Some(value.trim().to_string());
            } else if let Some(value) = line.strip_prefix("tag ") {
                tag = Some(value.trim().to_string());
            } else if line.starts_with("tagger ") {
                tagger = Some(Self::parse_ident(line, "tagger ")?);
            }
        }
        Ok(GitTagData {
            object: object.ok_or_else(|| bad("Git tag has no object"))?,
            kind: kind.ok_or_else(|| bad("Git tag has no target type"))?,
            tag: tag.ok_or_else(|| bad("Git tag has no name"))?,
            tagger,
            message,
        })
    }

    pub fn read_tree(&self, sha: &Sha) -> Result<Vec<TreeEntry>> {
        self.with_object(sha, "tree", |length, reader| {
            if length > MAX_SMALL_OBJECT {
                return Err(bad("Git tree object is too large"));
            }
            let mut limited = reader.take(length);
            let mut entries = Vec::new();
            loop {
                let mut mode = Vec::new();
                let count = limited.read_until(b' ', &mut mode)?;
                if count == 0 {
                    break;
                }
                if !mode.ends_with(b" ") {
                    return Err(bad("truncated Git tree entry"));
                }
                let mode_text = std::str::from_utf8(&mode[..mode.len() - 1])
                    .map_err(|_| bad("non-UTF-8 Git tree mode"))?;
                let mode = u32::from_str_radix(mode_text, 8)
                    .map_err(|_| bad(format!("invalid Git tree mode {mode_text}")))?;
                match mode {
                    0o40000 | 0o100644 | 0o100755 | 0o120000 | 0o160000 => {}
                    other => {
                        return Err(bad(format!(
                            "unsupported Git tree mode {other:o} (only files, directories, symlinks and submodule gitlinks are bridged)"
                        )))
                    }
                }

                let mut name = Vec::new();
                limited.read_until(0, &mut name)?;
                if !name.ends_with(&[0]) {
                    return Err(bad("truncated Git tree entry name"));
                }
                name.pop();
                let name = String::from_utf8(name)
                    .map_err(|_| bad("non-UTF-8 Git tree entry name in lossy bridge"))?;
                let mut sha = [0u8; 20];
                limited.read_exact(&mut sha)?;
                entries.push(TreeEntry { mode, name, sha });
            }
            if limited.limit() != 0 {
                return Err(bad("truncated Git tree object"));
            }
            Ok(entries)
        })
    }
}

fn tree_key(entry: &TreeEntry) -> Vec<u8> {
    let mut key = entry.name.as_bytes().to_vec();
    if entry.is_tree() {
        key.push(b'/');
    }
    key
}

fn format_ident(ident: &Ident) -> String {
    let name = ident
        .name
        .chars()
        .filter(|character| *character != '<' && *character != '>' && !character.is_control())
        .collect::<String>();
    let name = if name.trim().is_empty() {
        "volt".to_string()
    } else {
        name.trim().to_string()
    };
    let email = if ident.email.is_empty() {
        "volt@localhost".to_string()
    } else {
        ident.email.clone()
    };
    format!("{name} <{email}> {} +0000", ident.timestamp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_known_vectors() {
        let digest = |text: &str| {
            let mut hasher = Sha1::new();
            hasher.write_all(text.as_bytes()).unwrap();
            hasher.finish()
        };
        assert_eq!(
            to_hex(&digest("")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            to_hex(&digest("abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            to_hex(&digest("The quick brown fox jumps over the lazy dog")),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
    }

    #[test]
    fn sha1_handles_chunked_writes() {
        let mut hasher = Sha1::new();
        for part in [b"blob".as_slice(), b" ", b"6", b"\0", b"hello\n"] {
            hasher.write_all(part).unwrap();
        }
        assert_eq!(
            to_hex(&hasher.finish()),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
    }

    #[test]
    fn loose_object_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::init(dir.path(), "main").unwrap();
        let sha = repo.write_bytes("blob", b"hello\n").unwrap();
        assert_eq!(to_hex(&sha), "ce013625030ba8dba906f756967f9e9ca394464a");
        assert!(repo
            .git_dir()
            .join("objects")
            .join(&to_hex(&sha)[..2])
            .is_dir());

        let mut bytes = Vec::new();
        let length = repo
            .with_object(&sha, "blob", |length, reader| {
                reader.read_to_end(&mut bytes)?;
                Ok(length)
            })
            .unwrap();
        assert_eq!(length, 6);
        assert_eq!(bytes, b"hello\n");
    }

    #[test]
    fn tree_and_commit_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::init(dir.path(), "main").unwrap();
        let blob = repo.write_bytes("blob", b"data").unwrap();
        let tree = repo
            .write_tree(&[TreeEntry {
                mode: 0o100644,
                name: "file.txt".to_string(),
                sha: blob,
            }])
            .unwrap();
        let ident = Ident {
            name: "Volt".to_string(),
            email: "volt@example.test".to_string(),
            timestamp: 1_700_000_000,
        };
        let commit = repo
            .write_commit(&tree, &[], &ident, &ident, "message")
            .unwrap();
        repo.set_ref("refs/heads/main", &commit).unwrap();
        assert_eq!(repo.resolve_ref("HEAD").unwrap(), commit);

        let loaded = repo.read_commit(&commit).unwrap();
        assert_eq!(loaded.tree, tree);
        assert_eq!(loaded.committer.timestamp, 1_700_000_000);
        assert_eq!(loaded.message, "message\n");
        let entries = repo.read_tree(&tree).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "file.txt");
        assert_eq!(entries[0].sha, blob);
    }

    #[test]
    fn annotated_tag_roundtrip_and_ref_listing() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::init(dir.path(), "main").unwrap();
        let blob = repo.write_bytes("blob", b"data").unwrap();
        let tree = repo
            .write_tree(&[TreeEntry {
                mode: 0o100644,
                name: "file.txt".to_string(),
                sha: blob,
            }])
            .unwrap();
        let ident = Ident {
            name: "Volt".to_string(),
            email: "volt@example.test".to_string(),
            timestamp: 1_700_000_000,
        };
        let commit = repo
            .write_commit(&tree, &[], &ident, &ident, "message")
            .unwrap();
        let tag = repo
            .write_tag(&commit, "commit", "v1.0.0", Some(&ident), "release")
            .unwrap();
        repo.set_ref("refs/heads/main", &commit).unwrap();
        repo.set_ref("refs/tags/v1.0.0", &tag).unwrap();
        repo.set_ref("refs/tags/light", &commit).unwrap();

        let tags = repo.list_refs("refs/tags/").unwrap();
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].0, "refs/tags/light");
        assert_eq!(tags[1].0, "refs/tags/v1.0.0");

        let loaded = repo.read_tag(&tag).unwrap();
        assert_eq!(loaded.object, commit);
        assert_eq!(loaded.kind, "commit");
        assert_eq!(loaded.tag, "v1.0.0");
        assert_eq!(loaded.tagger.as_ref().unwrap().name, "Volt");
        assert_eq!(loaded.message, "release\n");
    }
}
