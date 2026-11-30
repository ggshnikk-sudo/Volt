//! VCDIFF (RFC 3284) deltas via oxidelta — xdelta3-compatible, pure Rust.
//!
//! A delta is a cache, not the source of truth: deleting it must never lose data.

use oxidelta::compress::decoder;
use oxidelta::compress::encoder::{self, CompressOptions};

use crate::error::{Error, Result};

/// Build a VCDIFF patch that turns `source` into `target`.
pub fn encode(source: &[u8], target: &[u8]) -> Result<Vec<u8>> {
    let mut delta = Vec::new();
    encoder::encode_all(&mut delta, source, target, CompressOptions::default())
        .map_err(|e| Error::Delta(e.to_string()))?;
    Ok(delta)
}

/// Apply a VCDIFF patch to `source`.
pub fn apply(source: &[u8], delta: &[u8]) -> Result<Vec<u8>> {
    decoder::decode_all(source, delta).map_err(|e| Error::Delta(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vcdiff_roundtrip() {
        let source = b"the quick brown fox jumps over the lazy dog\n".repeat(64);
        let mut target = source.clone();
        target.splice(100..150, b"a very fast volt delta ".iter().copied());

        let delta = encode(&source, &target).unwrap();
        assert!(delta.len() < target.len());
        assert_eq!(apply(&source, &delta).unwrap(), target);
    }
}
