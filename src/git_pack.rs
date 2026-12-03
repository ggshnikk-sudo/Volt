//! Streaming reader for Git packfiles.
//!
//! Volt only needs read access for the lossy Git bridge. Loose objects are
//! handled in `git.rs`; this module resolves packed objects, including
//! OFS_DELTA and REF_DELTA chains, without spawning an external `git`.
//!
//! Object data is never buffered as a whole: non-deltified objects are fed to
//! the caller as a zlib stream, and deltas are materialized into temporary
//! files while the delta instructions themselves are parsed incrementally.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use flate2::read::ZlibDecoder;
use tempfile::NamedTempFile;

use crate::error::{Error, Result};

const COPY_BUFFER: usize = 64 * 1024;

type Sha = [u8; 20];

fn bad(message: impl Into<String>) -> Error {
    Error::Git(message.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Commit,
    Tree,
    Blob,
    Tag,
}

impl Kind {
    fn from_expected(expected: &str) -> Option<Self> {
        match expected {
            "commit" => Some(Self::Commit),
            "tree" => Some(Self::Tree),
            "blob" => Some(Self::Blob),
            "tag" => Some(Self::Tag),
            _ => None,
        }
    }

    fn from_raw(raw: u8) -> Result<Self> {
        match raw {
            1 => Ok(Self::Commit),
            2 => Ok(Self::Tree),
            3 => Ok(Self::Blob),
            4 => Ok(Self::Tag),
            other => Err(bad(format!("unsupported packed Git object type {other}"))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Tree => "tree",
            Self::Blob => "blob",
            Self::Tag => "tag",
        }
    }
}

fn read_u8<R: Read>(reader: &mut R) -> io::Result<u8> {
    let mut byte = [0u8; 1];
    reader.read_exact(&mut byte)?;
    Ok(byte[0])
}

fn read_be32<R: Read>(reader: &mut R) -> io::Result<u32> {
    let mut bytes = [0u8; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

fn read_be64<R: Read>(reader: &mut R) -> io::Result<u64> {
    let mut bytes = [0u8; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_be_bytes(bytes))
}

fn read_varint<R: Read>(reader: &mut R) -> Result<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = read_u8(reader)?;
        let part = (byte & 0x7f) as u64;
        value |= part
            .checked_shl(shift)
            .ok_or_else(|| bad("Git varint is too large"))?;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift = shift
            .checked_add(7)
            .ok_or_else(|| bad("Git varint is too large"))?;
    }
}

#[derive(Clone, Copy)]
enum IndexLayout {
    V1,
    V2,
}

struct PackIndex {
    reader: BufReader<File>,
    layout: IndexLayout,
    fanout_offset: u64,
    count: u64,
}

impl PackIndex {
    fn open(path: &Path) -> Result<Self> {
        let mut reader = BufReader::new(File::open(path)?);
        let mut magic = [0u8; 4];
        reader.read_exact(&mut magic)?;
        let (layout, fanout_offset) = if magic == [0xff, b't', b'O', b'c'] {
            let version = read_be32(&mut reader)?;
            if version != 2 {
                return Err(bad(format!("unsupported Git pack index version {version}")));
            }
            (IndexLayout::V2, 8u64)
        } else {
            reader.seek(SeekFrom::Start(0))?;
            (IndexLayout::V1, 0u64)
        };
        reader.seek(SeekFrom::Start(fanout_offset + 1020))?;
        let count = read_be32(&mut reader)? as u64;
        Ok(Self {
            reader,
            layout,
            fanout_offset,
            count,
        })
    }

    fn fanout(&mut self, index: usize) -> Result<u64> {
        self.reader
            .seek(SeekFrom::Start(self.fanout_offset + index as u64 * 4))?;
        Ok(read_be32(&mut self.reader)? as u64)
    }

    fn sha_at(&mut self, index: u64) -> Result<Sha> {
        let position = match self.layout {
            IndexLayout::V1 => 1024 + index * 24 + 4,
            IndexLayout::V2 => self.fanout_offset + 1024 + index * 20,
        };
        self.reader.seek(SeekFrom::Start(position))?;
        let mut sha = [0u8; 20];
        self.reader.read_exact(&mut sha)?;
        Ok(sha)
    }

    fn offset_at(&mut self, index: u64) -> Result<u64> {
        match self.layout {
            IndexLayout::V1 => {
                self.reader.seek(SeekFrom::Start(1024 + index * 24))?;
                Ok(read_be32(&mut self.reader)? as u64)
            }
            IndexLayout::V2 => {
                let table = self.fanout_offset + 1024 + self.count * 20 + self.count * 4;
                self.reader.seek(SeekFrom::Start(table + index * 4))?;
                let offset = read_be32(&mut self.reader)?;
                if offset & 0x8000_0000 == 0 {
                    return Ok(offset as u64);
                }
                let large = table + self.count * 4 + (offset & 0x7fff_ffff) as u64 * 8;
                self.reader.seek(SeekFrom::Start(large))?;
                Ok(read_be64(&mut self.reader)?)
            }
        }
    }

    fn find(&mut self, sha: &Sha) -> Result<Option<u64>> {
        if self.count == 0 {
            return Ok(None);
        }
        let first = sha[0] as usize;
        let mut low = if first == 0 {
            0
        } else {
            self.fanout(first - 1)?
        };
        let mut high = self.fanout(first)?;
        while low < high {
            let middle = low + (high - low) / 2;
            match self.sha_at(middle)?.cmp(sha) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Ok(Some(self.offset_at(middle)?)),
            }
        }
        Ok(None)
    }
}

fn find_packed(git_dir: &Path, sha: &Sha) -> Result<Option<(PathBuf, u64)>> {
    let pack_dir = git_dir.join("objects").join("pack");
    let entries = match fs::read_dir(&pack_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("idx") {
            continue;
        }
        let mut index = PackIndex::open(&path)?;
        if let Some(offset) = index.find(sha)? {
            let pack = path.with_extension("pack");
            if !pack.is_file() {
                return Err(bad(format!(
                    "Git pack {} is missing for index {}",
                    pack.display(),
                    path.display()
                )));
            }
            return Ok(Some((pack, offset)));
        }
    }
    Ok(None)
}

enum BaseRef {
    None,
    Offset(u64),
    Sha(Sha),
}

struct EntryHeader {
    raw_type: u8,
    size: u64,
    data_offset: u64,
    base: BaseRef,
}

fn read_entry_header(reader: &mut BufReader<File>, offset: u64) -> Result<EntryHeader> {
    reader.seek(SeekFrom::Start(offset))?;
    let mut byte = read_u8(reader)?;
    let raw_type = (byte >> 4) & 0x07;
    let mut size = (byte & 0x0f) as u64;
    let mut shift = 4u32;
    while byte & 0x80 != 0 {
        byte = read_u8(reader)?;
        let part = ((byte & 0x7f) as u64)
            .checked_shl(shift)
            .ok_or_else(|| bad("Git pack object size is too large"))?;
        size = size
            .checked_add(part)
            .ok_or_else(|| bad("Git pack object size is too large"))?;
        shift = shift
            .checked_add(7)
            .ok_or_else(|| bad("Git pack object size is too large"))?;
    }

    let base = match raw_type {
        6 => {
            let mut byte = read_u8(reader)?;
            let mut distance = (byte & 0x7f) as u64;
            while byte & 0x80 != 0 {
                byte = read_u8(reader)?;
                distance = distance
                    .checked_add(1)
                    .and_then(|value| value.checked_shl(7))
                    .and_then(|value| value.checked_add((byte & 0x7f) as u64))
                    .ok_or_else(|| bad("Git OFS_DELTA offset is too large"))?;
            }
            let base_offset = offset
                .checked_sub(distance)
                .ok_or_else(|| bad("Git OFS_DELTA points before the pack"))?;
            BaseRef::Offset(base_offset)
        }
        7 => {
            let mut sha = [0u8; 20];
            reader.read_exact(&mut sha)?;
            BaseRef::Sha(sha)
        }
        _ => BaseRef::None,
    };

    Ok(EntryHeader {
        raw_type,
        size,
        data_offset: reader.stream_position()?,
        base,
    })
}

struct Materialized {
    kind: Kind,
    size: u64,
    file: NamedTempFile,
}

fn copy_exact<R: Read>(source: &mut R, destination: &mut File, size: u64) -> Result<()> {
    let mut buffer = [0u8; COPY_BUFFER];
    let mut remaining = size;
    while remaining > 0 {
        let want = remaining.min(buffer.len() as u64) as usize;
        let count = source.read(&mut buffer[..want])?;
        if count == 0 {
            return Err(bad("truncated Git packed object"));
        }
        destination.write_all(&buffer[..count])?;
        remaining -= count as u64;
    }
    destination.flush()?;
    destination.seek(SeekFrom::Start(0))?;
    Ok(())
}

struct DeltaReader {
    delta: io::Take<ZlibDecoder<BufReader<File>>>,
    base: File,
    base_size: u64,
    base_position: u64,
    result_size: u64,
    remaining: u64,
    copy_remaining: u64,
    copy_offset: u64,
    literal: Vec<u8>,
    literal_position: usize,
}

impl DeltaReader {
    fn new(
        delta: io::Take<ZlibDecoder<BufReader<File>>>,
        base_path: &Path,
        base_size: u64,
    ) -> Result<Self> {
        let mut delta = delta;
        let declared_base = read_varint(&mut delta)?;
        let result_size = read_varint(&mut delta)?;
        if declared_base != base_size {
            return Err(bad("Git delta base size does not match its object"));
        }
        let base = File::open(base_path)?;
        Ok(Self {
            delta,
            base,
            base_size,
            base_position: 0,
            result_size,
            remaining: result_size,
            copy_remaining: 0,
            copy_offset: 0,
            literal: Vec::with_capacity(127),
            literal_position: 0,
        })
    }

    fn result_size(&self) -> u64 {
        self.result_size
    }

    fn read_copy_command(&mut self, command: u8) -> Result<()> {
        let mut offset = 0u64;
        for (bit, shift) in [(0x01, 0u32), (0x02, 8), (0x04, 16), (0x08, 24)] {
            if command & bit != 0 {
                offset |= (read_u8(&mut self.delta)? as u64) << shift;
            }
        }
        let mut size = 0u64;
        for (bit, shift) in [(0x10, 0u32), (0x20, 8), (0x40, 16)] {
            if command & bit != 0 {
                size |= (read_u8(&mut self.delta)? as u64) << shift;
            }
        }
        if size == 0 {
            size = 0x1_0000;
        }
        let end = offset
            .checked_add(size)
            .ok_or_else(|| bad("Git delta copy is too large"))?;
        if end > self.base_size {
            return Err(bad(format!(
                "Git delta copy is outside the base object (offset {offset}, size {size}, base {})",
                self.base_size
            )));
        }
        self.copy_offset = offset;
        self.copy_remaining = size;
        Ok(())
    }
}

impl Read for DeltaReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() || self.remaining == 0 {
            return Ok(0);
        }
        let mut written = 0usize;
        while written < output.len() && self.remaining > 0 {
            if self.literal_position < self.literal.len() {
                let count = (output.len() - written)
                    .min(self.literal.len() - self.literal_position)
                    .min(self.remaining as usize);
                let start = self.literal_position;
                output[written..written + count]
                    .copy_from_slice(&self.literal[start..start + count]);
                self.literal_position += count;
                self.remaining -= count as u64;
                written += count;
                continue;
            }
            if self.copy_remaining > 0 {
                let count = (output.len() - written)
                    .min(self.copy_remaining as usize)
                    .min(self.remaining as usize);
                if self.base_position != self.copy_offset {
                    self.base.seek(SeekFrom::Start(self.copy_offset))?;
                    self.base_position = self.copy_offset;
                }
                let read = self.base.read(&mut output[written..written + count])?;
                if read == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "truncated Git delta base",
                    ));
                }
                self.base_position += read as u64;
                self.copy_offset += read as u64;
                self.copy_remaining -= read as u64;
                self.remaining -= read as u64;
                written += read;
                continue;
            }
            let command = read_u8(&mut self.delta)?;
            if command & 0x80 != 0 {
                self.read_copy_command(command).map_err(io::Error::other)?;
                continue;
            }
            if command == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid Git delta instruction",
                ));
            }
            let mut literal = vec![0u8; command as usize];
            self.delta.read_exact(&mut literal)?;
            self.literal = literal;
            self.literal_position = 0;
        }
        Ok(written)
    }
}

fn materialize(git_dir: &Path, pack: &Path, offset: u64) -> Result<Materialized> {
    let mut reader = BufReader::new(File::open(pack)?);
    let header = read_entry_header(&mut reader, offset)?;
    match header.base {
        BaseRef::None => {
            let kind = Kind::from_raw(header.raw_type)?;
            reader.seek(SeekFrom::Start(header.data_offset))?;
            let mut decoder = ZlibDecoder::new(reader).take(header.size);
            let mut file = NamedTempFile::new()?;
            copy_exact(&mut decoder, file.as_file_mut(), header.size)?;
            Ok(Materialized {
                kind,
                size: header.size,
                file,
            })
        }
        BaseRef::Offset(base_offset) => {
            let base = materialize(git_dir, pack, base_offset)?;
            materialize_delta(reader, header, base, git_dir)
        }
        BaseRef::Sha(base_sha) => {
            let (base_pack, base_offset) = find_packed(git_dir, &base_sha)?
                .ok_or_else(|| bad("Git REF_DELTA base object is missing"))?;
            let base = materialize(git_dir, &base_pack, base_offset)?;
            materialize_delta(reader, header, base, git_dir)
        }
    }
}

fn materialize_delta(
    mut reader: BufReader<File>,
    header: EntryHeader,
    base: Materialized,
    _git_dir: &Path,
) -> Result<Materialized> {
    reader.seek(SeekFrom::Start(header.data_offset))?;
    let delta = ZlibDecoder::new(reader).take(header.size);
    let mut delta = DeltaReader::new(delta, base.file.path(), base.size)?;
    let result_size = delta.result_size();
    let mut file = NamedTempFile::new()?;
    copy_exact(&mut delta, file.as_file_mut(), result_size)?;
    if delta.remaining != 0 {
        return Err(bad("Git delta produced fewer bytes than declared"));
    }
    Ok(Materialized {
        kind: base.kind,
        size: result_size,
        file,
    })
}

fn with_entry<T>(
    git_dir: &Path,
    pack: &Path,
    offset: u64,
    expected: Kind,
    consume: impl FnOnce(u64, &mut dyn BufRead) -> Result<T>,
) -> Result<T> {
    let mut reader = BufReader::new(File::open(pack)?);
    let header = read_entry_header(&mut reader, offset)?;
    if !matches!(header.base, BaseRef::None) {
        let materialized = materialize(git_dir, pack, offset)?;
        if materialized.kind != expected {
            return Err(bad(format!(
                "Git object is {}, expected {}",
                materialized.kind.as_str(),
                expected.as_str()
            )));
        }
        let size = materialized.size;
        let mut file = materialized.file.into_file();
        file.seek(SeekFrom::Start(0))?;
        let mut buffered = BufReader::new(file);
        return consume(size, &mut buffered);
    }

    let kind = Kind::from_raw(header.raw_type)?;
    if kind != expected {
        return Err(bad(format!(
            "Git object is {}, expected {}",
            kind.as_str(),
            expected.as_str()
        )));
    }
    reader.seek(SeekFrom::Start(header.data_offset))?;
    let decoder = ZlibDecoder::new(reader).take(header.size);
    let mut buffered = BufReader::new(decoder);
    consume(header.size, &mut buffered)
}

/// Read one packed object by SHA and hand its content to `consume` as a stream.
pub fn with_object<T>(
    git_dir: &Path,
    sha: &Sha,
    expected: &str,
    consume: impl FnOnce(u64, &mut dyn BufRead) -> Result<T>,
) -> Result<T> {
    let expected = Kind::from_expected(expected)
        .ok_or_else(|| bad(format!("unsupported Git object type {expected}")))?;
    let hex = crate::git::to_hex(sha);
    let (pack, offset) =
        find_packed(git_dir, sha)?.ok_or_else(|| bad(format!("Git object {hex} is missing")))?;
    with_entry(git_dir, &pack, offset, expected, consume).map_err(|error| {
        bad(format!(
            "Git object {hex} at {} offset {offset}: {error}",
            pack.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;

    #[test]
    fn varint_roundtrip() {
        let mut encoded = Vec::new();
        let mut value = 300u64;
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            encoded.push(byte);
            if value == 0 {
                break;
            }
        }
        let mut cursor = io::Cursor::new(encoded);
        assert_eq!(read_varint(&mut cursor).unwrap(), 300);
    }

    #[test]
    fn delta_copy_command_uses_the_command_byte_once() {
        let dir = tempfile::tempdir().unwrap();
        let base_path = dir.path().join("base");
        fs::write(&base_path, b"abcdefghij").unwrap();

        // base size 10, result size 10, copy 10 bytes from offset 0.
        let instructions = [10u8, 10, 0x90, 10];
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&instructions).unwrap();
        let compressed = encoder.finish().unwrap();
        let delta_path = dir.path().join("delta");
        fs::write(&delta_path, compressed).unwrap();

        let delta = ZlibDecoder::new(BufReader::new(File::open(delta_path).unwrap()))
            .take(instructions.len() as u64);
        let mut reader = DeltaReader::new(delta, &base_path, 10).unwrap();
        assert_eq!(reader.result_size(), 10);

        let mut output = Vec::new();
        reader.read_to_end(&mut output).unwrap();
        assert_eq!(output, b"abcdefghij");
    }
}
