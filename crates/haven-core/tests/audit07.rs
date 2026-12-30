use haven_core::{db::HavenDb, disks::*, engine::*, model::*};
use std::{fs, path::Path, time::Duration};
use tempfile::tempdir;
fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn job(p: &Path) -> BackupJob {
    let mut j = BackupJob::new(
        "Review",
        vec![path(&p.join("src"))],
        StorageTarget::Local {
            path: path(&p.join("repo")),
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
async fn first(p: &Path) -> (BackupJob, Snapshot) {
    fs::create_dir(p.join("src")).unwrap();
    fs::write(p.join("src/data"), b"abc").unwrap();
    let j = job(p);
    let snap = run_backup(&j, RunControl::new(), None).await.unwrap();
    assert_eq!(snap.total_files, 1);
    (j, snap)
}
fn image(p: &Path, pass: &str) -> DiskImageRequest {
    let source = p.join("fake.img");
    fs::write(&source, b"synthetic disk data").unwrap();
    DiskImageRequest {
        source_device: path(&source),
        destination_dir: path(&p.join("repo")),
        passphrase: pass.into(),
        compression_level: 3,
        skip_zero_blocks: true,
        use_vss: false,
    }
}
fn check_image(p: &Path, req: &DiskImageRequest, id: String) {
    let out = p.join("out.img");
    restore_disk_image(&DiskImageRestoreRequest {
        repository_dir: req.destination_dir.clone(),
        image_id: id,
        target_device: path(&out),
        passphrase: req.passphrase.clone(),
        confirm_target_serial: String::new(),
    })
    .unwrap();
    assert_eq!(fs::read(out).unwrap(), b"synthetic disk data");
}
async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await
}
fn only(p: impl AsRef<Path>) -> std::path::PathBuf {
    let files: Vec<_> = fs::read_dir(p)
        .unwrap()
        .map(|x| x.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    files[0].clone()
}
fn local(p: &Path) -> StorageTarget {
    StorageTarget::Local {
        path: path(p),
        usb_volume_label: None,
        trigger_on_connect: false,
    }
}
async fn roundtrip(j: &BackupJob, s: &Snapshot, p: &Path, bytes: &[u8]) {
    restore_snapshot(
        j,
        &RestoreRequest {
            job_id: j.id.clone(),
            snapshot_id: s.id.clone(),
            paths: vec![],
            destination: path(&p.join("out")),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(fs::read(p.join("out/src/data")).unwrap(), bytes);
}
#[tokio::test]
async fn empty_target_is_not_a_verified_backup() {
    let t = tempdir().unwrap();
    if let Ok(v) = verify_repository(&job(t.path())).await {
        assert!(
            !v.ok,
            "empty={} checked={}",
            v.empty_repository, v.snapshots_checked
        );
    }
}
#[tokio::test]
async fn corrupt_present_pack_full() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    settle().await;
    fs::write(only(p.join("repo/packs")), b"broken").unwrap();
    j.backup_mode = BackupMode::Full;
    if let Ok(s) = run_backup(&j, RunControl::new(), None).await {
        if s.partial_errors.is_empty() {
            roundtrip(&j, &s, p, b"abc").await;
        }
    }
}
#[tokio::test]
async fn corrupted_replica_must_not_be_confirmed() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    settle().await;
    j.replication_target = Some(local(&p.join("copy")));
    assert!(
        run_backup(&j, RunControl::new(), None)
            .await
            .unwrap()
            .replicated
    );
    settle().await;
    fs::write(only(p.join("copy/packs")), b"broken").unwrap();
    let s = run_backup(&j, RunControl::new(), None).await.unwrap();
    if s.replicated {
        j.target = local(&p.join("copy"));
        roundtrip(&j, &s, p, b"abc").await;
    }
}
#[tokio::test]
async fn preserve_last_good_when_latest_pack_missing() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, old) = first(p).await;
    settle().await;
    let a = only(p.join("repo/packs"));
    fs::write(p.join("src/data"), b"second longer").unwrap();
    j.retention.keep_last = 1;
    j.retention.keep_daily = 0;
    j.retention.keep_weekly = 0;
    j.retention.keep_monthly = 0;
    j.retention.keep_yearly = 0;
    run_backup(&j, RunControl::new(), None).await.unwrap();
    settle().await;
    let b = fs::read_dir(p.join("repo/packs"))
        .unwrap()
        .map(|x| x.unwrap().path())
        .find(|x| x != &a)
        .unwrap();
    fs::rename(b, p.join("offline")).unwrap();
    assert!(!verify_repository(&j).await.unwrap().ok);
    roundtrip(&j, &old, p, b"abc").await;
    let report = prune_repository(&j).await;
    println!("prune={report:?}, old pack still there={}", a.exists());
    roundtrip(&j, &old, p, b"abc").await;
}
#[tokio::test]
async fn preserve_unindexed_data_when_manifests_absent() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, s) = first(p).await;
    settle().await;
    fs::rename(p.join("repo/snapshots"), p.join("unavailable")).unwrap();
    let _ = prune_repository(&j).await;
    fs::rename(p.join("unavailable"), p.join("repo/snapshots")).unwrap();
    roundtrip(&j, &s, p, b"abc").await;
}
#[tokio::test]
async fn same_mtime_and_size() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, s) = first(p).await;
    settle().await;
    let f = p.join("src/data");
    let m = fs::metadata(&f).unwrap().modified().unwrap();
    let db = HavenDb::open(p.join("cache.db")).unwrap();
    db.save_file_cache(&j.id, &s.files).unwrap();
    let cache = db.load_file_cache(&j.id).unwrap();
    fs::write(&f, b"xyz").unwrap();
    fs::File::options()
        .write(true)
        .open(&f)
        .unwrap()
        .set_modified(m)
        .unwrap();
    let next = run_backup_with_context(
        &j,
        BackupContext {
            file_cache: Some(&cache),
            previous_snapshots: &[SnapshotSummary::from(&s)],
        },
        RunControl::new(),
        None,
    )
    .await
    .unwrap();
    println!("Verify ok={}", verify_repository(&j).await.unwrap().ok);
    roundtrip(&j, &next, p, b"xyz").await;
}
#[tokio::test]
async fn foreign_job_delete_is_blocked() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, s) = first(p).await;
    settle().await;
    let other = job(p);
    assert_ne!(j.id, other.id);
    let _ = delete_snapshot(&other, &s.id).await;
    assert!(load_snapshot(&j, &s.id).await.is_ok());
}
#[tokio::test]
async fn different_jobs_keep_separate_cache() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, mut s) = first(p).await;
    let db = HavenDb::open(p.join("cache.db")).unwrap();
    db.cache_snapshot(&s).unwrap();
    let other = job(p);
    s.job_id = other.id.clone();
    db.replace_cached_snapshots(&other.id, &[s]).unwrap();
    assert_eq!(db.list_cached_snapshots(Some(&j.id)).unwrap().len(), 1);
}
#[test]
fn corrupted_image_piece() {
    let t = tempdir().unwrap();
    let p = t.path();
    let r = image(p, "");
    create_disk_image(&r).unwrap();
    fs::write(only(only(p.join("repo/image_chunks"))), b"broken").unwrap();
    if let Ok(s) = create_disk_image(&r) {
        check_image(p, &r, s.image_id);
    }
}
#[tokio::test]
async fn reverse_replica_overlap() {
    let t = tempdir().unwrap();
    let p = t.path();
    let mut j = job(p);
    j.target = local(&p.join("copy/main"));
    j.replication_target = Some(local(&p.join("copy")));
    assert!(validate_target_source_overlap(&j).is_err());
}
#[tokio::test]
async fn valid_multi_pack_restore() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    let j = job(p);
    let mut data = vec![0u8; 19 * 1024 * 1024];
    let mut x = 13u32;
    for b in &mut data {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b = x as u8;
    }
    fs::write(p.join("src/data"), &data).unwrap();
    let s = run_backup(&j, RunControl::new(), None).await.unwrap();
    assert!(fs::read_dir(p.join("repo/packs")).unwrap().count() > 1);
    assert!(verify_repository(&j).await.unwrap().ok);
    roundtrip(&j, &s, p, &data).await;
}
#[tokio::test]
async fn wrong_passphrase_does_not_change_header() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    fs::write(p.join("src/data"), b"abc").unwrap();
    let mut j = job(p);
    j.encryption_enabled = true;
    j.passphrase = Some("test1".into());
    let s = run_backup(&j, RunControl::new(), None).await.unwrap();
    settle().await;
    let h = fs::read(p.join("repo/repo.json")).unwrap();
    j.passphrase = Some("other".into());
    assert!(run_backup(&j, RunControl::new(), None).await.is_err());
    assert_eq!(fs::read(p.join("repo/repo.json")).unwrap(), h);
    j.passphrase = Some("test1".into());
    roundtrip(&j, &s, p, b"abc").await;
}
#[cfg(windows)]
#[tokio::test]
async fn failed_manifest_delete_must_keep_blocks() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, old) = first(p).await;
    settle().await;
    let manifest = only(p.join("repo/snapshots"));
    let a = only(p.join("repo/packs"));
    fs::write(p.join("src/data"), b"second longer").unwrap();
    j.retention.keep_last = 1;
    j.retention.keep_daily = 0;
    j.retention.keep_weekly = 0;
    j.retention.keep_monthly = 0;
    j.retention.keep_yearly = 0;
    run_backup(&j, RunControl::new(), None).await.unwrap();
    settle().await;
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(manifest)
        .unwrap();
    let r = prune_repository(&j).await;
    drop(guard);
    println!("prune={r:?}, old pack still there={}", a.exists());
    roundtrip(&j, &old, p, b"abc").await;
}
#[tokio::test]
async fn dry_run_missing_pack() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, s) = first(p).await;
    settle().await;
    let db = HavenDb::open(p.join("cache.db")).unwrap();
    db.save_file_cache(&j.id, &s.files).unwrap();
    let c = db.load_file_cache(&j.id).unwrap();
    fs::rename(only(p.join("repo/packs")), p.join("offline")).unwrap();
    let Ok(plan) = dry_run_backup(&j, Some(&c)).await else {
        return;
    };
    let next = run_backup_with_context(
        &j,
        BackupContext {
            file_cache: Some(&c),
            previous_snapshots: &[SnapshotSummary::from(&s)],
        },
        RunControl::new(),
        None,
    )
    .await
    .unwrap();
    assert!(next.new_chunks > 0);
    assert_eq!(plan.estimated_read_bytes, 3);
}
fn legacy(p: &Path) -> (BackupJob, String) {
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixture06_clean");
    for e in walkdir::WalkDir::new(&old) {
        let e = e.unwrap();
        let dest = p.join(e.path().strip_prefix(&old).unwrap());
        if e.file_type().is_dir() {
            fs::create_dir_all(dest).unwrap();
        } else {
            assert!(e.file_type().is_file());
            fs::copy(e.path(), dest).unwrap();
        }
    }
    let db = HavenDb::open(p.join("old.db")).unwrap();
    let mut j = db.list_jobs().unwrap().pop().unwrap();
    let list = db.list_cached_snapshots(Some(&j.id)).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(db.load_file_cache(&j.id).unwrap().len(), 1);
    j.target = local(&p.join("repo"));
    j.sources = vec![path(&p.join("src"))];
    (j, list[0].id.clone())
}
#[tokio::test]
async fn legacy_db_file_and_image() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, id) = legacy(p);
    let s = load_snapshot(&j, &id).await.unwrap();
    roundtrip(&j, &s, p, b"abc").await;
    check_image(
        p,
        &image(p, ""),
        fs::read_to_string(p.join("image-id")).unwrap(),
    );
}
#[tokio::test]
async fn legacy_image_chunk_not_a_file_chunk() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = legacy(p);
    j.backup_mode = BackupMode::Full;
    fs::write(p.join("src/data"), b"synthetic disk data").unwrap();
    if let Ok(s) = run_backup(&j, RunControl::new(), None).await {
        if s.partial_errors.is_empty() {
            roundtrip(&j, &s, p, b"synthetic disk data").await;
        }
    }
}
#[tokio::test]
async fn invalid_legacy_image_schema_preserves_blocks() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _) = legacy(p);
    let mf = only(p.join("repo/images"));
    let orig = fs::read(&mf).unwrap();
    let block = only(only(p.join("repo/chunks")));
    fs::write(&mf, b"{}").unwrap();
    let result = prune_repository(&j).await;
    fs::write(&mf, orig).unwrap();
    assert!(block.exists(), "old image lost its block: {result:?}");
}
#[tokio::test]
async fn partial_snapshot_must_not_replace_last_complete() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, old) = first(p).await;
    settle().await;
    j.retention.keep_last = 1;
    j.retention.keep_daily = 0;
    j.retention.keep_weekly = 0;
    j.retention.keep_monthly = 0;
    j.retention.keep_yearly = 0;
    let mut next = run_backup(&j, RunControl::new(), None).await.unwrap();
    settle().await;
    next.partial_errors.push("Synthetic failed read".into());
    next.files.retain(|f| f.is_dir);
    next.total_files = 0;
    next.total_bytes = 0;
    fs::write(
        p.join(format!("repo/snapshots/{}.snap", next.id)),
        haven_core::chunker::compress_chunk(&serde_json::to_vec(&next).unwrap(), 3, false).unwrap(),
    )
    .unwrap();
    let _ = prune_repository(&j).await;
    roundtrip(&j, &old, p, b"abc").await;
}
#[tokio::test]
async fn import_requires_existing_repo() {
    let t = tempdir().unwrap();
    let p = t.path();
    let j = job(p);
    let result = inspect_existing_repo(&ImportRepositoryRequest {
        name: "Test".into(),
        target: j.target,
        encryption_enabled: false,
        cipher: j.cipher,
        passphrase: None,
    })
    .await;
    println!("directory created={}", p.join("repo").exists());
    assert!(result.is_err() && !p.join("repo").exists());
}
#[tokio::test]
async fn restore_must_check_size_before_overwrite() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, mut s) = first(p).await;
    settle().await;
    let file = s.files.iter_mut().find(|f| !f.is_dir).unwrap();
    file.size += 1;
    fs::write(
        only(p.join("repo/snapshots")),
        haven_core::chunker::compress_chunk(&serde_json::to_vec(&s).unwrap(), 3, false).unwrap(),
    )
    .unwrap();
    assert!(!verify_repository(&j).await.unwrap().ok);
    fs::create_dir_all(p.join("out/src")).unwrap();
    fs::write(p.join("out/src/data"), b"existing").unwrap();
    let result = restore_snapshot(
        &j,
        &RestoreRequest {
            job_id: j.id.clone(),
            snapshot_id: s.id,
            paths: vec![],
            destination: path(&p.join("out")),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await;
    println!("restore={result:?}");
    assert_eq!(fs::read(p.join("out/src/data")).unwrap(), b"existing");
}
#[tokio::test]
async fn daemon_style_cache_unchanged_source() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, s) = first(p).await;
    let db = HavenDb::open(p.join("cache.db")).unwrap();
    db.save_file_cache_with_roots(&j.id, &s.files, &s.source_roots)
        .unwrap();
    let cache = db.load_file_cache(&j.id).unwrap();
    let plan = dry_run_backup(&j, Some(&cache)).await.unwrap();
    assert_eq!(plan.files_skipped_cached, 1);
}
#[tokio::test]
async fn canonical_source_same_mtime_daemon_cache() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    let f = p.join("src/data");
    fs::write(&f, b"abc").unwrap();
    let mut j = job(p);
    j.sources = vec![path(&fs::canonicalize(p.join("src")).unwrap())];
    let s = run_backup(&j, RunControl::new(), None).await.unwrap();
    settle().await;
    let db = HavenDb::open(p.join("cache.db")).unwrap();
    db.save_file_cache_with_roots(&j.id, &s.files, &s.source_roots)
        .unwrap();
    let cache = db.load_file_cache(&j.id).unwrap();
    let m = fs::metadata(&f).unwrap().modified().unwrap();
    fs::write(&f, b"xyz").unwrap();
    fs::File::options()
        .write(true)
        .open(&f)
        .unwrap()
        .set_modified(m)
        .unwrap();
    let next = run_backup_with_context(
        &j,
        BackupContext {
            file_cache: Some(&cache),
            previous_snapshots: &[SnapshotSummary::from(&s)],
        },
        RunControl::new(),
        None,
    )
    .await
    .unwrap();
    roundtrip(&j, &next, p, b"xyz").await;
}
#[tokio::test]
async fn rename_skip_and_overwrite() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, s) = first(p).await;
    fs::create_dir_all(p.join("out/src")).unwrap();
    fs::write(p.join("out/src/data"), b"existing").unwrap();
    let mut req = RestoreRequest {
        job_id: j.id.clone(),
        snapshot_id: s.id.clone(),
        paths: vec![],
        destination: path(&p.join("out")),
        conflict: ConflictStrategy::Skip,
        restore_to_original: false,
    };
    assert_eq!(restore_snapshot(&j, &req).await.unwrap(), 0);
    req.conflict = ConflictStrategy::Rename;
    assert_eq!(restore_snapshot(&j, &req).await.unwrap(), 1);
    assert_eq!(fs::read(p.join("out/src/data")).unwrap(), b"existing");
    assert_eq!(fs::read_dir(p.join("out/src")).unwrap().count(), 2);
    roundtrip(&j, &s, p, b"abc").await;
}
#[tokio::test]
async fn actual_legacy_prune_keeps_old_image() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _) = legacy(p);
    prune_repository(&j).await.unwrap();
    check_image(
        p,
        &image(p, ""),
        fs::read_to_string(p.join("image-id")).unwrap(),
    );
}
