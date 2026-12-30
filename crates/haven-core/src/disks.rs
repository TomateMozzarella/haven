//! Bare-Metal Disk & Partition Imaging, Safe Disk Cloning, and Bootable Rescue Media Builder (v0.6.0).
//!
//! - **Disk Inventory**: Enumerates physical disks & partitions via Windows CIM (`Get-Disk` /
//!   `Get-Partition` / `Get-Volume`) or Linux `lsblk -J` without requiring elevated privileges.
//! - **Sparse-Aware Deduplicated Raw Imaging**: Streams 4 MiB aligned blocks, skips all-zero
//!   extents, deduplicates chunks by BLAKE3 hash, compresses with Zstandard, and optionally
//!   encrypts with Argon2id + AES-256-GCM. On Windows, live drive letters leverage VSS shadow
//!   copies when requested.
//! - **Safe Disk Cloning**: Refuses to overwrite the running system disk, verifies target serial
//!   confirmation, streams 4 MiB aligned blocks, and optionally verifies bit-exact BLAKE3 parity.
//! - **Bootable Rescue Media Builder**: Generates a self-contained offline recovery kit (embedded
//!   `haven` CLI, interactive WinPE & Linux recovery scripts, Windows ADK WinPE ISO builder, and
//!   optional direct Linux ISO creation via `xorriso` / `mkisofs`).

use crate::crypto::{MasterKey, RepoKeyHeader};
use crate::error::{HavenError, Result};
use crate::model::{
    CipherSuite, DiskCloneReport, DiskCloneRequest, DiskImageReport, DiskImageRequest,
    DiskImageRestoreRequest, DiskInfo, DiskInventory, RescueMediaReport, RescueMediaRequest,
};
#[cfg(target_os = "linux")]
use crate::model::PartitionInfo;
use crate::storage::local::atomic_replace;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use uuid::Uuid;

const BLOCK_SIZE: usize = 4 * 1024 * 1024; // 4 MiB aligned streaming blocks
const IMAGE_CHUNKS_DIR: &str = "image_chunks";
const IMAGE_REPO_HEADER: &str = "image_repo.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ImageRepoHeader {
    format_version: u32,
    encrypted: bool,
    key_header: Option<RepoKeyHeader>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ImageExtent {
    Zero { length: u64 },
    Chunk { hash: String, raw_len: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DiskImageManifest {
    pub(crate) format_version: u32,
    pub(crate) image_id: String,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) source_device: String,
    pub(crate) total_bytes: u64,
    pub(crate) allocated_bytes: u64,
    pub(crate) zero_blocks_skipped: u64,
    pub(crate) blake3_digest: String,
    pub(crate) encrypted: bool,
    pub(crate) key_header: Option<RepoKeyHeader>,
    pub(crate) extents: Vec<ImageExtent>,
    pub(crate) disk_layout: Vec<DiskInfo>,
}

/// Returns `true` if the current process has Administrator (Windows) or root (Linux) privileges.
pub fn is_elevated() -> bool {
    #[cfg(unix)]
    {
        if let Ok(status) = fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    let parts: Vec<&str> = rest.split_whitespace().collect();
                    if parts.get(1).copied() == Some("0") {
                        return true;
                    }
                }
            }
        }
        false
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("whoami")
            .args(["/groups"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| {
                let s = String::from_utf8_lossy(&o.stdout);
                s.contains("S-1-16-12288") || s.contains("S-1-16-16384")
            })
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Return full disk & partition inventory together with current elevation state.
pub fn get_disk_inventory() -> Result<DiskInventory> {
    let disks = list_disks()?;
    Ok(DiskInventory {
        is_elevated: is_elevated(),
        platform: std::env::consts::OS.to_string(),
        disks,
    })
}

/// Enumerate physical disks and their partitions on Windows or Linux.
pub fn list_disks() -> Result<Vec<DiskInfo>> {
    #[cfg(windows)]
    {
        list_disks_windows()
    }
    #[cfg(target_os = "linux")]
    {
        list_disks_linux()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Ok(Vec::new())
    }
}

#[cfg(windows)]
fn list_disks_windows() -> Result<Vec<DiskInfo>> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ps_script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$disks = @(Get-Disk | Sort-Object Number | ForEach-Object {
  $d = $_
  $parts = @(Get-Partition -DiskNumber $d.Number | Sort-Object PartitionNumber | ForEach-Object {
    $p = $_
    $vol = if ($p.DriveLetter) { Get-Volume -DriveLetter $p.DriveLetter } else { $null }
    $used = if ($vol -and $vol.Size -gt 0) { [int64]($vol.Size - $vol.SizeRemaining) } else { $null }
    [PSCustomObject]@{
      id = if ($p.DriveLetter) { "\\.\$($p.DriveLetter):" } else { "\\.\PhysicalDrive$($d.Number)p$($p.PartitionNumber)" }
      number = [int]$p.PartitionNumber
      label = if ($vol -and $vol.FileSystemLabel) { [string]$vol.FileSystemLabel } else { "" }
      mount_point = if ($p.DriveLetter) { "$($p.DriveLetter):\" } else { $null }
      filesystem = if ($vol -and $vol.FileSystem) { [string]$vol.FileSystem } else { [string]$p.Type }
      size_bytes = [uint64]$p.Size
      used_bytes = $used
      offset_bytes = [uint64]$p.Offset
      is_boot = [bool]($p.IsBoot -or $p.IsActive -or $p.IsSystem)
    }
  })
  [PSCustomObject]@{
    id = "\\.\PhysicalDrive$($d.Number)"
    model = [string]$d.FriendlyName
    serial = if ($d.SerialNumber) { ([string]$d.SerialNumber).Trim() } else { "DISK-$($d.Number)" }
    size_bytes = [uint64]$d.Size
    bus_type = [string]$d.BusType
    partition_style = [string]$d.PartitionStyle
    is_system_disk = [bool]($d.IsSystem -or $d.IsBoot)
    is_removable = [bool]($d.BusType -eq 'USB')
    partitions = $parts
  }
})
$disks | ConvertTo-Json -Depth 6 -Compress
"#;

    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| HavenError::Storage(format!("Failed to query Windows disks: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(HavenError::Storage(format!(
            "Windows disk enumeration failed ({}): {}",
            output.status,
            stderr.trim()
        )));
    }

    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() || raw == "null" {
        return Ok(Vec::new());
    }
    if raw.starts_with('{') {
        let single: DiskInfo = serde_json::from_str(&raw)?;
        Ok(vec![single])
    } else {
        let list: Vec<DiskInfo> = serde_json::from_str(&raw)?;
        Ok(list)
    }
}

#[cfg(target_os = "linux")]
fn list_disks_linux() -> Result<Vec<DiskInfo>> {
    let out = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,PATH,TYPE,MODEL,SERIAL,SIZE,TRAN,PTTYPE,RM,MOUNTPOINT,FSTYPE,LABEL,PARTN,START,FSUSED",
        ])
        .output()
        .map_err(|e| HavenError::Storage(format!("Failed to execute lsblk: {e}")))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(HavenError::Storage(format!(
            "lsblk failed ({}): {}",
            out.status,
            stderr.trim()
        )));
    }

    #[derive(Deserialize)]
    struct LsblkRoot {
        blockdevices: Vec<LsblkDev>,
    }
    #[derive(Deserialize)]
    struct LsblkDev {
        path: Option<String>,
        #[serde(rename = "type")]
        dev_type: Option<String>,
        model: Option<String>,
        serial: Option<String>,
        size: Option<u64>,
        tran: Option<String>,
        pttype: Option<String>,
        rm: Option<bool>,
        mountpoint: Option<String>,
        fstype: Option<String>,
        label: Option<String>,
        partn: Option<u32>,
        start: Option<u64>,
        fsused: Option<u64>,
        #[serde(default)]
        children: Vec<LsblkDev>,
    }

    let parsed: LsblkRoot = serde_json::from_slice(&out.stdout)
        .map_err(|e| HavenError::Storage(format!("Failed to parse lsblk JSON output: {e}")))?;

    let mut disks = Vec::new();
    for dev in parsed.blockdevices {
        if dev.dev_type.as_deref() != Some("disk") {
            continue;
        }
        let mut is_system = dev.mountpoint.as_deref() == Some("/");
        let mut partitions = Vec::new();
        for (idx, child) in dev.children.iter().enumerate() {
            let mp = child.mountpoint.clone();
            let is_boot = matches!(mp.as_deref(), Some("/") | Some("/boot") | Some("/boot/efi"));
            if is_boot {
                is_system = true;
            }
            partitions.push(PartitionInfo {
                id: child.path.clone().unwrap_or_default(),
                number: child.partn.unwrap_or((idx + 1) as u32),
                label: child.label.clone().unwrap_or_default(),
                mount_point: mp,
                filesystem: child.fstype.clone().unwrap_or_else(|| "raw".into()),
                size_bytes: child.size.unwrap_or(0),
                used_bytes: child.fsused,
                offset_bytes: child.start.unwrap_or(0).saturating_mul(512),
                is_boot,
            });
        }
        disks.push(DiskInfo {
            id: dev.path.clone().unwrap_or_default(),
            model: dev
                .model
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "Linux Disk".into()),
            serial: dev
                .serial
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| dev.path.clone().unwrap_or_default()),
            size_bytes: dev.size.unwrap_or(0),
            bus_type: dev
                .tran
                .map(|t| t.to_uppercase())
                .unwrap_or_else(|| "BLOCK".into()),
            partition_style: dev
                .pttype
                .map(|p| p.to_uppercase())
                .unwrap_or_else(|| "RAW".into()),
            is_system_disk: is_system,
            is_removable: dev.rm.unwrap_or(false),
            partitions,
        });
    }
    Ok(disks)
}

fn is_all_zero(buf: &[u8]) -> bool {
    let (prefix, aligned, suffix) = unsafe { buf.align_to::<u64>() };
    prefix.iter().all(|&b| b == 0)
        && aligned.iter().all(|&w| w == 0)
        && suffix.iter().all(|&b| b == 0)
}

fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let fname = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let tmp = target.with_file_name(format!(".{fname}.{}.haven-tmp", Uuid::new_v4().simple()));
    let write_res: Result<()> = (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = atomic_replace(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn dir_has_entries(dir: &Path) -> Result<bool> {
    if !dir.exists() {
        return Ok(false);
    }
    let mut rd = fs::read_dir(dir)?;
    Ok(rd.next().transpose()?.is_some())
}

fn validate_safe_id(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || value.contains('/')
        || value.contains('\\')
        || value.contains("..")
        || value.contains('\0')
    {
        return Err(HavenError::InvalidConfig(format!("Invalid {label}: '{value}'")));
    }
    Ok(())
}

fn validate_chunk_hash(hash: &str) -> Result<()> {
    if hash.len() < 4 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HavenError::IntegrityFailed(format!(
            "Invalid image chunk hash: '{hash}'"
        )));
    }
    Ok(())
}

fn open_or_init_image_repo(
    dest: &Path,
    encrypted: bool,
    passphrase: &str,
) -> Result<(Option<MasterKey>, Option<RepoKeyHeader>)> {
    let header_path = dest.join(IMAGE_REPO_HEADER);
    let image_chunks_dir = dest.join(IMAGE_CHUNKS_DIR);
    let images_dir = dest.join("images");

    if header_path.exists() {
        let raw = fs::read(&header_path).map_err(|e| {
            HavenError::Storage(format!("Failed to read image repository header: {e}"))
        })?;
        let hdr: ImageRepoHeader = serde_json::from_slice(&raw).map_err(|e| {
            HavenError::IntegrityFailed(format!("Corrupt image repository header: {e}"))
        })?;
        if hdr.format_version != 1 {
            return Err(HavenError::InvalidConfig(format!(
                "Unsupported image repository format_version {}",
                hdr.format_version
            )));
        }
        if hdr.encrypted != encrypted {
            return Err(HavenError::InvalidConfig(format!(
                "Image repository encryption mode mismatch (repo encrypted={}, requested={encrypted})",
                hdr.encrypted
            )));
        }
        if hdr.encrypted {
            let kh = hdr.key_header.clone().ok_or_else(|| {
                HavenError::Crypto("Image repository header missing key_header".into())
            })?;
            let key = MasterKey::unlock_repo_header(passphrase, &kh)?;
            return Ok((Some(key), Some(kh)));
        }
        return Ok((None, None));
    }

    // Refuse creating a fresh header over orphaned existing image data (H03, H09).
    if dir_has_entries(&image_chunks_dir)? || dir_has_entries(&images_dir)? {
        return Err(HavenError::IntegrityFailed(
            "Image repository contains existing images/chunks without image_repo.json — refusing to initialize a new encryption context"
                .into(),
        ));
    }

    let (master_key, key_header) = if encrypted {
        let (kh, key) = MasterKey::create_repo_header(passphrase, CipherSuite::Aes256Gcm)?;
        (Some(key), Some(kh))
    } else {
        (None, None)
    };

    let hdr = ImageRepoHeader {
        format_version: 1,
        encrypted,
        key_header: key_header.clone(),
    };
    let encoded = serde_json::to_vec_pretty(&hdr)?;
    fs::create_dir_all(dest)?;
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&header_path)
        .map_err(|e| {
            HavenError::Storage(format!(
                "Failed to exclusively initialize image_repo.json: {e}"
            ))
        })?;
    if let Err(e) = f.write_all(&encoded).and_then(|_| f.sync_all()) {
        let _ = fs::remove_file(&header_path);
        return Err(HavenError::Io(e));
    }
    Ok((master_key, key_header))
}

/// Returns `true` when `path` refers to an OS raw disk/partition/device path rather than a regular file.
pub fn is_device_path(path: &str) -> bool {
    let trimmed = path.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("/dev/") || lower.starts_with(r"\\.\") {
        return true;
    }
    // `std::fs::canonicalize` on Windows prefixes regular files with `\\?\C:\...`.
    // Only treat `\\?\` as a device when it targets a raw device namespace or bare drive root.
    let check = if let Some(rest) = lower.strip_prefix(r"\\?\") {
        if rest.starts_with("unc\\") {
            return false;
        }
        if rest.starts_with("physicaldrive")
            || rest.starts_with("volume{")
            || rest.starts_with("globalroot\\")
            || rest.starts_with("scsi#")
            || rest.starts_with("ide#")
            || rest.starts_with("nvme#")
        {
            return true;
        }
        rest
    } else {
        lower.as_str()
    };
    // Bare Windows drive root like `C:` or `C:\` (not regular file paths like `C:\dir\out.img`).
    let b = check.as_bytes();
    if b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b == [b[0], b':', b'\\'] || b == [b[0], b':', b'/'])
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if let Ok(meta) = fs::metadata(trimmed) {
            let ft = meta.file_type();
            if ft.is_block_device() || ft.is_char_device() {
                return true;
            }
        }
    }
    false
}

/// Create a sparse-aware, deduplicated, optionally encrypted bare-metal disk/partition image
/// in an isolated `image_chunks/` namespace with a shared `image_repo.json` key header (H03, H04).
pub fn create_disk_image(req: &DiskImageRequest) -> Result<DiskImageReport> {
    let started = Instant::now();
    let dest = PathBuf::from(&req.destination_dir);
    let chunks_dir = dest.join(IMAGE_CHUNKS_DIR);
    let images_dir = dest.join("images");

    let encrypted = !req.passphrase.trim().is_empty();
    let (master_key, key_header) = open_or_init_image_repo(&dest, encrypted, &req.passphrase)?;

    fs::create_dir_all(&chunks_dir)?;
    fs::create_dir_all(&images_dir)?;

    // On Windows, if `use_vss` is enabled and source looks like a drive letter (e.g. `\\.\C:` or `C:`),
    // capture a live VSS shadow copy so mounted OS volumes can be imaged cleanly.
    #[cfg(windows)]
    let _vss_guard: Option<crate::vss::VssGuard>;
    let read_path: PathBuf = {
        #[cfg(windows)]
        {
            let trimmed = req.source_device.trim().trim_start_matches(r"\\.\");
            if req.use_vss
                && is_device_path(&req.source_device)
                && trimmed.len() >= 2
                && trimmed.as_bytes()[1] == b':'
                && trimmed.as_bytes()[0].is_ascii_alphabetic()
            {
                let drive_root = format!("{}:\\", trimmed.chars().next().unwrap().to_ascii_uppercase());
                let guard = crate::vss::VssGuard::acquire(Path::new(&drive_root), true);
                let resolved = guard
                    .shadow_device()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from(&req.source_device));
                _vss_guard = Some(guard);
                resolved
            } else {
                _vss_guard = None;
                PathBuf::from(&req.source_device)
            }
        }
        #[cfg(not(windows))]
        {
            PathBuf::from(&req.source_device)
        }
    };

    let mut reader = File::open(&read_path).map_err(|e| {
        HavenError::Storage(format!(
            "Failed to open source device '{}': {e} (Administrator/root privileges may be required for raw disks)",
            req.source_device
        ))
    })?;

    let mut buf = vec![0u8; BLOCK_SIZE];
    let mut full_hasher = blake3::Hasher::new();
    let mut extents = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut allocated_bytes: u64 = 0;
    let mut stored_bytes: u64 = 0;
    let mut zero_blocks_skipped: u64 = 0;
    let mut chunks_written: u64 = 0;
    let mut chunks_reused: u64 = 0;

    loop {
        let mut filled = 0usize;
        while filled < buf.len() {
            let n = reader.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        let slice = &buf[..filled];
        total_bytes += filled as u64;
        full_hasher.update(slice);

        if req.skip_zero_blocks && is_all_zero(slice) {
            zero_blocks_skipped += 1;
            if let Some(ImageExtent::Zero { length }) = extents.last_mut() {
                *length += filled as u64;
            } else {
                extents.push(ImageExtent::Zero {
                    length: filled as u64,
                });
            }
            continue;
        }

        allocated_bytes += filled as u64;
        let hash = blake3::hash(slice).to_hex().to_string();
        let shard = &hash[..2];
        let chunk_dir = chunks_dir.join(shard);
        let chunk_path = chunk_dir.join(&hash);

        // R07: Cryptographically verify existing image chunk before reusing it; heal from source if corrupt!
        let existing_valid = if chunk_path.exists() {
            verify_existing_image_chunk(&chunk_path, master_key.as_ref(), &hash, slice.len())
        } else {
            false
        };

        if existing_valid {
            chunks_reused += 1;
        } else {
            fs::create_dir_all(&chunk_dir)?;
            let compressed = zstd::encode_all(slice, req.compression_level)
                .map_err(|e| HavenError::Storage(format!("Zstd compression failed: {e}")))?;
            let payload = if let Some(ref key) = master_key {
                key.encrypt(&compressed)?
            } else {
                compressed
            };
            write_file_atomic(&chunk_path, &payload)?;
            stored_bytes += payload.len() as u64;
            chunks_written += 1;
        }

        extents.push(ImageExtent::Chunk {
            hash,
            raw_len: filled as u64,
        });
    }

    let image_id = format!("img-{}", &Uuid::new_v4().to_string()[..12]);
    let blake3_digest = full_hasher.finalize().to_hex().to_string();
    let disk_layout = list_disks().unwrap_or_default();

    let manifest = DiskImageManifest {
        format_version: 1,
        image_id: image_id.clone(),
        created_at: Utc::now(),
        source_device: req.source_device.clone(),
        total_bytes,
        allocated_bytes,
        zero_blocks_skipped,
        blake3_digest: blake3_digest.clone(),
        encrypted,
        key_header,
        extents,
        disk_layout,
    };

    let manifest_path = images_dir.join(format!("{image_id}.manifest.json"));
    write_file_atomic(&manifest_path, &serde_json::to_vec_pretty(&manifest)?)?;

    Ok(DiskImageReport {
        image_id,
        source_device: req.source_device.clone(),
        destination_dir: req.destination_dir.clone(),
        total_bytes,
        allocated_bytes,
        stored_bytes,
        zero_blocks_skipped,
        chunks_written,
        chunks_reused,
        blake3_digest,
        encrypted,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Cryptographically verify an existing on-disk image chunk before reusing it (R07).
fn verify_existing_image_chunk(
    chunk_path: &Path,
    master_key: Option<&MasterKey>,
    expected_hash: &str,
    expected_raw_len: usize,
) -> bool {
    let Ok(payload) = fs::read(chunk_path) else {
        return false;
    };
    let compressed = match master_key {
        Some(key) => match key.decrypt(&payload) {
            Ok(d) => d,
            Err(_) => return false,
        },
        None => payload,
    };
    let Ok(raw) = zstd::decode_all(compressed.as_slice()) else {
        return false;
    };
    if raw.len() != expected_raw_len {
        return false;
    }
    blake3::hash(&raw).to_hex().as_str() == expected_hash
}

/// Block cloning a physical disk onto one of its own partitions, a partition onto its parent disk,
/// or two paths belonging to the same physical disk/partition (S04).
pub fn check_clone_source_target_distinct(
    source_device: &str,
    target_device: &str,
    disks: &[DiskInfo],
) -> Result<()> {
    let norm = |s: &str| s.trim().to_ascii_lowercase();
    let s_norm = norm(source_device);
    let t_norm = norm(target_device);
    if s_norm == t_norm {
        return Err(HavenError::InvalidConfig(
            "Source and target devices must be different".into(),
        ));
    }
    for d in disks {
        let d_id = norm(&d.id);
        let src_is_disk = d_id == s_norm;
        let dst_is_disk = d_id == t_norm;
        let src_is_part = d.partitions.iter().any(|p| norm(&p.id) == s_norm);
        let dst_is_part = d.partitions.iter().any(|p| norm(&p.id) == t_norm);
        if (src_is_disk && dst_is_part) || (src_is_part && dst_is_disk) {
            return Err(HavenError::InvalidConfig(format!(
                "Refusing to clone between disk '{}' and its own partition",
                d.id
            )));
        }
    }
    Ok(())
}

fn locate_image_chunk(repo: &Path, hash: &str) -> Result<PathBuf> {
    validate_chunk_hash(hash)?;
    let primary = repo.join(IMAGE_CHUNKS_DIR).join(&hash[..2]).join(hash);
    if primary.exists() {
        return Ok(primary);
    }
    // Read-only fallback for legacy v0.6.0 images stored under `chunks/`.
    let legacy = repo.join("chunks").join(&hash[..2]).join(hash);
    if legacy.exists() {
        return Ok(legacy);
    }
    Err(HavenError::IntegrityFailed(format!(
        "Missing image chunk '{hash}'"
    )))
}

fn verify_stream_digest(file: &mut File, expected_len: u64, expected_digest: &str) -> Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut buf = vec![0u8; BLOCK_SIZE];
    let mut hasher = blake3::Hasher::new();
    let mut remaining = expected_len;
    while remaining > 0 {
        let want = (remaining as usize).min(BLOCK_SIZE);
        let mut got = 0usize;
        while got < want {
            let n = file.read(&mut buf[got..want])?;
            if n == 0 {
                break;
            }
            got += n;
        }
        if got == 0 {
            return Err(HavenError::IntegrityFailed(format!(
                "Read-back verification hit EOF early ({remaining} byte(s) short)"
            )));
        }
        hasher.update(&buf[..got]);
        remaining -= got as u64;
    }
    let actual = hasher.finalize().to_hex().to_string();
    if actual != expected_digest {
        return Err(HavenError::IntegrityFailed(format!(
            "Read-back verification failed: expected digest {expected_digest}, got {actual}"
        )));
    }
    Ok(actual)
}

fn matched_target_size_bytes(target_device: &str, disks: &[DiskInfo]) -> Option<u64> {
    let target_norm = target_device.trim().to_ascii_lowercase();
    for d in disks {
        if d.id.to_ascii_lowercase() == target_norm {
            return Some(d.size_bytes);
        }
        for p in &d.partitions {
            if p.id.to_ascii_lowercase() == target_norm {
                return Some(p.size_bytes);
            }
        }
    }
    None
}

/// Restore a previously created Haven bare-metal disk image to a target device or file.
/// Fully verifies ALL extents, chunk hashes, lengths, and overall digest BEFORE opening or
/// modifying the target, uses atomic temp-file replacement for regular files, and performs a
/// full read-back digest verification afterwards (H03, H23, H24).
pub fn restore_disk_image(req: &DiskImageRestoreRequest) -> Result<DiskCloneReport> {
    let started = Instant::now();
    validate_safe_id(&req.image_id, "image_id")?;

    let inventory_res = list_disks();
    let inventory_ref = inventory_res.as_deref().map_err(|e| HavenError::Storage(e.to_string()));
    enforce_target_safety_with_inventory(&req.target_device, &req.confirm_target_serial, inventory_ref)?;

    let repo = PathBuf::from(&req.repository_dir);
    let manifest_path = repo.join("images").join(format!("{}.manifest.json", req.image_id));
    let manifest: DiskImageManifest = serde_json::from_slice(&fs::read(&manifest_path)?)?;
    if manifest.format_version != 1 {
        return Err(HavenError::InvalidConfig(format!(
            "Unsupported image manifest format_version {}",
            manifest.format_version
        )));
    }

    // Cross-check image_repo.json header consistency when present.
    let header_path = repo.join(IMAGE_REPO_HEADER);
    if header_path.exists() {
        let hdr: ImageRepoHeader = serde_json::from_slice(&fs::read(&header_path)?)?;
        if hdr.encrypted != manifest.encrypted {
            return Err(HavenError::IntegrityFailed(
                "Image manifest encryption flag does not match image_repo.json".into(),
            ));
        }
    }

    if let Ok(ref disks) = inventory_res {
        if let Some(target_cap) = matched_target_size_bytes(&req.target_device, disks) {
            if target_cap > 0 && target_cap < manifest.total_bytes {
                return Err(HavenError::InvalidConfig(format!(
                    "Target device '{}' is too small ({target_cap} bytes < {} bytes required)",
                    req.target_device, manifest.total_bytes
                )));
            }
        }
    }

    let master_key = if manifest.encrypted {
        let hdr = if let Some(ref h) = manifest.key_header {
            h.clone()
        } else if header_path.exists() {
            let repo_hdr: ImageRepoHeader = serde_json::from_slice(&fs::read(&header_path)?)?;
            repo_hdr.key_header.ok_or_else(|| {
                HavenError::Crypto("Image manifest and repo header missing encryption key header".into())
            })?
        } else {
            return Err(HavenError::Crypto(
                "Image manifest missing encryption key header".into(),
            ));
        };
        Some(MasterKey::unlock_repo_header(&req.passphrase, &hdr)?)
    } else {
        None
    };

    // Phase 1: strictly read-only pre-flight verification of EVERY extent BEFORE opening target.
    let zero_buf = vec![0u8; BLOCK_SIZE];
    let mut precheck_hasher = blake3::Hasher::new();
    let mut precheck_bytes = 0u64;
    for extent in &manifest.extents {
        match extent {
            ImageExtent::Zero { mut length } => {
                while length > 0 {
                    let take = (length as usize).min(BLOCK_SIZE);
                    precheck_hasher.update(&zero_buf[..take]);
                    precheck_bytes = precheck_bytes.saturating_add(take as u64);
                    length -= take as u64;
                }
            }
            ImageExtent::Chunk { hash, raw_len } => {
                let chunk_path = locate_image_chunk(&repo, hash)?;
                let payload = fs::read(&chunk_path)?;
                let compressed = if let Some(ref key) = master_key {
                    key.decrypt(&payload)?
                } else {
                    payload
                };
                let raw = zstd::decode_all(compressed.as_slice())
                    .map_err(|e| HavenError::IntegrityFailed(format!("Zstd decompression failed for chunk '{hash}': {e}")))?;
                if raw.len() as u64 != *raw_len {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Chunk '{hash}' length mismatch (expected {raw_len}, got {})",
                        raw.len()
                    )));
                }
                let actual_hash = blake3::hash(&raw).to_hex().to_string();
                if actual_hash != *hash {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Chunk hash mismatch (expected {hash}, got {actual_hash})"
                    )));
                }
                precheck_hasher.update(&raw);
                precheck_bytes = precheck_bytes.saturating_add(raw.len() as u64);
            }
        }
    }
    if precheck_bytes != manifest.total_bytes {
        return Err(HavenError::IntegrityFailed(format!(
            "Image total size mismatch (expected {}, got {precheck_bytes})",
            manifest.total_bytes
        )));
    }
    let precheck_digest = precheck_hasher.finalize().to_hex().to_string();
    if precheck_digest != manifest.blake3_digest {
        return Err(HavenError::IntegrityFailed(format!(
            "Pre-flight image digest mismatch (expected {}, got {precheck_digest})",
            manifest.blake3_digest
        )));
    }

    // Phase 2: write verified contents without prematurely truncating target files.
    let target_is_device = is_device_path(&req.target_device);
    let target_path = PathBuf::from(&req.target_device);
    let temp_path = if target_is_device {
        None
    } else {
        if let Some(parent) = target_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let fname = target_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "restored.img".into());
        Some(target_path.with_file_name(format!(".{fname}.{}.haven-tmp", Uuid::new_v4().simple())))
    };

    let write_path = temp_path.as_deref().unwrap_or(&target_path);
    let mut out = if target_is_device {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(write_path)
    } else {
        OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(write_path)
    }
    .map_err(|e| {
        HavenError::Storage(format!(
            "Failed to open restore target '{}': {e}",
            req.target_device
        ))
    })?;

    let mut bytes_copied = 0u64;
    let mut zero_blocks_written = 0u64;

    let write_and_verify: Result<String> = (|| {
        for extent in &manifest.extents {
            match extent {
                ImageExtent::Zero { mut length } => {
                    while length > 0 {
                        let take = (length as usize).min(BLOCK_SIZE);
                        out.write_all(&zero_buf[..take])?;
                        bytes_copied += take as u64;
                        length -= take as u64;
                        zero_blocks_written += 1;
                    }
                }
                ImageExtent::Chunk { hash, .. } => {
                    let chunk_path = locate_image_chunk(&repo, hash)?;
                    let payload = fs::read(&chunk_path)?;
                    let compressed = if let Some(ref key) = master_key {
                        key.decrypt(&payload)?
                    } else {
                        payload
                    };
                    let raw = zstd::decode_all(compressed.as_slice())
                        .map_err(|e| HavenError::Storage(format!("Zstd decompression failed: {e}")))?;
                    out.write_all(&raw)?;
                    bytes_copied += raw.len() as u64;
                }
            }
        }
        out.flush()?;
        out.sync_all()?;
        verify_stream_digest(&mut out, bytes_copied, &manifest.blake3_digest)
    })();

    let computed = match write_and_verify {
        Ok(d) => d,
        Err(e) => {
            drop(out);
            if let Some(ref tmp) = temp_path {
                let _ = fs::remove_file(tmp);
            }
            return Err(e);
        }
    };
    drop(out);

    if let Some(ref tmp) = temp_path {
        if let Err(e) = atomic_replace(tmp, &target_path) {
            let _ = fs::remove_file(tmp);
            return Err(e);
        }
    }

    Ok(DiskCloneReport {
        source_device: manifest.source_device,
        target_device: req.target_device.clone(),
        bytes_copied,
        zero_blocks_skipped: 0,
        zero_blocks_written,
        verified: true,
        blake3_hash: computed,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Fail-closed target safety validator accepting an explicit inventory snapshot for deterministic testing (H23).
pub fn enforce_target_safety_with_inventory(
    target_device: &str,
    confirm_serial: &str,
    inventory: Result<&[DiskInfo]>,
) -> Result<()> {
    let target_trimmed = target_device.trim();
    if target_trimmed.is_empty() {
        return Err(HavenError::InvalidConfig("Target device path is empty".into()));
    }
    let target_norm = target_trimmed.to_ascii_lowercase();
    let target_canon = fs::canonicalize(target_trimmed)
        .ok()
        .map(|p| p.to_string_lossy().to_ascii_lowercase());
    let looks_like_device = is_device_path(target_trimmed)
        || target_canon.as_deref().is_some_and(is_device_path);

    let disks = match inventory {
        Ok(d) => d,
        Err(e) => {
            if looks_like_device {
                return Err(HavenError::InvalidConfig(format!(
                    "Refusing to write to device '{target_trimmed}': disk inventory unavailable ({e})"
                )));
            }
            return Ok(());
        }
    };

    let matches_path = |candidate: &str| -> bool {
        let c_norm = candidate.trim().to_ascii_lowercase();
        if c_norm == target_norm {
            return true;
        }
        if let Some(ref tc) = target_canon {
            if let Ok(cc) = fs::canonicalize(candidate.trim()) {
                if cc.to_string_lossy().to_ascii_lowercase() == *tc {
                    return true;
                }
            }
        }
        false
    };

    for d in disks {
        let matches_disk = matches_path(&d.id) || d.partitions.iter().any(|p| matches_path(&p.id));
        if matches_disk {
            let has_os_partition = d.partitions.iter().any(|p| {
                p.is_boot
                    || matches!(
                        p.mount_point.as_deref(),
                        Some("/") | Some("/boot") | Some("/boot/efi")
                    )
            });
            if d.is_system_disk || has_os_partition {
                return Err(HavenError::InvalidConfig(format!(
                    "Refusing to overwrite running OS/system disk '{}' ({})",
                    d.id, d.model
                )));
            }
            let expected_serial = d.serial.trim().to_ascii_lowercase();
            let expected_id = d.id.trim().to_ascii_lowercase();
            let provided = confirm_serial.trim().to_ascii_lowercase();
            if provided.is_empty() || (provided != expected_serial && provided != expected_id) {
                return Err(HavenError::InvalidConfig(format!(
                    "Safety check failed: confirm target serial '{}' (or '{}') before writing to '{}'",
                    d.serial, d.id, d.model
                )));
            }
            return Ok(());
        }
    }

    if looks_like_device {
        return Err(HavenError::InvalidConfig(format!(
            "Refusing to write to unrecognized device '{target_trimmed}': not found in verified disk inventory"
        )));
    }
    Ok(())
}

/// Clone a source disk/partition/image directly to a target device/image with safety locks,
/// full zero-block writing, exact regular-file truncation, and read-back BLAKE3 verification (H23, H25).
pub fn clone_disk(req: &DiskCloneRequest) -> Result<DiskCloneReport> {
    let started = Instant::now();
    if req.source_device.trim().eq_ignore_ascii_case(req.target_device.trim()) {
        return Err(HavenError::InvalidConfig(
            "Source and target devices must be different".into(),
        ));
    }

    let src_canon = fs::canonicalize(&req.source_device).ok();
    let dst_canon = fs::canonicalize(&req.target_device).ok();
    if let (Some(ref sc), Some(ref dc)) = (src_canon, dst_canon) {
        if sc == dc {
            return Err(HavenError::InvalidConfig(
                "Source and target resolve to the same physical path".into(),
            ));
        }
    }

    let inventory_res = list_disks();
    let inventory_ref = inventory_res.as_deref().map_err(|e| HavenError::Storage(e.to_string()));
    enforce_target_safety_with_inventory(&req.target_device, &req.confirm_target_serial, inventory_ref)?;
    if let Ok(ref disks) = inventory_res {
        check_clone_source_target_distinct(&req.source_device, &req.target_device, disks)?;
    }

    let mut src = File::open(&req.source_device).map_err(|e| {
        HavenError::Storage(format!(
            "Failed to open source '{}': {e} (Administrator/root privileges may be required)",
            req.source_device
        ))
    })?;
    let src_len = src
        .metadata()
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .or_else(|| {
            inventory_res
                .as_ref()
                .ok()
                .and_then(|disks| matched_target_size_bytes(&req.source_device, disks))
        });
    if let (Some(need), Ok(ref disks)) = (src_len, &inventory_res) {
        if let Some(cap) = matched_target_size_bytes(&req.target_device, disks) {
            if cap > 0 && cap < need {
                return Err(HavenError::InvalidConfig(format!(
                    "Target device '{}' is too small ({cap} bytes < {need} bytes required)",
                    req.target_device
                )));
            }
        }
    }

    let target_is_device = is_device_path(&req.target_device);
    let mut dst = if target_is_device {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&req.target_device)
    } else {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&req.target_device)
    }
    .map_err(|e| {
        HavenError::Storage(format!(
            "Failed to open target '{}': {e} (Administrator/root privileges may be required)",
            req.target_device
        ))
    })?;

    let mut buf = vec![0u8; BLOCK_SIZE];
    let mut src_hasher = blake3::Hasher::new();
    let mut bytes_copied = 0u64;
    let mut zero_blocks_written = 0u64;

    loop {
        let mut filled = 0usize;
        while filled < buf.len() {
            let n = src.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        let slice = &buf[..filled];
        src_hasher.update(slice);

        if is_all_zero(slice) {
            zero_blocks_written += 1;
        }
        // Always write every block including all-zero blocks so stale target data is cleared (H25).
        dst.write_all(slice)?;
        bytes_copied += filled as u64;
    }

    if !target_is_device {
        dst.set_len(bytes_copied)?;
    }
    dst.flush()?;
    dst.sync_all()?;

    let src_digest = src_hasher.finalize().to_hex().to_string();
    let mut verified = false;

    if req.verify_after_clone {
        verify_stream_digest(&mut dst, bytes_copied, &src_digest)?;
        if !target_is_device {
            let actual_len = dst.metadata()?.len();
            if actual_len != bytes_copied {
                return Err(HavenError::IntegrityFailed(format!(
                    "Target file length mismatch after clone (expected {bytes_copied}, got {actual_len})"
                )));
            }
        }
        verified = true;
    }

    Ok(DiskCloneReport {
        source_device: req.source_device.clone(),
        target_device: req.target_device.clone(),
        bytes_copied,
        zero_blocks_skipped: 0,
        zero_blocks_written,
        verified,
        blake3_hash: src_digest,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Generate an offline Haven Rescue Kit, WinPE ADK builder script, or non-bootable Linux data ISO (H26, H31).
pub fn build_rescue_media(
    req: &RescueMediaRequest,
    jobs_reference_json: Option<&str>,
) -> Result<RescueMediaReport> {
    let out_root = PathBuf::from(&req.output_dir);
    let kit_dir = out_root.join("Haven-Rescue");
    fs::create_dir_all(&kit_dir)?;

    let mut files_created = Vec::new();
    let mut cli_embedded = false;

    // 1. Copy the companion `haven` CLI binary if present next to the current executable.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cli_name = if cfg!(windows) { "haven.exe" } else { "haven" };
            let candidate = dir.join(cli_name);
            if candidate.exists() {
                let dest = kit_dir.join(cli_name);
                if fs::copy(&candidate, &dest).is_ok() {
                    files_created.push(dest.display().to_string());
                    cli_embedded = true;
                }
            }
        }
    }

    // 2. Write offline bare-metal recovery README with honest bootability notice.
    let readme_path = kit_dir.join("README-RESCUE.txt");
    let readme = format!(
        "Haven v{} — Offline Bare-Metal Rescue Kit\n\
         =================================================\n\n\
         IMPORTANT: This kit is an offline recovery file package (NOT a live OS boot image).\n\
         Use it from an existing Windows Recovery/WinPE USB or Linux Live USB, OR compile a\n\
         bootable WinPE ISO with Microsoft Windows ADK using build-winpe-iso.ps1.\n\n\
         1. Windows Recovery / WinPE:\n\
            - Open an Administrator PowerShell in this folder and run:\n\
                .\\haven-recover.ps1\n\
            - To build a bootable WinPE ISO (requires Microsoft Windows ADK + WinPE Add-on):\n\
                .\\build-winpe-iso.ps1\n\n\
         2. Linux Live USB (Alpine / Ubuntu / Fedora / SystemRescue):\n\
            - Run as root:\n\
                sudo ./haven-recover.sh\n\
            - To package a NON-BOOTABLE offline data ISO (requires xorriso or mkisofs):\n\
                ./build-linux-rescue-iso.sh\n\n\
         3. Direct CLI commands (pass encryption passphrase via HAVEN_PASSPHRASE env var):\n\
            haven disks\n\
            HAVEN_PASSPHRASE=... haven restore-image <repo_dir> <image_id> <target_device> --confirm-serial <serial>\n",
        crate::APP_VERSION
    );
    fs::write(&readme_path, readme)?;
    files_created.push(readme_path.display().to_string());

    // 3. Interactive Windows / WinPE recovery helper script (masked passphrase via HAVEN_PASSPHRASE, H31).
    let ps_recover = kit_dir.join("haven-recover.ps1");
    fs::write(
        &ps_recover,
        r#"# Haven Offline Bare-Metal Recovery Wizard (WinPE / Windows)
$ErrorActionPreference = 'Stop'
Write-Host "=== Haven Offline Rescue Environment ===" -ForegroundColor Cyan
$haven = Join-Path $PSScriptRoot "haven.exe"
if (-not (Test-Path $haven)) {
  Write-Error "haven.exe not found in $PSScriptRoot. Copy haven.exe into this folder first."
  exit 1
}
Write-Host "`nDetected disks:" -ForegroundColor Yellow
& $haven disks
if ($LASTEXITCODE -ne 0) { throw "haven disks failed with exit code $LASTEXITCODE" }
$repo = Read-Host "`nPath to Haven Image Repository folder (e.g. E:\HavenImages)"
$img  = Read-Host "Image ID (see images\*.manifest.json, e.g. img-a1b2c3d4e5f6)"
$dst  = Read-Host "Target Device or File (e.g. \\.\PhysicalDrive1)"
$ser  = Read-Host "Confirm Target Disk Serial Number"
$sec  = Read-Host "Encryption Passphrase (leave empty if unencrypted)" -AsSecureString
$bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)
try {
  $env:HAVEN_PASSPHRASE = [Runtime.InteropServices.Marshal]::PtrToStringAuto($bstr)
  & $haven restore-image $repo $img $dst --confirm-serial $ser
  if ($LASTEXITCODE -ne 0) { throw "haven restore-image failed with exit code $LASTEXITCODE" }
} finally {
  Remove-Item Env:HAVEN_PASSPHRASE -ErrorAction SilentlyContinue
  if ($bstr -ne [IntPtr]::Zero) { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
}
"#,
    )?;
    files_created.push(ps_recover.display().to_string());

    // 4. Interactive Linux Live USB recovery helper script (masked input via stty -echo & HAVEN_PASSPHRASE, H31).
    let sh_recover = kit_dir.join("haven-recover.sh");
    fs::write(
        &sh_recover,
        r#"#!/usr/bin/env sh
set -eu
echo "=== Haven Offline Rescue Environment ==="
DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
HAVEN="$DIR/haven"
if [ ! -x "$HAVEN" ]; then
  echo "Error: $HAVEN not found or not executable." >&2
  exit 1
fi
echo ""
echo "Detected disks:"
"$HAVEN" disks
printf "\nPath to Haven Image Repository folder: "
read -r REPO
printf "Image ID (see images/*.manifest.json): "
read -r IMG
printf "Target Device (e.g. /dev/sdb): "
read -r DST
printf "Confirm Target Disk Serial: "
read -r SER
PASS=""
if [ -t 0 ]; then
  trap 'stty echo 2>/dev/null || true' EXIT INT TERM
  printf "Encryption Passphrase (empty if unencrypted): "
  stty -echo
  read -r PASS
  stty echo
  trap - EXIT INT TERM
  echo ""
else
  printf "Encryption Passphrase (empty if unencrypted): "
  read -r PASS
fi
HAVEN_PASSPHRASE="$PASS" "$HAVEN" restore-image "$REPO" "$IMG" "$DST" --confirm-serial "$SER"
unset PASS
"#,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&sh_recover, fs::Permissions::from_mode(0o755));
    }
    files_created.push(sh_recover.display().to_string());

    // 5. WinPE ISO builder script with strict $ErrorActionPreference + $LASTEXITCODE checks (H26).
    let winpe_adk_dir = Path::new(
        r"C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Windows Preinstallation Environment",
    );
    let winpe_adk_detected = winpe_adk_dir.exists();
    let winpe_builder = kit_dir.join("build-winpe-iso.ps1");
    fs::write(
        &winpe_builder,
        r#"# Builds a bootable Haven WinPE ISO using the Microsoft Windows ADK + WinPE Add-on
param([string]$OutIso = "$PSScriptRoot\Haven-WinPE-Rescue.iso")
$ErrorActionPreference = 'Stop'
$adk = "C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Windows Preinstallation Environment"
if (-not (Test-Path $adk)) {
  Write-Error "Windows ADK + WinPE Add-on not found. Download it from https://learn.microsoft.com/windows-hardware/get-started/adk-install"
  exit 1
}
$work = Join-Path $env:TEMP "HavenWinPE"
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
cmd /c "`"$adk\copype.cmd`" amd64 `"$work`""
if ($LASTEXITCODE -ne 0) { throw "copype.cmd failed with exit code $LASTEXITCODE" }
$mount = Join-Path $work "mount"
$mounted = $false
try {
  dism /Mount-Image /ImageFile:"$work\media\sources\boot.wim" /index:1 /MountDir:"$mount"
  if ($LASTEXITCODE -ne 0) { throw "dism /Mount-Image failed with exit code $LASTEXITCODE" }
  $mounted = $true
  New-Item -ItemType Directory -Force -Path "$mount\Haven" | Out-Null
  Copy-Item "$PSScriptRoot\*" "$mount\Haven\" -Force
  dism /Unmount-Image /MountDir:"$mount" /Commit
  if ($LASTEXITCODE -ne 0) { throw "dism /Unmount-Image /Commit failed with exit code $LASTEXITCODE" }
  $mounted = $false
} finally {
  if ($mounted) {
    dism /Unmount-Image /MountDir:"$mount" /Discard | Out-Null
  }
}
cmd /c "`"$adk\MakeWinPEMedia.cmd`" /ISO `"$work`" `"$OutIso`""
if ($LASTEXITCODE -ne 0) { throw "MakeWinPEMedia.cmd failed with exit code $LASTEXITCODE" }
Write-Host "Created bootable WinPE ISO: $OutIso" -ForegroundColor Green
"#,
    )?;
    files_created.push(winpe_builder.display().to_string());

    // 6. Linux non-bootable offline data ISO builder script.
    let iso_tool = find_iso_tool();
    let linux_builder = kit_dir.join("build-linux-rescue-iso.sh");
    fs::write(
        &linux_builder,
        r#"#!/usr/bin/env sh
set -eu
DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
OUT="${1:-$DIR/../Haven-Rescue-Data.iso}"
if command -v xorriso >/dev/null 2>&1; then
  xorriso -as mkisofs -o "$OUT" -V "HAVEN_RESCUE" -R -J "$DIR"
elif command -v mkisofs >/dev/null 2>&1; then
  mkisofs -o "$OUT" -V "HAVEN_RESCUE" -R -J "$DIR"
else
  echo "Install xorriso or mkisofs to build a non-bootable offline data ISO." >&2
  exit 1
fi
echo "Created non-bootable offline data ISO: $OUT (mount inside a Linux Live USB to run haven-recover.sh)"
"#,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&linux_builder, fs::Permissions::from_mode(0o755));
    }
    files_created.push(linux_builder.display().to_string());

    // 7. Optional non-secret job reference file for disaster recovery orientation.
    if req.include_current_config {
        if let Some(json) = jobs_reference_json {
            let ref_path = kit_dir.join("haven-jobs-reference.json");
            fs::write(&ref_path, json)?;
            files_created.push(ref_path.display().to_string());
        }
    }

    // 8. If `linux_iso` was requested and an ISO generator is installed, build a non-bootable data ISO now.
    let mut final_output = kit_dir.display().to_string();
    let mut notes = if winpe_adk_detected {
        "Offline recovery kit created. Windows ADK WinPE detected — run build-winpe-iso.ps1 to compile a bootable WinPE ISO.".to_string()
    } else {
        "Offline recovery file package created (non-bootable). Copy this folder onto a Live USB or run build-winpe-iso.ps1 with Windows ADK.".to_string()
    };

    if req.mode == "linux_iso" {
        if let Some(ref tool) = iso_tool {
            let iso_path = out_root.join("Haven-Rescue-Data.iso");
            let mut cmd = Command::new(tool);
            if tool == "xorriso" {
                cmd.args(["-as", "mkisofs"]);
            }
            cmd.args([
                "-o",
                &iso_path.to_string_lossy(),
                "-V",
                "HAVEN_RESCUE",
                "-R",
                "-J",
                &kit_dir.to_string_lossy(),
            ]);
            let st = cmd
                .status()
                .map_err(|e| HavenError::Storage(format!("Failed to execute {tool}: {e}")))?;
            if !st.success() {
                return Err(HavenError::Storage(format!(
                    "{tool} failed with status {st}"
                )));
            }
            final_output = iso_path.display().to_string();
            files_created.push(final_output.clone());
            notes = format!(
                "Non-bootable offline data ISO built using {tool}. Mount this ISO inside a Linux Live USB to run haven-recover.sh."
            );
        }
    }

    if !cli_embedded {
        notes.push_str(
            " WARNING: haven CLI binary was not found next to the executable; copy haven/haven.exe into Haven-Rescue/ before offline recovery.",
        );
    }

    Ok(RescueMediaReport {
        output_path: final_output,
        mode: req.mode.clone(),
        files_created,
        cli_embedded,
        winpe_adk_detected,
        iso_tool_detected: iso_tool,
        notes,
    })
}

fn find_iso_tool() -> Option<String> {
    for candidate in ["xorriso", "mkisofs", "genisoimage"] {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return Some(candidate.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn disk_image_sparse_dedup_encrypt_and_restore_roundtrip() {
        let dir = tempdir().unwrap();
        let src_img = dir.path().join("synthetic-disk.img");
        let repo_dir = dir.path().join("repo");
        let restored_img = dir.path().join("restored-disk.img");

        // 4 MiB all-zero block + 2 MiB structured data block = 6 MiB synthetic volume
        let mut data = vec![0u8; BLOCK_SIZE];
        let mut tail = vec![0u8; 2 * 1024 * 1024];
        for (i, b) in tail.iter_mut().enumerate() {
            *b = ((i * 31 + 7) % 251) as u8;
        }
        data.extend_from_slice(&tail);
        fs::write(&src_img, &data).unwrap();

        let req = DiskImageRequest {
            source_device: src_img.to_string_lossy().to_string(),
            destination_dir: repo_dir.to_string_lossy().to_string(),
            passphrase: "correct-horse-battery-staple".into(),
            compression_level: 3,
            skip_zero_blocks: true,
            use_vss: false,
        };

        let report1 = create_disk_image(&req).unwrap();
        assert_eq!(report1.total_bytes, data.len() as u64);
        assert_eq!(report1.zero_blocks_skipped, 1);
        assert_eq!(report1.chunks_written, 1);
        assert_eq!(report1.chunks_reused, 0);
        assert!(report1.encrypted);

        // Second run must deduplicate 100% of allocated blocks
        let report2 = create_disk_image(&req).unwrap();
        assert_eq!(report2.chunks_written, 0);
        assert_eq!(report2.chunks_reused, 1);
        assert_eq!(report1.blake3_digest, report2.blake3_digest);

        // Restore image and verify bit-exact match
        let restore_report = restore_disk_image(&DiskImageRestoreRequest {
            repository_dir: repo_dir.to_string_lossy().to_string(),
            image_id: report1.image_id,
            target_device: restored_img.to_string_lossy().to_string(),
            passphrase: "correct-horse-battery-staple".into(),
            confirm_target_serial: String::new(),
        })
        .unwrap();
        assert!(restore_report.verified);
        assert_eq!(fs::read(&restored_img).unwrap(), data);
    }

    #[test]
    fn disk_clone_verifies_and_rejects_same_device() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src.img");
        let dst = dir.path().join("dst.img");
        let payload: Vec<u8> = (0..(512 * 1024)).map(|i| (i % 199) as u8).collect();
        fs::write(&src, &payload).unwrap();

        // Reject cloning onto self
        let err = clone_disk(&DiskCloneRequest {
            source_device: src.to_string_lossy().to_string(),
            target_device: src.to_string_lossy().to_string(),
            confirm_target_serial: String::new(),
            verify_after_clone: true,
            skip_zero_blocks: true,
        });
        assert!(err.is_err());

        // Clone & verify
        let rep = clone_disk(&DiskCloneRequest {
            source_device: src.to_string_lossy().to_string(),
            target_device: dst.to_string_lossy().to_string(),
            confirm_target_serial: String::new(),
            verify_after_clone: true,
            skip_zero_blocks: true,
        })
        .unwrap();
        assert!(rep.verified);
        assert_eq!(rep.bytes_copied, payload.len() as u64);
        assert_eq!(fs::read(&dst).unwrap(), payload);
    }

    #[test]
    fn rescue_media_builder_creates_complete_kit() {
        let dir = tempdir().unwrap();
        let rep = build_rescue_media(
            &RescueMediaRequest {
                output_dir: dir.path().to_string_lossy().to_string(),
                mode: "usb_kit".into(),
                include_current_config: true,
            },
            Some(r#"[{"name":"Docs"}]"#),
        )
        .unwrap();

        let kit = dir.path().join("Haven-Rescue");
        assert!(kit.join("README-RESCUE.txt").exists());
        assert!(kit.join("haven-recover.ps1").exists());
        assert!(kit.join("haven-recover.sh").exists());
        assert!(kit.join("build-winpe-iso.ps1").exists());
        assert!(kit.join("build-linux-rescue-iso.sh").exists());
        assert!(kit.join("haven-jobs-reference.json").exists());
        assert!(rep.files_created.len() >= 6);
    }
}
