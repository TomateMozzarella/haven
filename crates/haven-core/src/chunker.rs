use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};

use fastcdc::v2020::{FastCDC, StreamCDC};

use crate::error::{HavenError, Result};

/// FastCDC chunk size bounds: 256 KiB min, 1 MiB avg, 4 MiB max.
pub const CHUNK_MIN: u32 = 256 * 1024;
pub const CHUNK_AVG: u32 = 1024 * 1024;
pub const CHUNK_MAX: u32 = 4 * 1024 * 1024;

/// Magic byte prefix for chunk payload framing:
/// 0x00 = raw uncompressed, 0x01 = zstd compressed.
const FLAG_RAW: u8 = 0x00;
const FLAG_ZSTD: u8 = 0x01;

/// Extensions that are already compressed; adaptive compression skips zstd for maximum throughput.
const INCOMPRESSIBLE_EXTS: &[&str] = &[
    "7z", "aac", "apk", "avi", "avif", "br", "bz2", "deb", "dmg", "flac", "flv", "gif", "gz",
    "heic", "heif", "iso", "jpeg", "jpg", "lz4", "lzma", "m4a", "m4v", "mkv", "mov", "mp3", "mp4",
    "ogg", "opus", "pdf", "png", "rar", "rpm", "tgz", "webm", "webp", "wmv", "xz", "zip", "zst",
];

pub fn is_likely_incompressible(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            INCOMPRESSIBLE_EXTS.binary_search(&lower.as_str()).is_ok()
        })
        .unwrap_or(false)
}

pub struct ChunkData {
    pub hash: String,
    pub offset: usize,
    pub length: usize,
}

/// Reader wrapper that feeds every byte read into a shared BLAKE3 hasher for streaming file hashing.
struct TeeHashReader<R: Read> {
    inner: R,
    hasher: Arc<Mutex<blake3::Hasher>>,
}

impl<R: Read> Read for TeeHashReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            if let Ok(mut h) = self.hasher.lock() {
                h.update(&buf[..n]);
            }
        }
        Ok(n)
    }
}

/// Streaming FastCDC reader producing bounded-memory chunk batches and the final full-file BLAKE3 hash.
pub struct StreamingFileChunker {
    cdc: StreamCDC<TeeHashReader<BufReader<File>>>,
    hasher: Arc<Mutex<blake3::Hasher>>,
    bytes_read: u64,
    done: bool,
}

impl StreamingFileChunker {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let reader = BufReader::with_capacity(256 * 1024, file);
        let hasher = Arc::new(Mutex::new(blake3::Hasher::new()));
        let tee = TeeHashReader {
            inner: reader,
            hasher: Arc::clone(&hasher),
        };
        let cdc = StreamCDC::new(tee, CHUNK_MIN, CHUNK_AVG, CHUNK_MAX);
        Ok(Self {
            cdc,
            hasher,
            bytes_read: 0,
            done: false,
        })
    }

    /// Read up to `max_chunks` raw chunks without loading the entire file into memory.
    pub fn next_batch(&mut self, max_chunks: usize) -> Result<Vec<Vec<u8>>> {
        if self.done {
            return Ok(Vec::new());
        }
        let mut batch = Vec::with_capacity(max_chunks);
        let mut batch_bytes = 0usize;
        let max_batch_bytes = 16 * 1024 * 1024;
        for _ in 0..max_chunks {
            match self.cdc.next() {
                Some(Ok(chunk)) => {
                    let len = chunk.data.len();
                    batch_bytes += len;
                    self.bytes_read = self.bytes_read.saturating_add(len as u64);
                    batch.push(chunk.data);
                    if batch_bytes >= max_batch_bytes {
                        break;
                    }
                }
                Some(Err(e)) => {
                    self.done = true;
                    return Err(HavenError::Io(std::io::Error::other(format!(
                        "FastCDC stream read error: {e}"
                    ))));
                }
                None => {
                    self.done = true;
                    break;
                }
            }
        }
        Ok(batch)
    }

    pub fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    /// Finalize the incremental full-file BLAKE3 hash (call after `next_batch` returns empty).
    pub fn finish_file_hash(self) -> String {
        let guard = self.hasher.lock().unwrap();
        guard.finalize().to_hex().to_string()
    }
}

/// Split an in-memory buffer into content-defined chunks using FastCDC + BLAKE3.
pub fn chunk_bytes(data: &[u8]) -> Vec<ChunkData> {
    if data.is_empty() {
        return Vec::new();
    }
    let chunker = FastCDC::new(data, CHUNK_MIN, CHUNK_AVG, CHUNK_MAX);
    chunker
        .map(|c| {
            let slice = &data[c.offset..c.offset + c.length];
            let hash = blake3::hash(slice).to_hex().to_string();
            ChunkData {
                hash,
                offset: c.offset,
                length: c.length,
            }
        })
        .collect()
}

/// Compress a chunk with Zstandard if beneficial and allowed by adaptive settings.
pub fn compress_chunk(raw: &[u8], level: i32, skip_compression: bool) -> Result<Vec<u8>> {
    if level <= 0 || skip_compression || raw.len() < 128 {
        let mut out = Vec::with_capacity(1 + raw.len());
        out.push(FLAG_RAW);
        out.extend_from_slice(raw);
        return Ok(out);
    }

    let compressed = zstd::bulk::compress(raw, level)
        .map_err(|e| HavenError::Io(std::io::Error::other(format!("zstd compress: {e}"))))?;

    // Only keep compressed representation if it actually saves space
    if compressed.len() + 16 < raw.len() {
        let mut out = Vec::with_capacity(1 + compressed.len());
        out.push(FLAG_ZSTD);
        out.extend_from_slice(&compressed);
        Ok(out)
    } else {
        let mut out = Vec::with_capacity(1 + raw.len());
        out.push(FLAG_RAW);
        out.extend_from_slice(raw);
        Ok(out)
    }
}

pub fn decompress_chunk(framed: &[u8]) -> Result<Vec<u8>> {
    if framed.is_empty() {
        return Err(HavenError::IntegrityFailed("Empty chunk payload".into()));
    }
    match framed[0] {
        FLAG_RAW => Ok(framed[1..].to_vec()),
        FLAG_ZSTD => zstd::stream::decode_all(&framed[1..])
            .map_err(|e| HavenError::IntegrityFailed(format!("zstd decompress failed: {e}"))),
        other => Err(HavenError::IntegrityFailed(format!(
            "Unknown chunk compression flag: {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fastcdc_and_compression_roundtrip() {
        let data = vec![b'A'; 600_000];
        let chunks = chunk_bytes(&data);
        assert!(!chunks.is_empty());
        let first = &data[chunks[0].offset..chunks[0].offset + chunks[0].length];
        let packed = compress_chunk(first, 3, false).unwrap();
        assert!(packed.len() < first.len() / 10);
        let unpacked = decompress_chunk(&packed).unwrap();
        assert_eq!(unpacked, first);
    }

    #[test]
    fn streaming_chunker_matches_full_hash() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("big.bin");
        let content: Vec<u8> = (0..1_800_000u32).map(|i| (i.wrapping_mul(31) % 251) as u8).collect();
        std::fs::write(&file_path, &content).unwrap();

        let mut chunker = StreamingFileChunker::open(&file_path).unwrap();
        let mut reassembled = Vec::new();
        loop {
            let batch = chunker.next_batch(2).unwrap();
            if batch.is_empty() {
                break;
            }
            for c in batch {
                reassembled.extend_from_slice(&c);
            }
        }
        let streamed_hash = chunker.finish_file_hash();
        let expected_hash = blake3::hash(&content).to_hex().to_string();
        assert_eq!(streamed_hash, expected_hash);
        assert_eq!(reassembled, content);
    }
}
