use std::path::Path;

use fastcdc::v2020::FastCDC;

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
}
