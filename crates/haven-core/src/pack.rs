use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::chunker::{compress_chunk, decompress_chunk};
use crate::crypto::MasterKey;
use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

/// Target packfile size (16 MiB) bundling small/medium chunks into fewer remote requests.
pub const PACK_TARGET_BYTES: usize = 16 * 1024 * 1024;
const PACK_CACHE_CAPACITY: usize = 4;

pub fn chunk_storage_key(hash: &str) -> String {
    let prefix = &hash[..2.min(hash.len())];
    format!("chunks/{prefix}/{hash}")
}

pub fn pack_data_key(pack_id: &str) -> String {
    format!("packs/{pack_id}.pack")
}

pub fn pack_index_key(pack_id: &str) -> String {
    format!("index/{pack_id}.idx")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackEntry {
    pub hash: String,
    pub offset: u64,
    pub length: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackIndex {
    pub pack_id: String,
    pub entries: Vec<PackEntry>,
}

#[derive(Debug, Clone)]
pub enum ChunkLocation {
    Packed {
        pack_id: String,
        offset: u64,
        length: u32,
    },
    /// Legacy loose chunk stored directly under `chunks/<ab>/<hash>` (v0.1/v0.2 compatibility).
    Loose(String),
}

/// Unified read/lookup index across modern packfiles (`packs/*.pack` + `index/*.idx`)
/// and legacy loose chunks (`chunks/<ab>/<hash>`).
pub struct ChunkStore {
    pub locations: HashMap<String, ChunkLocation>,
    pub packs: HashMap<String, PackIndex>,
    pub missing_packs: Vec<String>,
    pub orphaned_indices: Vec<PackIndex>,
    pub corrupt_indices: Vec<String>,
    /// Additional known copies of a chunk (e.g. a healed duplicate next to a corrupt pack).
    alternates: HashMap<String, Vec<ChunkLocation>>,
    pack_cache: VecDeque<(String, Vec<u8>)>,
}

impl ChunkStore {
    pub fn empty() -> Self {
        Self {
            locations: HashMap::new(),
            packs: HashMap::new(),
            missing_packs: Vec::new(),
            orphaned_indices: Vec::new(),
            corrupt_indices: Vec::new(),
            alternates: HashMap::new(),
            pack_cache: VecDeque::with_capacity(PACK_CACHE_CAPACITY),
        }
    }

    pub async fn load(
        backend: &dyn StorageBackend,
        master_key: Option<&MasterKey>,
    ) -> Result<Self> {
        let mut store = Self::empty();

        // 1. Discover physically present packfiles (`packs/<pack_id>.pack`).
        let pack_keys = backend.list("packs").await?;
        let mut live_packs: HashSet<String> = HashSet::new();
        for pkey in pack_keys {
            if let Some(fname) = pkey.rsplit('/').next() {
                if let Some(pid) = fname.strip_suffix(".pack") {
                    live_packs.insert(pid.to_string());
                }
            }
        }

        // 2. Load packfile indices (`index/<pack_id>.idx`), strictly tracking corrupt/missing items.
        let index_keys = backend.list("index").await?;
        for idx_key in index_keys {
            if !idx_key.ends_with(".idx") {
                continue;
            }
            let blob = match backend.get(&idx_key).await {
                Ok(b) => b,
                Err(_) => {
                    store.corrupt_indices.push(idx_key);
                    continue;
                }
            };
            let dec = match master_key {
                Some(k) => match k.decrypt(&blob) {
                    Ok(d) => d,
                    Err(_) => {
                        store.corrupt_indices.push(idx_key);
                        continue;
                    }
                },
                None => blob,
            };
            let Ok(raw) = decompress_chunk(&dec) else {
                store.corrupt_indices.push(idx_key);
                continue;
            };
            let Ok(index) = serde_json::from_slice::<PackIndex>(&raw) else {
                store.corrupt_indices.push(idx_key);
                continue;
            };
            if !live_packs.contains(&index.pack_id) {
                // Do NOT register chunks from an index whose backing `.pack` file is missing (H08).
                store.missing_packs.push(index.pack_id.clone());
                store.orphaned_indices.push(index);
                continue;
            }
            store.register_index(index);
        }

        // 3. Collect legacy v0.6.0 disk-image chunk hashes so raw-zstd image blocks under `chunks/`
        //    are NEVER misidentified or reused as file backup chunks (R08).
        let mut legacy_image_chunks: HashSet<String> = HashSet::new();
        if let Ok(image_keys) = backend.list("images").await {
            for ikey in image_keys {
                if !ikey.ends_with(".manifest.json") {
                    continue;
                }
                if let Ok(raw) = backend.get(&ikey).await {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&raw) {
                        if let Some(extents) = val.get("extents").and_then(|v| v.as_array()) {
                            for ext in extents {
                                if let Some(hash) = ext.get("hash").and_then(|h| h.as_str()) {
                                    legacy_image_chunks.insert(hash.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4. Register any legacy loose file chunks (`chunks/<ab>/<hash>`) for v0.1/v0.2 backward compatibility,
        //    excluding any hash belonging to a legacy disk image manifest (R08).
        let loose_keys = backend.list("chunks").await?;
        for key in loose_keys {
            if let Some(hash) = key.rsplit('/').next() {
                if legacy_image_chunks.contains(hash) {
                    continue;
                }
                store
                    .locations
                    .entry(hash.to_string())
                    .or_insert_with(|| ChunkLocation::Loose(key));
            }
        }

        Ok(store)
    }

    pub fn register_index(&mut self, index: PackIndex) {
        let pack_id = index.pack_id.clone();
        for entry in &index.entries {
            let new_loc = ChunkLocation::Packed {
                pack_id: pack_id.clone(),
                offset: entry.offset,
                length: entry.length,
            };
            if let Some(old) = self.locations.insert(entry.hash.clone(), new_loc) {
                self.alternates.entry(entry.hash.clone()).or_default().push(old);
            }
        }
        self.packs.insert(pack_id, index);
    }

    /// Switch to another known copy of `hash` (the current one becomes an alternate).
    /// Returns false if no alternate copy exists.
    pub fn rotate_location(&mut self, hash: &str) -> bool {
        let Some(alts) = self.alternates.get_mut(hash) else {
            return false;
        };
        if alts.is_empty() {
            return false;
        }
        let next = alts.remove(0);
        if let Some(cur) = self.locations.insert(hash.to_string(), next) {
            alts.push(cur);
        }
        true
    }

    pub fn contains(&self, hash: &str) -> bool {
        self.locations.contains_key(hash)
    }

    pub fn get_location(&self, hash: &str) -> Option<&ChunkLocation> {
        self.locations.get(hash)
    }

    pub async fn read_pack_bytes(
        &mut self,
        backend: &dyn StorageBackend,
        pack_id: &str,
    ) -> Result<Vec<u8>> {
        if let Some(pos) = self.pack_cache.iter().position(|(id, _)| id == pack_id) {
            let entry = self.pack_cache.remove(pos).unwrap();
            let bytes = entry.1.clone();
            self.pack_cache.push_front(entry);
            return Ok(bytes);
        }
        let bytes = backend.get(&pack_data_key(pack_id)).await?;
        if self.pack_cache.len() >= PACK_CACHE_CAPACITY {
            self.pack_cache.pop_back();
        }
        self.pack_cache.push_front((pack_id.to_string(), bytes.clone()));
        Ok(bytes)
    }

    /// Fetch the raw (still encrypted+compressed) chunk payload from either a packfile or legacy loose object.
    pub async fn read_chunk_blob(
        &mut self,
        backend: &dyn StorageBackend,
        hash: &str,
    ) -> Result<Vec<u8>> {
        let loc = self
            .locations
            .get(hash)
            .cloned()
            .ok_or_else(|| HavenError::Storage(format!("Chunk '{hash}' not found in repository")))?;

        match loc {
            ChunkLocation::Loose(key) => backend.get(&key).await,
            ChunkLocation::Packed {
                pack_id,
                offset,
                length,
            } => {
                let pack = self.read_pack_bytes(backend, &pack_id).await?;
                let start = offset as usize;
                let end = start.saturating_add(length as usize);
                if end > pack.len() {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Chunk '{hash}' offset/length exceeds pack '{pack_id}'"
                    )));
                }
                Ok(pack[start..end].to_vec())
            }
        }
    }
}

/// Buffers encrypted chunk blobs into 16 MiB packfiles and flushes `.pack` before `.idx`
/// so interrupted backups never leave dangling index references.
pub struct PackWriter {
    buf: Vec<u8>,
    entries: Vec<PackEntry>,
    pub bytes_uploaded: u64,
    pub touched_packs: HashSet<String>,
}

impl Default for PackWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl PackWriter {
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            entries: Vec::new(),
            bytes_uploaded: 0,
            touched_packs: HashSet::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn push(
        &mut self,
        hash: String,
        payload: Vec<u8>,
        backend: &dyn StorageBackend,
        master_key: Option<&MasterKey>,
        store: &mut ChunkStore,
        bw_limit_bps: u64,
    ) -> Result<()> {
        let offset = self.buf.len() as u64;
        let length = payload.len() as u32;
        self.buf.extend_from_slice(&payload);
        self.entries.push(PackEntry {
            hash,
            offset,
            length,
        });

        if self.buf.len() >= PACK_TARGET_BYTES {
            self.flush(backend, master_key, store, bw_limit_bps).await?;
        }
        Ok(())
    }

    pub async fn flush(
        &mut self,
        backend: &dyn StorageBackend,
        master_key: Option<&MasterKey>,
        store: &mut ChunkStore,
        bw_limit_bps: u64,
    ) -> Result<Option<String>> {
        if self.entries.is_empty() {
            return Ok(None);
        }

        let pack_id = Uuid::new_v4().simple().to_string();
        let data = std::mem::take(&mut self.buf);
        let entries = std::mem::take(&mut self.entries);
        let data_len = data.len() as u64;

        // Upload `.pack` data first.
        let upload_start = Instant::now();
        backend.put(&pack_data_key(&pack_id), data).await?;
        self.bytes_uploaded = self.bytes_uploaded.saturating_add(data_len);

        // Cooperative bandwidth throttling.
        if bw_limit_bps > 0 {
            let ideal = Duration::from_secs_f64(data_len as f64 / bw_limit_bps as f64);
            let actual = upload_start.elapsed();
            if ideal > actual {
                tokio::time::sleep(ideal - actual).await;
            }
        }

        // Upload compressed + encrypted `.idx` second.
        let index = PackIndex {
            pack_id: pack_id.clone(),
            entries,
        };
        let raw_idx = serde_json::to_vec(&index)?;
        let comp_idx = compress_chunk(&raw_idx, 3, false)?;
        let idx_payload = if let Some(key) = master_key {
            key.encrypt(&comp_idx)?
        } else {
            comp_idx
        };
        let idx_len = idx_payload.len() as u64;
        backend.put(&pack_index_key(&pack_id), idx_payload).await?;
        self.bytes_uploaded = self.bytes_uploaded.saturating_add(idx_len);

        store.register_index(index);
        self.touched_packs.insert(pack_id.clone());
        Ok(Some(pack_id))
    }

    pub async fn finish(
        &mut self,
        backend: &dyn StorageBackend,
        master_key: Option<&MasterKey>,
        store: &mut ChunkStore,
        bw_limit_bps: u64,
    ) -> Result<()> {
        let _ = self.flush(backend, master_key, store, bw_limit_bps).await?;
        Ok(())
    }
}
