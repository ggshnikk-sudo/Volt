use blake3::Hasher;

pub const HASH_LEN: usize = 32;
pub type Hash = [u8; HASH_LEN];

const CHUNK_DOMAIN: &[u8] = b"volt-chunk-v1\0";
const FILE_DOMAIN: &[u8] = b"volt-file-v1\0";
const PACK_DOMAIN: &[u8] = b"volt-pack-v1\0";

/// Content ID of one chunk. The domain prefix keeps chunks distinct from file IDs.
pub fn chunk_hash(data: &[u8]) -> Hash {
    let mut hasher = Hasher::new();
    hasher.update(CHUNK_DOMAIN);
    hasher.update(data);
    hasher.finalize().into()
}

/// Incrementally builds the same file ID without holding all chunk hashes in memory.
pub struct FileIdBuilder {
    hasher: Hasher,
    chunks: usize,
}

impl FileIdBuilder {
    pub fn new(size: u64) -> Self {
        let mut hasher = Hasher::new();
        hasher.update(FILE_DOMAIN);
        hasher.update(&size.to_le_bytes());
        Self { hasher, chunks: 0 }
    }

    pub fn push(&mut self, hash: &Hash) {
        self.hasher.update(hash);
        self.chunks += 1;
    }

    pub fn chunks(&self) -> usize {
        self.chunks
    }

    pub fn finish(self) -> Hash {
        self.hasher.finalize().into()
    }
}

/// File ID: depends on size and ordered chunk hashes, never on path or metadata.
pub fn file_id(size: u64, chunk_hashes: &[Hash]) -> Hash {
    let mut builder = FileIdBuilder::new(size);
    for hash in chunk_hashes {
        builder.push(hash);
    }
    builder.finish()
}

/// Deterministic pack ID from the sorted chunk hashes it contains.
pub fn pack_id(chunk_hashes: &[Hash]) -> Hash {
    let mut hasher = Hasher::new();
    hasher.update(PACK_DOMAIN);
    for hash in chunk_hashes {
        hasher.update(hash);
    }
    hasher.finalize().into()
}

/// Hex-encode a full hash or a prefix of one.
pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn from_hex(text: &str) -> Option<Hash> {
    if text.len() != HASH_LEN * 2 {
        return None;
    }
    let mut out = [0u8; HASH_LEN];
    for (i, chunk) in text.as_bytes().chunks_exact(2).enumerate() {
        let hi = (chunk[0] as char).to_digit(16)?;
        let lo = (chunk[1] as char).to_digit(16)?;
        out[i] = ((hi << 4) | lo) as u8;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        let hash = chunk_hash(b"volt");
        assert_eq!(from_hex(&to_hex(&hash)), Some(hash));
        assert_eq!(from_hex("zz"), None);
    }

    #[test]
    fn file_id_changes_with_content_and_order() {
        let a = chunk_hash(b"a");
        let b = chunk_hash(b"b");
        assert_ne!(file_id(2, &[a, b]), file_id(2, &[b, a]));
        assert_ne!(file_id(2, &[a, b]), file_id(3, &[a, b]));
    }
}
