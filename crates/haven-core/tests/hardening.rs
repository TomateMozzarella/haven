use chrono::{Duration as ChronoDuration, Utc};
use haven_core::anomaly::analyze_snapshot_anomaly;
use haven_core::cdp::{spawn_cdp_watcher, CdpDebouncer};
use haven_core::db::HavenDb;
use haven_core::disks::{
    clone_disk, create_disk_image, enforce_target_safety_with_inventory, is_device_path,
    restore_disk_image,
};
use haven_core::engine::{
    delete_snapshot, load_snapshot, prune_repository, restore_snapshot, run_backup,
    run_backup_with_context, validate_target_source_overlap, verify_repository, BackupContext,
    RunControl,
};
use haven_core::error::HavenError;
use haven_core::model::{
    AppSettings, BackupJob, ConflictStrategy, DiskCloneRequest, DiskImageRequest,
    DiskImageRestoreRequest, DiskInfo, FileEntry, PartitionInfo, RestoreRequest, RunStatus,
    SnapshotSummary, StorageTarget,
};
#[cfg(unix)]
use haven_core::model::{BackupMode, CipherSuite, Snapshot, SymlinkPolicy};
use haven_core::mount::SnapshotMountManager;
use haven_core::chunker::compress_chunk;
#[cfg(unix)]
use haven_core::pack::chunk_storage_key;
use haven_core::pack::pack_data_key;
#[cfg(target_os = "linux")]
use haven_core::platform::extract_linux_relative_subpath;
use haven_core::platform::resolve_usb_target_path;
use haven_core::secrets::{seal_settings, unseal_settings};
#[cfg(unix)]
use haven_core::storage::local::LocalBackend;
use haven_core::storage::sftp::verify_host_key;
#[cfg(unix)]
use haven_core::storage::StorageBackend;
#[cfg(unix)]
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tempfile::tempdir;

fn pstr(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn plain_job(src: &Path, repo: &Path) -> BackupJob {
    let mut j = BackupJob::new(
        "Hardening",
        vec![pstr(src)],
        StorageTarget::Local {
            path: pstr(repo),
            usb_volume_label: None,
            trigger_on_connect: false,
        },
    );
    j.encryption_enabled = false;
    j.performance.use_vss = false;
    j.performance.low_io_priority = false;
    j.filter_presets.clear();
    j.performance.max_threads = 1;
    j
}

#[tokio::test]
async fn h01_verify_detects_swapped_chunks_and_flags_empty_repo() {
    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let repo = t.path().join("repo");
    fs::create_dir(&src).unwrap();
    let empty_job = plain_job(&src, &repo);
    let empty_rep = verify_repository(&empty_job).await.unwrap();
    assert!(empty_rep.empty_repository);
    assert!(!empty_rep.ok);

    let data_a = b"alpha-content-0123456789";
    let data_b = b"bravo-content-9876543210";
    fs::write(src.join("a.txt"), data_a).unwrap();
    fs::write(src.join("b.txt"), data_b).unwrap();

    // Tamper a snapshot manifest so a.txt references b.txt's intact chunk (wrong file hash & order).
    let job = plain_job(&src, &repo);
    let snap = run_backup(&job, RunControl::new(), None).await.unwrap();
    let mut loaded = load_snapshot(&job, &snap.id).await.unwrap();
    let b_chunks = loaded
        .files
        .iter()
        .find(|f| f.path.ends_with("b.txt"))
        .unwrap()
        .chunks
        .clone();
    loaded
        .files
        .iter_mut()
        .find(|f| f.path.ends_with("a.txt"))
        .unwrap()
        .chunks = b_chunks;
    let encoded = compress_chunk(&serde_json::to_vec(&loaded).unwrap(), 3, false).unwrap();
    fs::write(repo.join(format!("snapshots/{}.snap", snap.id)), encoded).unwrap();

    let rep = verify_repository(&job).await.unwrap();
    assert!(!rep.ok);
    assert!(!rep.empty_repository);
    assert!(!rep.file_errors.is_empty());
}

#[test]
fn h03_encrypted_images_reuse_repo_key_and_reject_mode_mismatch() {
    let t = tempdir().unwrap();
    let src = t.path().join("disk.img");
    let repo = t.path().join("repo");
    let out = t.path().join("out.img");

    let mut data1 = vec![0xAAu8; 64 * 1024];
    fs::write(&src, &data1).unwrap();
    let req1 = DiskImageRequest {
        source_device: pstr(&src),
        destination_dir: pstr(&repo),
        passphrase: "strong-image-password".into(),
        compression_level: 3,
        skip_zero_blocks: true,
        use_vss: false,
    };
    let img1 = create_disk_image(&req1).unwrap();

    // Partially changed second image encrypted with same passphrase.
    data1[0] = 0x55;
    fs::write(&src, &data1).unwrap();
    let img2 = create_disk_image(&req1).unwrap();

    // Plaintext image into encrypted repo must be rejected.
    let mut plain_req = req1.clone();
    plain_req.passphrase = String::new();
    assert!(create_disk_image(&plain_req).is_err());

    // Wrong passphrase into encrypted repo must be rejected.
    let mut wrong_req = req1.clone();
    wrong_req.passphrase = "wrong-password".into();
    assert!(create_disk_image(&wrong_req).is_err());

    // Both encrypted images restore accurately.
    let r2 = restore_disk_image(&DiskImageRestoreRequest {
        repository_dir: pstr(&repo),
        image_id: img2.image_id,
        target_device: pstr(&out),
        passphrase: "strong-image-password".into(),
        confirm_target_serial: String::new(),
    })
    .unwrap();
    assert!(r2.verified);
    assert_eq!(fs::read(&out).unwrap(), data1);

    let r1 = restore_disk_image(&DiskImageRestoreRequest {
        repository_dir: pstr(&repo),
        image_id: img1.image_id,
        target_device: pstr(&out),
        passphrase: "strong-image-password".into(),
        confirm_target_serial: String::new(),
    })
    .unwrap();
    assert!(r1.verified);
    assert_eq!(fs::read(&out).unwrap()[0], 0xAA);
}

#[tokio::test]
async fn h04_reverse_order_image_before_file_backup_and_prune_preserves_image() {
    let t = tempdir().unwrap();
    let img_src = t.path().join("raw.img");
    let file_src = t.path().join("src");
    let repo = t.path().join("repo");
    fs::write(&img_src, b"disk-image-first-payload").unwrap();
    fs::create_dir(&file_src).unwrap();
    fs::write(file_src.join("doc.txt"), b"hello").unwrap();

    let img_req = DiskImageRequest {
        source_device: pstr(&img_src),
        destination_dir: pstr(&repo),
        passphrase: String::new(),
        compression_level: 3,
        skip_zero_blocks: true,
        use_vss: false,
    };
    let img = create_disk_image(&img_req).unwrap();

    let mut job = plain_job(&file_src, &repo);
    job.retention.keep_last = 1;
    job.retention.keep_daily = 0;
    job.retention.keep_weekly = 0;
    job.retention.keep_monthly = 0;
    job.retention.keep_yearly = 0;
    run_backup(&job, RunControl::new(), None).await.unwrap();
    prune_repository(&job).await.unwrap();

    let out = t.path().join("restored.img");
    restore_disk_image(&DiskImageRestoreRequest {
        repository_dir: pstr(&repo),
        image_id: img.image_id,
        target_device: pstr(&out),
        passphrase: String::new(),
        confirm_target_serial: String::new(),
    })
    .unwrap();
    assert_eq!(fs::read(out).unwrap(), b"disk-image-first-payload");
}

#[tokio::test]
async fn h06_empty_dir_succeeds_and_small_snapshot_disappearance_triggers_anomaly() {
    let t = tempdir().unwrap();
    let empty_src = t.path().join("empty");
    let repo = t.path().join("repo");
    fs::create_dir(&empty_src).unwrap();

    let job = plain_job(&empty_src, &repo);
    let snap = run_backup(&job, RunControl::new(), None).await.unwrap();
    assert_eq!(snap.total_files, 0);

    // Fewer than 10 files disappearing completely (100% loss) must trigger ransomware anomaly alert!
    let prev = vec![FileEntry {
        path: "src/only.txt".into(),
        is_dir: false,
        size: 100,
        modified_unix: 1_700_000_000,
        modified_nsec: 0,
        inode: None,
        ctime_unix: None,
        ctime_nsec: 0,
        permissions: 0o644,
        chunks: vec!["h1".into()],
        file_hash: Some("h1".into()),
        symlink_target: None,
    }];
    let anomaly = analyze_snapshot_anomaly(&prev, &[], 50);
    assert!(anomaly.triggered);
}

#[tokio::test]
async fn h07_source_root_change_invalidates_fast_skip_cache() {
    let t = tempdir().unwrap();
    let src1 = t.path().join("root1").join("data");
    let src2 = t.path().join("root2").join("data");
    let repo = t.path().join("repo");
    fs::create_dir_all(&src1).unwrap();
    fs::create_dir_all(&src2).unwrap();

    let fixed = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let f1 = src1.join("file.txt");
    let f2 = src2.join("file.txt");
    fs::write(&f1, b"OLD").unwrap();
    fs::write(&f2, b"NEW").unwrap();
    fs::File::options().write(true).open(&f1).unwrap().set_modified(fixed).unwrap();
    fs::File::options().write(true).open(&f2).unwrap().set_modified(fixed).unwrap();

    let j1 = plain_job(&src1, &repo);
    let s1 = run_backup(&j1, RunControl::new(), None).await.unwrap();
    let db = HavenDb::open(t.path().join("test.db")).unwrap();
    db.save_file_cache_with_roots(&j1.id, &s1.files, &s1.source_roots)
        .unwrap();
    let cache = db.load_file_cache(&j1.id).unwrap();

    let mut j2 = j1.clone();
    j2.sources = vec![pstr(&src2)];
    let s2 = run_backup_with_context(
        &j2,
        BackupContext {
            file_cache: Some(&cache),
            previous_snapshots: &[SnapshotSummary::from(&s1)],
        },
        RunControl::new(),
        None,
    )
    .await
    .unwrap();

    let out = t.path().join("out");
    restore_snapshot(
        &j2,
        &RestoreRequest {
            job_id: j2.id.clone(),
            snapshot_id: s2.id,
            paths: vec![],
            destination: pstr(&out),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(fs::read(out.join("data/file.txt")).unwrap(), b"NEW");
}

#[tokio::test]
async fn h09_missing_repo_header_with_existing_packs_fails() {
    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let repo = t.path().join("repo");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("a.txt"), b"secret-data").unwrap();

    let mut job = plain_job(&src, &repo);
    job.encryption_enabled = true;
    job.passphrase = Some("pw123".into());
    run_backup(&job, RunControl::new(), None).await.unwrap();

    fs::remove_file(repo.join("repo.json")).unwrap();
    let res = run_backup(&job, RunControl::new(), None).await;
    assert!(res.is_err());
    assert!(!repo.join("repo.json").exists());
}

#[tokio::test]
async fn h11_restore_works_exclusively_from_replica_target() {
    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let primary = t.path().join("primary");
    let replica = t.path().join("replica");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("keep.txt"), b"offsite-replica-verified").unwrap();

    let mut job = plain_job(&src, &primary);
    job.replication_target = Some(StorageTarget::Local {
        path: pstr(&replica),
        usb_volume_label: None,
        trigger_on_connect: false,
    });
    let snap = run_backup(&job, RunControl::new(), None).await.unwrap();
    assert!(snap.replicated);

    // Destroy primary completely and restore strictly from replica.
    fs::remove_dir_all(&primary).unwrap();
    let mut dr_job = job.clone();
    dr_job.target = job.replication_target.clone().unwrap();
    dr_job.replication_target = None;

    let out = t.path().join("out");
    restore_snapshot(
        &dr_job,
        &RestoreRequest {
            job_id: dr_job.id.clone(),
            snapshot_id: snap.id,
            paths: vec![],
            destination: pstr(&out),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        fs::read(out.join("src/keep.txt")).unwrap(),
        b"offsite-replica-verified"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn h15_h16_restore_blocks_traversal_symlink_escape_strips_suid_and_preserves_existing_on_skip()
{
    use std::os::unix::fs::{symlink, PermissionsExt};

    let t = tempdir().unwrap();
    let repo = t.path().join("repo");
    let restore_root = t.path().join("restore");
    let outside = t.path().join("outside");
    fs::create_dir_all(&restore_root).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let backend = LocalBackend::new(&repo).unwrap();
    let content = b"safe-payload";
    let hash = blake3::hash(content).to_hex().to_string();
    let comp = compress_chunk(content, 3, false).unwrap();
    backend.put(&chunk_storage_key(&hash), comp).await.unwrap();

    let mut snap = Snapshot {
        id: "sec-snap".into(),
        job_id: "j-sec".into(),
        job_name: "Sec".into(),
        hostname: "host".into(),
        created_at: Utc::now(),
        backup_mode: BackupMode::Full,
        parent_snapshot_id: None,
        base_full_snapshot_id: None,
        source_roots: HashMap::new(),
        replicated: false,
        partial_errors: Vec::new(),
        total_files: 1,
        total_bytes: content.len() as u64,
        stored_bytes: content.len() as u64,
        new_chunks: 1,
        reused_chunks: 0,
        encrypted: false,
        cipher: CipherSuite::Aes256Gcm,
        files: vec![FileEntry {
            path: "../evil.txt".into(),
            is_dir: false,
            size: content.len() as u64,
            modified_unix: 1_700_000_000,
            modified_nsec: 0,
            inode: None,
            ctime_unix: None,
            ctime_nsec: 0,
            permissions: 0o4755,
            chunks: vec![hash.clone()],
            file_hash: Some(hash.clone()),
            symlink_target: None,
        }],
    };
    let manifest = compress_chunk(&serde_json::to_vec(&snap).unwrap(), 3, false).unwrap();
    backend.put("snapshots/sec-snap.snap", manifest).await.unwrap();

    let mut job = plain_job(t.path(), &repo);
    job.id = "j-sec".into();

    // Path traversal entry must fail without creating anything outside restore_root.
    assert!(restore_snapshot(
        &job,
        &RestoreRequest {
            job_id: job.id.clone(),
            snapshot_id: "sec-snap".into(),
            paths: vec![],
            destination: pstr(&restore_root),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .is_err());
    assert!(!t.path().join("evil.txt").exists());

    // Redirected directory symlink inside restore_root must be blocked.
    symlink(&outside, restore_root.join("linked")).unwrap();
    snap.files[0].path = "linked/escaped.txt".into();
    let manifest2 = compress_chunk(&serde_json::to_vec(&snap).unwrap(), 3, false).unwrap();
    backend.put("snapshots/sec-snap.snap", manifest2).await.unwrap();
    assert!(restore_snapshot(
        &job,
        &RestoreRequest {
            job_id: job.id.clone(),
            snapshot_id: "sec-snap".into(),
            paths: vec![],
            destination: pstr(&restore_root),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .is_err());
    assert!(!outside.join("escaped.txt").exists());

    // Normal restore strips SUID bit (0o4755 -> 0o0755) and Skip preserves existing content (H16).
    snap.files[0].path = "ok/tool".into();
    let manifest3 = compress_chunk(&serde_json::to_vec(&snap).unwrap(), 3, false).unwrap();
    backend.put("snapshots/sec-snap.snap", manifest3).await.unwrap();
    restore_snapshot(
        &job,
        &RestoreRequest {
            job_id: job.id.clone(),
            snapshot_id: "sec-snap".into(),
            paths: vec![],
            destination: pstr(&restore_root),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    let mode = fs::metadata(restore_root.join("ok/tool"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7000, 0);

    let existing = restore_root.join("ok/tool");
    fs::write(&existing, b"keep-me").unwrap();
    restore_snapshot(
        &job,
        &RestoreRequest {
            job_id: job.id.clone(),
            snapshot_id: "sec-snap".into(),
            paths: vec![],
            destination: pstr(&restore_root),
            conflict: ConflictStrategy::Skip,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&existing).unwrap(), b"keep-me");
}

#[tokio::test]
async fn h17_truncated_pack_aborts_repack_and_preserves_original_pack() {
    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let repo = t.path().join("repo");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("one.txt"), b"first-unique-block-11111").unwrap();
    fs::write(src.join("two.txt"), b"second-unique-block-22222").unwrap();
    fs::write(src.join("three.txt"), b"third-unique-block-33333").unwrap();

    let mut job = plain_job(&src, &repo);
    job.retention.keep_last = 1;
    job.retention.keep_daily = 0;
    job.retention.keep_weekly = 0;
    job.retention.keep_monthly = 0;
    job.retention.keep_yearly = 0;
    run_backup(&job, RunControl::new(), None).await.unwrap();

    // Second snapshot drops two.txt and three.txt so 2/3 (>50%) of old pack is dead.
    fs::remove_file(src.join("two.txt")).unwrap();
    fs::remove_file(src.join("three.txt")).unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    run_backup(&job, RunControl::new(), None).await.unwrap();

    // Truncate the first packfile to corrupt bounds.
    let mut packs: Vec<PathBuf> = fs::read_dir(repo.join("packs"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    packs.sort();
    let target_pack = packs[0].clone();
    fs::write(&target_pack, b"tiny").unwrap();

    let res = prune_repository(&job).await;
    assert!(res.is_err());
    // Original packfile must still exist on disk because repack aborted safely!
    assert!(target_pack.exists());
    let _ = pack_data_key; // silence unused import if needed
}

#[cfg(unix)]
#[tokio::test]
async fn h18_h19_symlink_policies_and_hidden_dir_subtree_exclusion() {
    use std::os::unix::fs::symlink;

    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let repo = t.path().join("repo");
    let out = t.path().join("out");
    fs::create_dir_all(src.join(".hidden")).unwrap();
    fs::write(src.join(".hidden/normal.txt"), b"should-be-skipped").unwrap();
    fs::write(src.join("real.txt"), b"linked-content").unwrap();
    symlink("real.txt", src.join("sym.txt")).unwrap();

    let mut job = plain_job(&src, &repo);
    job.advanced_filters.skip_hidden_files = true;
    job.advanced_filters.symlink_policy = SymlinkPolicy::StoreLink;
    let s1 = run_backup(&job, RunControl::new(), None).await.unwrap();
    assert!(!s1.files.iter().any(|f| f.path.contains(".hidden")));
    assert!(s1.files.iter().any(|f| f.path.ends_with("sym.txt") && f.symlink_target.as_deref() == Some("real.txt")));

    restore_snapshot(
        &job,
        &RestoreRequest {
            job_id: job.id.clone(),
            snapshot_id: s1.id,
            paths: vec![],
            destination: pstr(&out),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    let restored_sym = out.join("src/sym.txt");
    assert!(fs::symlink_metadata(&restored_sym).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_link(&restored_sym).unwrap(), PathBuf::from("real.txt"));
    assert!(!out.join("src/.hidden/normal.txt").exists());
}

#[test]
fn h20_target_inside_source_tree_is_rejected() {
    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let nested_repo = src.join("backup-repo");
    fs::create_dir_all(&nested_repo).unwrap();
    let job = plain_job(&src, &nested_repo);
    assert!(validate_target_source_overlap(&job).is_err());
}

#[test]
fn h22_mount_manager_uses_unique_private_dirs_and_discards_cleanly() {
    let mgr = SnapshotMountManager::new();
    let d1 = mgr.prepare_staging_dir("same-snap-id-123456").unwrap();
    let d2 = mgr.prepare_staging_dir("same-snap-id-123456").unwrap();
    assert_ne!(d1, d2);
    assert!(d1.exists() && d2.exists());
    mgr.discard_staging_dir(&d1);
    mgr.discard_staging_dir(&d2);
    assert!(!d1.exists() && !d2.exists());
}

#[test]
fn h23_device_safety_fails_closed_on_unknown_error_system_and_bad_serial() {
    let fake_disks = vec![
        DiskInfo {
            id: "/dev/sda".into(),
            model: "OS NVMe".into(),
            serial: "OS-123".into(),
            size_bytes: 500_000_000_000,
            bus_type: "NVME".into(),
            partition_style: "GPT".into(),
            is_system_disk: true,
            is_removable: false,
            partitions: vec![PartitionInfo {
                id: "/dev/sda1".into(),
                number: 1,
                label: "root".into(),
                mount_point: Some("/".into()),
                filesystem: "ext4".into(),
                size_bytes: 500_000_000_000,
                used_bytes: None,
                offset_bytes: 0,
                is_boot: true,
            }],
        },
        DiskInfo {
            id: "/dev/sdb".into(),
            model: "Data USB".into(),
            serial: "USB-999".into(),
            size_bytes: 64_000_000_000,
            bus_type: "USB".into(),
            partition_style: "GPT".into(),
            is_system_disk: false,
            is_removable: true,
            partitions: vec![],
        },
    ];

    assert!(enforce_target_safety_with_inventory(
        "/dev/sdb",
        "USB-999",
        Err(HavenError::Storage("lsblk failed".into()))
    )
    .is_err());
    assert!(enforce_target_safety_with_inventory("/dev/sdz", "ANY", Ok(&fake_disks)).is_err());
    assert!(enforce_target_safety_with_inventory("/dev/sda", "OS-123", Ok(&fake_disks)).is_err());
    assert!(enforce_target_safety_with_inventory("/dev/sdb", "WRONG", Ok(&fake_disks)).is_err());
    assert!(enforce_target_safety_with_inventory("/dev/sdb", "USB-999", Ok(&fake_disks)).is_ok());
    assert!(enforce_target_safety_with_inventory("/tmp/safe.img", "", Ok(&[])).is_ok());
    assert!(!is_device_path(r"\\?\C:\Users\alice\out.img"));
    assert!(!is_device_path(r"\\?\UNC\nas\share\out.img"));
    assert!(is_device_path(r"\\?\C:\"));
    assert!(is_device_path(r"\\?\Volume{12345678-1234-1234-1234-1234567890ab}\"));
    assert!(is_device_path(r"\\.\PhysicalDrive1"));
}

#[test]
fn h24_h25_missing_image_chunk_preserves_target_and_clone_truncates_stale_tail() {
    let t = tempdir().unwrap();
    let src = t.path().join("src.img");
    let repo = t.path().join("repo");
    let existing = t.path().join("existing.img");
    fs::write(&src, b"source-bytes-12345").unwrap();
    fs::write(&existing, b"DO-NOT-TRUNCATE-ME").unwrap();

    let img = create_disk_image(&DiskImageRequest {
        source_device: pstr(&src),
        destination_dir: pstr(&repo),
        passphrase: String::new(),
        compression_level: 3,
        skip_zero_blocks: true,
        use_vss: false,
    })
    .unwrap();
    fs::remove_dir_all(repo.join("image_chunks")).unwrap();

    let res = restore_disk_image(&DiskImageRestoreRequest {
        repository_dir: pstr(&repo),
        image_id: img.image_id,
        target_device: pstr(&existing),
        passphrase: String::new(),
        confirm_target_serial: String::new(),
    });
    assert!(res.is_err());
    assert_eq!(fs::read(&existing).unwrap(), b"DO-NOT-TRUNCATE-ME");

    // H25: clone onto a longer pre-filled target file clears stale tail and writes zero blocks honestly.
    let zero_src = t.path().join("zero-src.img");
    let long_dst = t.path().join("long-dst.img");
    let zero_payload = vec![0u8; 64 * 1024];
    fs::write(&zero_src, &zero_payload).unwrap();
    fs::write(&long_dst, vec![0xFFu8; 128 * 1024]).unwrap();

    let rep = clone_disk(&DiskCloneRequest {
        source_device: pstr(&zero_src),
        target_device: pstr(&long_dst),
        confirm_target_serial: String::new(),
        verify_after_clone: true,
        skip_zero_blocks: true,
    })
    .unwrap();
    assert!(rep.verified);
    assert_eq!(rep.zero_blocks_skipped, 0);
    assert!(rep.zero_blocks_written >= 1);
    assert_eq!(fs::read(&long_dst).unwrap(), zero_payload);
}

#[test]
fn h27_sftp_host_key_verification_pins_and_blocks_changes() {
    let t = tempdir().unwrap();
    let store = t.path().join("known_hosts.json");
    assert!(verify_host_key(&store, "nas:22", "SHA256:abc", None, false).is_err());
    assert!(verify_host_key(&store, "nas:22", "SHA256:abc", None, true).is_ok());
    assert!(verify_host_key(&store, "nas:22", "SHA256:abc", None, false).is_ok());
    assert!(verify_host_key(&store, "nas:22", "SHA256:mitm", None, true).is_err());
    assert!(verify_host_key(&store, "nas:22", "SHA256:xyz", Some("SHA256:xyz"), false).is_ok());
}

#[test]
fn h30_h32_secrets_sealing_redacted_export_and_atomic_safe_import() {
    let t = tempdir().unwrap();
    let db = HavenDb::open(t.path().join("haven.db")).unwrap();

    let mut settings = AppSettings::default();
    settings.smtp.password = Some("smtp-synth-secret".into());
    settings.gotify_token = Some("gotify-synth-token".into());
    settings.webhook_url = Some("https://hooks.example.com/secret-token".into());
    let sealed = seal_settings(&settings).unwrap();
    assert!(!sealed.smtp.password.as_deref().unwrap().contains("smtp-synth-secret"));
    assert!(!sealed.gotify_token.as_deref().unwrap().contains("gotify-synth-token"));
    assert!(!sealed.webhook_url.as_deref().unwrap().contains("secret-token"));
    assert_eq!(unseal_settings(&sealed).unwrap().webhook_url, settings.webhook_url);
    db.save_settings(&settings).unwrap();

    let mut j = plain_job(&t.path().join("src"), &t.path().join("repo"));
    j.hooks.pre_backup_cmd = Some("echo dangerous".into());
    db.upsert_job(&j).unwrap();

    // include_secrets = true without passphrase must fail.
    assert!(db.export_bundle(true, true, true, None).is_err());
    // Sanitized export must strip webhook_url.
    let plain_bundle = db.export_bundle(false, true, true, None).unwrap();
    let txt = String::from_utf8(plain_bundle.clone()).unwrap();
    assert!(!txt.contains("secret-token"));

    // Import into fresh DB disables imported jobs and clears shell hooks.
    let db2 = HavenDb::open(t.path().join("haven2.db")).unwrap();
    let imported = db2.import_bundle(&plain_bundle, None).unwrap();
    assert_eq!(imported, 1);
    let jobs = db2.list_jobs().unwrap();
    assert!(!jobs[0].enabled);
    assert!(jobs[0].hooks.pre_backup_cmd.is_none());

    // Atomic rollback when a second job in bundle is invalid (empty name).
    let mut val: serde_json::Value = serde_json::from_slice(&plain_bundle).unwrap();
    let mut bad_job = val["jobs"][0].clone();
    bad_job["id"] = serde_json::json!("bad-job-id");
    bad_job["name"] = serde_json::json!("");
    val["jobs"].as_array_mut().unwrap().push(bad_job);
    let db3 = HavenDb::open(t.path().join("haven3.db")).unwrap();
    assert!(db3
        .import_bundle(&serde_json::to_vec(&val).unwrap(), None)
        .is_err());
    assert!(db3.list_jobs().unwrap().is_empty());
}

#[tokio::test]
async fn h33_append_only_policy_blocks_second_job_on_same_repo() {
    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let repo = t.path().join("repo");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("data.txt"), b"immutable").unwrap();

    let mut job_a = plain_job(&src, &repo);
    job_a.append_only = true;
    let snap = run_backup(&job_a, RunControl::new(), None).await.unwrap();

    let mut job_b = plain_job(&src, &repo);
    job_b.append_only = false;
    assert!(prune_repository(&job_b).await.is_err());
    assert!(delete_snapshot(&job_b, &snap.id).await.is_err());
}

#[test]
fn h34_update_job_run_state_preserves_edits_and_does_not_resurrect_deleted_job() {
    let t = tempdir().unwrap();
    let db = HavenDb::open(t.path().join("haven.db")).unwrap();
    let mut job = plain_job(t.path(), &t.path().join("repo"));
    job.name = "Original".into();
    db.upsert_job(&job).unwrap();

    // Concurrent edit changes job name while a run is active.
    let mut edited = job.clone();
    edited.name = "Renamed During Run".into();
    db.upsert_job(&edited).unwrap();

    let now = Utc::now();
    assert!(db
        .update_job_run_state(&job.id, now, RunStatus::Success, true)
        .unwrap());
    let after = db.get_job(&job.id).unwrap();
    assert_eq!(after.name, "Renamed During Run");
    assert!(after.last_scheduled_run_at.is_some());

    // Delete job then finish run -> must NOT resurrect deleted job.
    db.delete_job(&job.id).unwrap();
    assert!(!db
        .update_job_run_state(&job.id, now + ChronoDuration::seconds(10), RunStatus::Success, false)
        .unwrap());
    assert!(db.get_job(&job.id).is_err());
}

#[tokio::test]
async fn h35_cdp_retains_deferred_batch_and_rejects_unwatchable_sources() {
    let mut debouncer = CdpDebouncer::new(30);
    let t0 = Instant::now();
    debouncer.record(PathBuf::from("a.txt"), t0);
    let batch = debouncer.poll_ready(t0 + Duration::from_secs(31)).unwrap();
    debouncer.requeue_deferred(batch, t0 + Duration::from_secs(31));
    assert_eq!(debouncer.pending_count(), 1);
    let retried = debouncer.poll_ready(t0 + Duration::from_secs(32)).unwrap();
    assert_eq!(retried.len(), 1);

    let res = spawn_cdp_watcher(
        "missing".into(),
        vec!["/nonexistent/haven/path/for/cdp".into()],
        15,
        |_| true,
    );
    assert!(res.is_err());
}

#[test]
fn h37_usb_label_does_not_fall_back_and_linux_subpath_preserves_nesting() {
    let t = tempdir().unwrap();
    let existing = t.path().join("local-dir");
    fs::create_dir(&existing).unwrap();
    // Non-existent label must NOT fall back to existing path.
    assert!(resolve_usb_target_path(&pstr(&existing), Some("DEFINITELY_MISSING_LABEL_XYZ")).is_none());

    #[cfg(target_os = "linux")]
    {
        let sub = extract_linux_relative_subpath("/media/user/BACKUP_USB/haven/pc1/daily", "BACKUP_USB");
        assert_eq!(sub, PathBuf::from("haven/pc1/daily"));
    }
}

#[tokio::test]
async fn s01_corrupt_lock_blocks_read_and_write_fail_closed() {
    let t = tempdir().unwrap();
    let src = t.path().join("src");
    let repo = t.path().join("repo");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("a.txt"), b"hello").unwrap();
    let job = plain_job(&src, &repo);
    let snap = run_backup(&job, RunControl::new(), None).await.unwrap();

    // Inject a corrupt lock file; both write (backup/prune) and read (verify/restore) must fail closed.
    fs::create_dir_all(repo.join("locks")).unwrap();
    fs::write(repo.join("locks/exclusive-corrupt.lock"), b"{broken json").unwrap();

    assert!(run_backup(&job, RunControl::new(), None).await.is_err());
    assert!(prune_repository(&job).await.is_err());
    assert!(verify_repository(&job).await.is_err());
    assert!(restore_snapshot(
        &job,
        &RestoreRequest {
            job_id: job.id.clone(),
            snapshot_id: snap.id.clone(),
            paths: vec![],
            destination: pstr(&t.path().join("out")),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        }
    )
    .await
    .is_err());
}

#[test]
fn s03_redacted_target_secret_never_leaks_across_changed_endpoint() {
    let saved = StorageTarget::WebDav {
        url: "https://dav-a.example.com/haven".into(),
        username: Some("alice".into()),
        password: Some("secret-A".into()),
    };
    let mut same_target = StorageTarget::WebDav {
        url: "https://dav-a.example.com/haven".into(),
        username: Some("alice".into()),
        password: Some(haven_core::secrets::SECRET_REDACTED_SENTINEL.into()),
    };
    haven_core::secrets::merge_redacted_target(&mut same_target, Some(&saved));
    if let StorageTarget::WebDav { password, .. } = same_target {
        assert_eq!(password.as_deref(), Some("secret-A"));
    } else {
        panic!("expected WebDav");
    }

    // Changing the endpoint URL must clear the sentinel instead of copying secret-A!
    let mut different_host = StorageTarget::WebDav {
        url: "https://evil.example.com/haven".into(),
        username: Some("alice".into()),
        password: Some(haven_core::secrets::SECRET_REDACTED_SENTINEL.into()),
    };
    haven_core::secrets::merge_redacted_target(&mut different_host, Some(&saved));
    if let StorageTarget::WebDav { password, .. } = different_host {
        assert!(password.is_none());
    } else {
        panic!("expected WebDav");
    }
}

#[test]
fn s04_clone_rejects_disk_and_own_partition_pair() {
    let inv = vec![DiskInfo {
        id: r"\\.\PhysicalDrive1".into(),
        model: "Data SSD".into(),
        serial: "DATA-123".into(),
        size_bytes: 500_000_000_000,
        is_system_disk: false,
        is_removable: false,
        bus_type: "NVMe".into(),
        partition_style: "GPT".into(),
        partitions: vec![PartitionInfo {
            id: r"\\.\E:".into(),
            number: 1,
            label: "Data".into(),
            filesystem: "NTFS".into(),
            mount_point: Some("E:\\".into()),
            size_bytes: 499_000_000_000,
            used_bytes: None,
            offset_bytes: 1_048_576,
            is_boot: false,
        }],
    }];
    assert!(haven_core::disks::check_clone_source_target_distinct(
        r"\\.\PhysicalDrive1",
        r"\\.\E:",
        &inv
    )
    .is_err());
    assert!(haven_core::disks::check_clone_source_target_distinct(
        r"\\.\E:",
        r"\\.\PhysicalDrive1",
        &inv
    )
    .is_err());
    assert!(haven_core::disks::check_clone_source_target_distinct(
        r"\\.\PhysicalDrive1",
        r"\\.\PhysicalDrive2",
        &inv
    )
    .is_ok());
}

#[test]
fn s09_s13_resilient_jobs_warning_state_and_non_destructive_import() {
    let t = tempdir().unwrap();
    let db_path = t.path().join("haven.db");
    let db = HavenDb::open(&db_path).unwrap();

    let src = t.path().join("src");
    let repo = t.path().join("repo");
    fs::create_dir(&src).unwrap();
    let mut job = plain_job(&src, &repo);
    job.enabled = true;
    db.upsert_job(&job).unwrap();

    // R04: Warning status must NOT advance last_success_at or last_scheduled_run_at.
    let now = Utc::now();
    db.update_job_run_state(&job.id, now, RunStatus::Warning, true)
        .unwrap();
    let after_warn = db.get_job(&job.id).unwrap();
    assert!(after_warn.last_success_at.is_none());
    assert!(after_warn.last_scheduled_run_at.is_none());

    // S13: Importing a bundle containing a colliding job ID must NOT overwrite the existing active job!
    let exported = db.export_bundle(false, true, false, None).unwrap();
    let imported_count = db.import_bundle(&exported, None).unwrap();
    assert_eq!(imported_count, 1);
    let existing = db.get_job(&job.id).unwrap();
    assert!(existing.enabled, "existing active job must remain enabled");
    let all_jobs = db.list_jobs().unwrap();
    assert_eq!(all_jobs.len(), 2);
    assert!(all_jobs.iter().any(|j| j.id != job.id && !j.enabled && j.name.contains("(Imported)")));

    // S09: One corrupt row in `jobs` must not prevent `list_jobs_resilient` from returning healthy jobs.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "INSERT INTO jobs (id, json, updated_at) VALUES ('corrupt-id', '{not-json', '2026-12-30T00:00:00Z')",
            [],
        )
        .unwrap();
    }
    let (healthy, errs) = db.list_jobs_resilient().unwrap();
    assert_eq!(healthy.len(), 2);
    assert_eq!(errs.len(), 1);
}

#[test]
fn s11_orphan_mount_cleanup_removes_stale_staging_dirs() {
    let t = tempdir().unwrap();
    let orphan = t.path().join("mount-deadbeef");
    fs::create_dir(&orphan).unwrap();
    let f = orphan.join("secret.txt");
    fs::write(&f, b"plaintext").unwrap();
    let mut perms = fs::metadata(&f).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&f, perms).unwrap();

    let cleaned = SnapshotMountManager::cleanup_orphaned_mounts_in(t.path()).unwrap();
    assert_eq!(cleaned, 1);
    assert!(!orphan.exists());
}

