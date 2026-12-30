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
    DiskImageRestoreRequest, DiskInfo, DiskInventory, PartitionInfo, RescueMediaReport,
    RescueMediaRequest,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use uuid::Uuid;

const BLOCK_SIZE: usize = 4 * 1024 * 1024; // 4 MiB aligned streaming blocks

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ImageExtent {
    Zero { length: u64 },
    Chunk { hash: String, raw_len: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskImageManifest {
    format_version: u32,
    image_id: String,
    created_at: DateTime<Utc>,
    source_device: String,
    total_bytes: u64,
    allocated_bytes: u64,
    zero_blocks_skipped: u64,
    blake3_digest: String,
    encrypted: bool,
    key_header: Option<RepoKeyHeader>,
    extents: Vec<ImageExtent>,
    disk_layout: Vec<DiskInfo>,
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
    let output = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,PATH,TYPE,MODEL,SERIAL,SIZE,TRAN,PTTYPE,RM,MOUNTPOINT,FSTYPE,LABEL,PARTN,START,FSUSED",
        ])
        .output();

    let Ok(out) = output else {
        return Ok(Vec::new());
    };
    if !out.status.success() {
        return Ok(Vec::new());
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

    let parsed: LsblkRoot = match serde_json::from_slice(&out.stdout) {
        Ok(p) => p,
        Err(_) => return Ok(Vec::new()),
    };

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

/// Create a sparse-aware, deduplicated, optionally encrypted bare-metal disk/partition image.
pub fn create_disk_image(req: &DiskImageRequest) -> Result<DiskImageReport> {
    let started = Instant::now();
    let dest = PathBuf::from(&req.destination_dir);
    let chunks_dir = dest.join("chunks");
    let images_dir = dest.join("images");
    fs::create_dir_all(&chunks_dir)?;
    fs::create_dir_all(&images_dir)?;

    let encrypted = !req.passphrase.trim().is_empty();
    let (master_key, key_header): (Option<MasterKey>, Option<RepoKeyHeader>) = if encrypted {
        let (hdr, key) = MasterKey::create_repo_header(&req.passphrase, CipherSuite::Aes256Gcm)?;
        (Some(key), Some(hdr))
    } else {
        (None, None)
    };

    // On Windows, if `use_vss` is enabled and source looks like a drive letter (e.g. `\\.\C:` or `C:`),
    // capture a live VSS shadow copy so mounted OS volumes can be imaged cleanly.
    #[cfg(windows)]
    let _vss_guard: Option<crate::vss::VssSnapshot>;
    let read_path: PathBuf = {
        #[cfg(windows)]
        {
            let trimmed = req.source_device.trim().trim_start_matches(r"\\.\");
            if req.use_vss
                && trimmed.len() >= 2
                && trimmed.as_bytes()[1] == b':'
                && trimmed.as_bytes()[0].is_ascii_alphabetic()
            {
                let drive_root = format!("{}:\\", trimmed.chars().next().unwrap().to_ascii_uppercase());
                match crate::vss::VssSnapshot::create(&drive_root) {
                    Ok(snap) => {
                        let shadow = snap.shadow_root().to_path_buf();
                        _vss_guard = Some(snap);
                        shadow
                    }
                    Err(_) => {
                        _vss_guard = None;
                        PathBuf::from(&req.source_device)
                    }
                }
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

        if chunk_path.exists() {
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
            fs::write(&chunk_path, &payload)?;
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
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;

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

/// Restore a previously created Haven bare-metal disk image to a target device or file.
pub fn restore_disk_image(req: &DiskImageRestoreRequest) -> Result<DiskCloneReport> {
    let started = Instant::now();
    enforce_target_safety(&req.target_device, &req.confirm_target_serial)?;

    let repo = PathBuf::from(&req.repository_dir);
    let manifest_path = repo.join("images").join(format!("{}.manifest.json", req.image_id));
    let manifest: DiskImageManifest = serde_json::from_slice(&fs::read(&manifest_path)?)?;

    let master_key = if manifest.encrypted {
        let hdr = manifest
            .key_header
            .as_ref()
            .ok_or_else(|| HavenError::Crypto("Image manifest missing encryption key header".into()))?;
        Some(MasterKey::unlock_repo_header(&req.passphrase, hdr)?)
    } else {
        None
    };

    let mut out = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&req.target_device)
        .map_err(|e| {
            HavenError::Storage(format!(
                "Failed to open restore target '{}': {e}",
                req.target_device
            ))
        })?;

    let zero_buf = vec![0u8; BLOCK_SIZE];
    let mut hasher = blake3::Hasher::new();
    let mut bytes_copied = 0u64;
    let mut zero_blocks_skipped = 0u64;

    for extent in &manifest.extents {
        match extent {
            ImageExtent::Zero { mut length } => {
                while length > 0 {
                    let take = (length as usize).min(BLOCK_SIZE);
                    out.write_all(&zero_buf[..take])?;
                    hasher.update(&zero_buf[..take]);
                    bytes_copied += take as u64;
                    length -= take as u64;
                    zero_blocks_skipped += 1;
                }
            }
            ImageExtent::Chunk { hash, .. } => {
                let chunk_path = repo.join("chunks").join(&hash[..2]).join(hash);
                let payload = fs::read(&chunk_path)?;
                let compressed = if let Some(ref key) = master_key {
                    key.decrypt(&payload)?
                } else {
                    payload
                };
                let raw = zstd::decode_all(compressed.as_slice())
                    .map_err(|e| HavenError::Storage(format!("Zstd decompression failed: {e}")))?;
                out.write_all(&raw)?;
                hasher.update(&raw);
                bytes_copied += raw.len() as u64;
            }
        }
    }

    out.flush()?;
    out.sync_all()?;

    let computed = hasher.finalize().to_hex().to_string();
    let verified = computed == manifest.blake3_digest;
    if !verified {
        return Err(HavenError::IntegrityFailed(format!(
            "Restored image digest mismatch (expected {}, got {computed})",
            manifest.blake3_digest
        )));
    }

    Ok(DiskCloneReport {
        source_device: manifest.source_device,
        target_device: req.target_device.clone(),
        bytes_copied,
        zero_blocks_skipped,
        verified,
        blake3_hash: computed,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

fn enforce_target_safety(target_device: &str, confirm_serial: &str) -> Result<()> {
    let target_norm = target_device.trim().to_ascii_lowercase();
    if target_norm.is_empty() {
        return Err(HavenError::InvalidConfig("Target device path is empty".into()));
    }
    if let Ok(disks) = list_disks() {
        for d in disks {
            let matches_disk = d.id.to_ascii_lowercase() == target_norm
                || d.partitions
                    .iter()
                    .any(|p| p.id.to_ascii_lowercase() == target_norm);
            if matches_disk {
                if d.is_system_disk {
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
            }
        }
    }
    Ok(())
}

/// Clone a source disk/partition/image directly to a target device/image with safety locks & optional BLAKE3 verification.
pub fn clone_disk(req: &DiskCloneRequest) -> Result<DiskCloneReport> {
    let started = Instant::now();
    if req.source_device.trim().eq_ignore_ascii_case(req.target_device.trim()) {
        return Err(HavenError::InvalidConfig(
            "Source and target devices must be different".into(),
        ));
    }
    enforce_target_safety(&req.target_device, &req.confirm_target_serial)?;

    let mut src = File::open(&req.source_device).map_err(|e| {
        HavenError::Storage(format!(
            "Failed to open source '{}': {e} (Administrator/root privileges may be required)",
            req.source_device
        ))
    })?;
    let mut dst = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&req.target_device)
        .map_err(|e| {
            HavenError::Storage(format!(
                "Failed to open target '{}': {e} (Administrator/root privileges may be required)",
                req.target_device
            ))
        })?;

    let mut buf = vec![0u8; BLOCK_SIZE];
    let mut src_hasher = blake3::Hasher::new();
    let mut bytes_copied = 0u64;
    let mut zero_blocks_skipped = 0u64;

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

        if req.skip_zero_blocks && is_all_zero(slice) {
            zero_blocks_skipped += 1;
        }
        dst.write_all(slice)?;
        bytes_copied += filled as u64;
    }

    dst.flush()?;
    dst.sync_all()?;

    let src_digest = src_hasher.finalize().to_hex().to_string();
    let mut verified = false;

    if req.verify_after_clone {
        dst.seek(SeekFrom::Start(0))?;
        let mut verify_hasher = blake3::Hasher::new();
        let mut remaining = bytes_copied;
        while remaining > 0 {
            let want = (remaining as usize).min(BLOCK_SIZE);
            let mut got = 0usize;
            while got < want {
                let n = dst.read(&mut buf[got..want])?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            if got == 0 {
                break;
            }
            verify_hasher.update(&buf[..got]);
            remaining -= got as u64;
        }
        let dst_digest = verify_hasher.finalize().to_hex().to_string();
        verified = dst_digest == src_digest;
        if !verified {
            return Err(HavenError::IntegrityFailed(format!(
                "Clone verification failed: source digest {src_digest} != target digest {dst_digest}"
            )));
        }
    }

    Ok(DiskCloneReport {
        source_device: req.source_device.clone(),
        target_device: req.target_device.clone(),
        bytes_copied,
        zero_blocks_skipped,
        verified,
        blake3_hash: src_digest,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Generate a self-contained Bootable Rescue USB Kit, WinPE ADK builder script, or Linux Rescue ISO.
pub fn build_rescue_media(
    req: &RescueMediaRequest,
    jobs_reference_json: Option<&str>,
) -> Result<RescueMediaReport> {
    let out_root = PathBuf::from(&req.output_dir);
    let kit_dir = out_root.join("Haven-Rescue");
    fs::create_dir_all(&kit_dir)?;

    let mut files_created = Vec::new();

    // 1. Copy the companion `haven` CLI binary if present next to the current executable.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cli_name = if cfg!(windows) { "haven.exe" } else { "haven" };
            let candidate = dir.join(cli_name);
            if candidate.exists() {
                let dest = kit_dir.join(cli_name);
                if fs::copy(&candidate, &dest).is_ok() {
                    files_created.push(dest.display().to_string());
                }
            }
        }
    }

    // 2. Write offline bare-metal recovery README.
    let readme_path = kit_dir.join("README-RESCUE.txt");
    let readme = format!(
        "Haven v{} — Offline Bare-Metal Rescue Kit\n\
         =================================================\n\n\
         This folder contains everything needed to unlock encrypted Haven backups\n\
         and restore bare-metal disk/partition images offline from WinPE or Linux Live USB:\n\n\
         1. Windows Recovery / WinPE:\n\
            - Open an Administrator PowerShell in this folder and run:\n\
                .\\haven-recover.ps1\n\
            - To build a bootable WinPE ISO (requires Microsoft Windows ADK + WinPE Add-on):\n\
                .\\build-winpe-iso.ps1\n\n\
         2. Linux Live USB (Alpine / Ubuntu / Fedora / SystemRescue):\n\
            - Run as root:\n\
                sudo ./haven-recover.sh\n\
            - To package a bootable ISO directly on Linux (requires xorriso or mkisofs):\n\
                ./build-linux-rescue-iso.sh\n\n\
         3. Direct CLI commands:\n\
            haven disks\n\
            haven restore-image <repo_dir> <image_id> <target_device> --passphrase <pass>\n",
        crate::APP_VERSION
    );
    fs::write(&readme_path, readme)?;
    files_created.push(readme_path.display().to_string());

    // 3. Interactive Windows / WinPE recovery helper script.
    let ps_recover = kit_dir.join("haven-recover.ps1");
    fs::write(
        &ps_recover,
        r#"# Haven Offline Bare-Metal Recovery Wizard (WinPE / Windows)
Write-Host "=== Haven Offline Rescue Environment ===" -ForegroundColor Cyan
$haven = Join-Path $PSScriptRoot "haven.exe"
if (-not (Test-Path $haven)) {
  Write-Warning "haven.exe not found in $PSScriptRoot. Copy haven.exe into this folder first."
  exit 1
}
Write-Host "`nDetected disks:" -ForegroundColor Yellow
& $haven disks
$repo = Read-Host "`nPath to Haven Image Repository folder (e.g. E:\HavenImages)"
$img  = Read-Host "Image ID (see images\*.manifest.json, e.g. img-a1b2c3d4e5f6)"
$dst  = Read-Host "Target Device or File (e.g. \\.\PhysicalDrive1)"
$ser  = Read-Host "Confirm Target Disk Serial Number"
$pass = Read-Host "Encryption Passphrase (leave empty if unencrypted)"
& $haven restore-image $repo $img $dst --confirm-serial $ser --passphrase $pass
"#,
    )?;
    files_created.push(ps_recover.display().to_string());

    // 4. Interactive Linux Live USB recovery helper script.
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
printf "Encryption Passphrase (empty if unencrypted): "
read -r PASS
"$HAVEN" restore-image "$REPO" "$IMG" "$DST" --confirm-serial "$SER" --passphrase "$PASS"
"#,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&sh_recover, fs::Permissions::from_mode(0o755));
    }
    files_created.push(sh_recover.display().to_string());

    // 5. WinPE ISO builder script (uses Windows ADK when installed).
    let winpe_adk_dir = Path::new(
        r"C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Windows Preinstallation Environment",
    );
    let winpe_adk_detected = winpe_adk_dir.exists();
    let winpe_builder = kit_dir.join("build-winpe-iso.ps1");
    fs::write(
        &winpe_builder,
        r#"# Builds a bootable Haven WinPE ISO using the Microsoft Windows ADK + WinPE Add-on
param([string]$OutIso = "$PSScriptRoot\Haven-WinPE-Rescue.iso")
$adk = "C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Windows Preinstallation Environment"
if (-not (Test-Path $adk)) {
  Write-Error "Windows ADK + WinPE Add-on not found. Download it from https://learn.microsoft.com/windows-hardware/get-started/adk-install"
  exit 1
}
$work = Join-Path $env:TEMP "HavenWinPE"
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
cmd /c "`"$adk\copype.cmd`" amd64 `"$work`""
$mount = Join-Path $work "mount"
dism /Mount-Image /ImageFile:"$work\media\sources\boot.wim" /index:1 /MountDir:"$mount"
New-Item -ItemType Directory -Force -Path "$mount\Haven" | Out-Null
Copy-Item "$PSScriptRoot\*" "$mount\Haven\" -Force
dism /Unmount-Image /MountDir:"$mount" /Commit
cmd /c "`"$adk\MakeWinPEMedia.cmd`" /ISO `"$work`" `"$OutIso`""
Write-Host "Created bootable WinPE ISO: $OutIso" -ForegroundColor Green
"#,
    )?;
    files_created.push(winpe_builder.display().to_string());

    // 6. Linux ISO builder script + optional direct ISO creation when xorriso/mkisofs is present.
    let iso_tool = find_iso_tool();
    let linux_builder = kit_dir.join("build-linux-rescue-iso.sh");
    fs::write(
        &linux_builder,
        r#"#!/usr/bin/env sh
set -eu
DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
OUT="${1:-$DIR/../Haven-Rescue.iso}"
if command -v xorriso >/dev/null 2>&1; then
  xorriso -as mkisofs -o "$OUT" -V "HAVEN_RESCUE" -R -J "$DIR"
elif command -v mkisofs >/dev/null 2>&1; then
  mkisofs -o "$OUT" -V "HAVEN_RESCUE" -R -J "$DIR"
else
  echo "Install xorriso or mkisofs to build an ISO image." >&2
  exit 1
fi
echo "Created ISO: $OUT"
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

    // 8. If `linux_iso` was requested and an ISO generator is installed, create Haven-Rescue.iso now.
    let mut final_output = kit_dir.display().to_string();
    let mut notes = if winpe_adk_detected {
        "Rescue kit created. Windows ADK WinPE detected — run build-winpe-iso.ps1 to compile a bootable WinPE ISO.".to_string()
    } else {
        "Rescue kit created. Copy this folder onto a USB drive (or run build-winpe-iso.ps1 with Windows ADK / build-linux-rescue-iso.sh with xorriso).".to_string()
    };

    if req.mode == "linux_iso" {
        if let Some(ref tool) = iso_tool {
            let iso_path = out_root.join("Haven-Rescue.iso");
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
            if let Ok(st) = cmd.status() {
                if st.success() {
                    final_output = iso_path.display().to_string();
                    files_created.push(final_output.clone());
                    notes = format!("Rescue ISO built directly using {tool}.");
                }
            }
        }
    }

    Ok(RescueMediaReport {
        output_path: final_output,
        mode: req.mode.clone(),
        files_created,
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
