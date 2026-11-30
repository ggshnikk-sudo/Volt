use std::fs;
use std::path::Path;

use fastcdc::v2020::FastCDC;

use crate::config::ChunkingConfig;
use crate::error::{Error, Result};

/// A half-open slice `[offset, offset + len)` of the source buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkSpan {
    pub offset: usize,
    pub len: usize,
}

/// Deterministic content-defined split. Same bytes + same config => same cut points.
pub fn split(data: &[u8], config: &ChunkingConfig) -> Vec<ChunkSpan> {
    if data.is_empty() {
        return Vec::new();
    }
    FastCDC::new(
        data,
        config.min_size as usize,
        config.avg_size as usize,
        config.max_size as usize,
    )
    .map(|entry| ChunkSpan {
        offset: entry.offset,
        len: entry.length,
    })
    .collect()
}

/// Bounded-memory variant: `StreamCDC` keeps only one max-size chunk buffer.
/// Returns `(file size, chunk count)`; chunks are handed to `sink` as they are cut.
pub fn stream_file(
    path: &Path,
    config: &ChunkingConfig,
    mut sink: impl FnMut(Vec<u8>) -> Result<()>,
) -> Result<(u64, usize)> {
    let file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let chunker = fastcdc::v2020::StreamCDC::new(
        file,
        config.min_size as usize,
        config.avg_size as usize,
        config.max_size as usize,
    );

    let mut count = 0;
    for chunk in chunker {
        let chunk = chunk.map_err(|error| Error::Chunker(error.to_string()))?;
        sink(chunk.data)?;
        count += 1;
    }
    Ok((size, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::collections::HashSet;

    fn pseudo_random(len: usize) -> Vec<u8> {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn spans_cover_input_without_gaps() {
        let data = pseudo_random(3 * 1024 * 1024);
        let spans = split(&data, &Config::default().chunking);
        assert!(!spans.is_empty());
        let mut cursor = 0;
        for span in &spans {
            assert_eq!(span.offset, cursor);
            assert!(span.len > 0);
            cursor += span.len;
        }
        assert_eq!(cursor, data.len());
    }

    #[test]
    fn split_is_deterministic() {
        let data = pseudo_random(2 * 1024 * 1024);
        let config = Config::default().chunking;
        assert_eq!(split(&data, &config), split(&data, &config));
    }

    #[test]
    fn insertion_keeps_most_chunks_shared() {
        let data = pseudo_random(8 * 1024 * 1024);
        let config = Config::default().chunking;
        let before: HashSet<Vec<u8>> = split(&data, &config)
            .iter()
            .map(|s| data[s.offset..s.offset + s.len].to_vec())
            .collect();

        let mut changed = data.clone();
        changed.splice(64..64, [7u8]);
        let after: HashSet<Vec<u8>> = split(&changed, &config)
            .iter()
            .map(|s| changed[s.offset..s.offset + s.len].to_vec())
            .collect();

        let shared = before.intersection(&after).count();
        assert!(
            shared >= before.len().saturating_sub(2),
            "expected most chunks to survive, shared={shared}, before={}, after={}",
            before.len(),
            after.len()
        );
    }

    #[test]
    fn streaming_matches_in_memory_cut_points() {
        use crate::hash::chunk_hash;

        let data = pseudo_random(3 * 1024 * 1024);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stream.bin");
        fs::write(&path, &data).unwrap();

        let config = Config::default().chunking;
        let mut streamed = Vec::new();
        let (size, count) = stream_file(&path, &config, |bytes| {
            streamed.push(chunk_hash(&bytes));
            Ok(())
        })
        .unwrap();
        assert_eq!(size, data.len() as u64);
        assert_eq!(count, streamed.len());

        let expected: Vec<_> = split(&data, &config)
            .iter()
            .map(|span| chunk_hash(&data[span.offset..span.offset + span.len]))
            .collect();
        assert_eq!(streamed, expected);
    }
}
