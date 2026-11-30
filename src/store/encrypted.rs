//! Streaming authenticated encryption wrapper for bundle files.
//!
//! Layout (integers little-endian):
//!   magic      8 bytes  "VOLTENC\0"
//!   version    u32 = 1
//!   kdf        u8 = 1 (Argon2id)
//!   mem_cost   u32 KiB
//!   time_cost  u32
//!   lanes      u32
//!   salt_len   u8 = 16
//!   salt       16 bytes
//!   nonce      12 bytes
//!   chunk_len  u32 (64 KiB by default)
//!   record*    u32 seq, u32 plaintext_len, ciphertext, 16-byte Poly1305 tag
//!   finish     record with plaintext_len = 0
//!
//! The header is authenticated as associated data of every record. Each record
//! uses a nonce derived from the random base nonce and its sequence number, so
//! the same key is safe for arbitrarily large streams. Plaintext bundles are
//! never held in memory in full; decrypt/verify write to a bounded temp file.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rand_core::{OsRng, RngCore};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

pub const MAGIC: &[u8; 8] = b"VOLTENC\0";
const VERSION: u32 = 1;
const KDF_ARGON2ID: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const DEFAULT_CHUNK: u32 = 64 * 1024;
const MAX_CHUNK: u32 = 1024 * 1024;

// Modest parameters keep interactive backups fast while still using a real
// memory-hard KDF. They are recorded in the header, so future versions can
// change them without breaking old files.
const MEM_COST_KIB: u32 = 16 * 1024;
const TIME_COST: u32 = 2;
const LANES: u32 = 1;

const HEADER_LEN: usize = 8 + 4 + 1 + 4 + 4 + 4 + 1 + SALT_LEN + NONCE_LEN + 4;

#[derive(Debug, Clone)]
struct Header {
    bytes: Vec<u8>,
    mem_cost: u32,
    time_cost: u32,
    lanes: u32,
    salt: [u8; SALT_LEN],
    nonce: [u8; NONCE_LEN],
    chunk_len: u32,
}

fn bad(message: impl Into<String>) -> Error {
    Error::Bundle(message.into())
}

fn derive_key(passphrase: &str, header: &Header) -> Result<Zeroizing<[u8; 32]>> {
    let params = Params::new(header.mem_cost, header.time_cost, header.lanes, Some(32))
        .map_err(|error| bad(format!("invalid encryption parameters: {error}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), &header.salt, &mut *key)
        .map_err(|error| bad(format!("key derivation failed: {error}")))?;
    Ok(key)
}

fn record_nonce(base: &[u8; NONCE_LEN], seq: u32) -> Nonce {
    let mut bytes = *base;
    for (offset, byte) in seq.to_le_bytes().iter().enumerate() {
        bytes[8 + offset] ^= byte;
    }
    *Nonce::from_slice(&bytes)
}

fn aad(header: &Header, seq: u32, length: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER_LEN + 8);
    bytes.extend_from_slice(&header.bytes);
    bytes.extend_from_slice(&seq.to_le_bytes());
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes
}

fn build_header(salt: [u8; SALT_LEN], nonce: [u8; NONCE_LEN]) -> Header {
    let mut bytes = Vec::with_capacity(HEADER_LEN);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.push(KDF_ARGON2ID);
    bytes.extend_from_slice(&MEM_COST_KIB.to_le_bytes());
    bytes.extend_from_slice(&TIME_COST.to_le_bytes());
    bytes.extend_from_slice(&LANES.to_le_bytes());
    bytes.push(SALT_LEN as u8);
    bytes.extend_from_slice(&salt);
    bytes.extend_from_slice(&nonce);
    bytes.extend_from_slice(&DEFAULT_CHUNK.to_le_bytes());
    Header {
        bytes,
        mem_cost: MEM_COST_KIB,
        time_cost: TIME_COST,
        lanes: LANES,
        salt,
        nonce,
        chunk_len: DEFAULT_CHUNK,
    }
}

/// Cheap magic check; passphrase verification happens during decryption.
pub fn is_encrypted(path: &Path) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; MAGIC.len()];
    let read = file.read(&mut magic)?;
    Ok(read == MAGIC.len() && magic == *MAGIC)
}

/// Encrypt an existing plaintext bundle into `output` in bounded memory.
pub fn encrypt_file(plain: &Path, output: &Path, passphrase: &str) -> Result<()> {
    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);
    let header = build_header(salt, nonce_bytes);
    if passphrase.is_empty() {
        return Err(bad("bundle passphrase must not be empty"));
    }
    let key = derive_key(passphrase, &header)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key[..]));

    let mut source = BufReader::new(File::open(plain)?);
    let mut destination = File::create(output)?;
    destination.write_all(&header.bytes)?;

    let mut buffer = vec![0u8; header.chunk_len as usize];
    let mut seq = 0u32;
    loop {
        let read = source.read(&mut buffer)?;
        let length = u32::try_from(read).map_err(|_| bad("encryption chunk is too large"))?;
        let ciphertext = cipher
            .encrypt(
                &record_nonce(&header.nonce, seq),
                chacha20poly1305::aead::Payload {
                    msg: &buffer[..read],
                    aad: &aad(&header, seq, length),
                },
            )
            .map_err(|_| bad("encryption failed"))?;
        destination.write_all(&seq.to_le_bytes())?;
        destination.write_all(&length.to_le_bytes())?;
        destination.write_all(&ciphertext)?;
        let finished = read == 0;
        seq = seq
            .checked_add(1)
            .ok_or_else(|| bad("encrypted bundle is too large"))?;
        if finished {
            break;
        }
    }
    destination.flush()?;
    Ok(())
}

/// Decrypt an encrypted bundle into `output` in bounded memory.
pub fn decrypt_file(input: &Path, output: &Path, passphrase: &str) -> Result<()> {
    let mut source = BufReader::new(File::open(input)?);
    let header = read_header(&mut source)?;
    let key = derive_key(passphrase, &header)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key[..]));
    let mut destination = File::create(output)?;

    let mut seq = 0u32;
    loop {
        let mut seq_bytes = [0u8; 4];
        source.read_exact(&mut seq_bytes)?;
        let record_seq = u32::from_le_bytes(seq_bytes);
        if record_seq != seq {
            return Err(bad("encrypted bundle records are out of order"));
        }
        let mut length_bytes = [0u8; 4];
        source.read_exact(&mut length_bytes)?;
        let length = u32::from_le_bytes(length_bytes);
        if length > header.chunk_len {
            return Err(bad("encrypted bundle record is too large"));
        }
        let framed = length as usize + TAG_LEN;
        let mut payload = vec![0u8; framed];
        source.read_exact(&mut payload)?;
        let plaintext = cipher
            .decrypt(
                &record_nonce(&header.nonce, seq),
                chacha20poly1305::aead::Payload {
                    msg: &payload,
                    aad: &aad(&header, seq, length),
                },
            )
            .map_err(|_| bad("wrong passphrase or damaged encrypted bundle"))?;
        if plaintext.len() != length as usize {
            return Err(bad("encrypted bundle record length mismatch"));
        }
        if length == 0 {
            let mut extra = [0u8; 1];
            match source.read(&mut extra) {
                Ok(0) => {}
                Ok(_) => return Err(bad("trailing bytes after encrypted bundle")),
                Err(error) => return Err(error.into()),
            }
            break;
        }
        destination.write_all(&plaintext)?;
        seq = seq
            .checked_add(1)
            .ok_or_else(|| bad("encrypted bundle is too large"))?;
    }
    destination.flush()?;
    Ok(())
}

fn read_header(source: &mut BufReader<File>) -> Result<Header> {
    let mut bytes = vec![0u8; HEADER_LEN];
    source.read_exact(&mut bytes)?;
    if &bytes[..MAGIC.len()] != MAGIC {
        return Err(bad("not an encrypted Volt bundle"));
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    if version != VERSION {
        return Err(bad(format!("unsupported encryption version {version}")));
    }
    if bytes[12] != KDF_ARGON2ID {
        return Err(bad("unsupported bundle KDF"));
    }
    let mem_cost = u32::from_le_bytes(bytes[13..17].try_into().unwrap());
    let time_cost = u32::from_le_bytes(bytes[17..21].try_into().unwrap());
    let lanes = u32::from_le_bytes(bytes[21..25].try_into().unwrap());
    let salt_len = bytes[25];
    if salt_len as usize != SALT_LEN {
        return Err(bad("unsupported encryption salt length"));
    }
    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&bytes[26..42]);
    let mut nonce = [0u8; NONCE_LEN];
    nonce.copy_from_slice(&bytes[42..54]);
    let chunk_len = u32::from_le_bytes(bytes[54..58].try_into().unwrap());
    if chunk_len == 0 || chunk_len > MAX_CHUNK {
        return Err(bad("unsupported encryption chunk size"));
    }
    if mem_cost == 0 || time_cost == 0 || lanes == 0 {
        return Err(bad("invalid encryption parameters"));
    }
    Ok(Header {
        bytes,
        mem_cost,
        time_cost,
        lanes,
        salt,
        nonce,
        chunk_len,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn encrypt_decrypt_roundtrip_and_reject_wrong_password() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain.volt");
        let encrypted = dir.path().join("encrypted.volt");
        let restored = dir.path().join("restored.volt");
        let payload = b"volt encrypted bundle payload".repeat(4096);
        fs::write(&plain, &payload).unwrap();

        assert!(!is_encrypted(&plain).unwrap());
        encrypt_file(&plain, &encrypted, "correct horse").unwrap();
        assert!(is_encrypted(&encrypted).unwrap());
        decrypt_file(&encrypted, &restored, "correct horse").unwrap();
        assert_eq!(fs::read(&restored).unwrap(), payload);
        assert!(decrypt_file(&encrypted, &restored, "wrong horse").is_err());
    }

    #[test]
    fn detects_tampered_ciphertext_and_header() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain.volt");
        let encrypted = dir.path().join("encrypted.volt");
        let restored = dir.path().join("restored.volt");
        fs::write(&plain, b"payload that must authenticate").unwrap();
        encrypt_file(&plain, &encrypted, "secret").unwrap();

        let mut bytes = fs::read(&encrypted).unwrap();
        let index = bytes.len() - 1;
        bytes[index] ^= 0xFF;
        fs::write(&encrypted, &bytes).unwrap();
        assert!(decrypt_file(&encrypted, &restored, "secret").is_err());

        encrypt_file(&plain, &encrypted, "secret").unwrap();
        let mut bytes = fs::read(&encrypted).unwrap();
        bytes[13] ^= 0xFF;
        fs::write(&encrypted, &bytes).unwrap();
        assert!(decrypt_file(&encrypted, &restored, "secret").is_err());
    }
}
