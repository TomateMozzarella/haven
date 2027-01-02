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
async fn run(j: &BackupJob) -> Snapshot {
    run_backup(j, RunControl::new(), None).await.unwrap()
}
fn write_manifest(p: &Path, s: &Snapshot) {
    fs::write(
        p.join(format!("repo/snapshots/{}.snap", s.id)),
        haven_core::chunker::compress_chunk(&serde_json::to_vec(s).unwrap(), 3, false).unwrap(),
    )
    .unwrap();
}
async fn two(p: &Path) -> (BackupJob, Snapshot, Snapshot, std::path::PathBuf) {
    let (mut j, a) = first(p).await;
    settle().await;
    let old = only(p.join("repo/packs"));
    fs::write(p.join("src/data"), b"second longer").unwrap();
    j.retention.keep_last = 10;
    let b = run(&j).await;
    let newest = fs::read_dir(p.join("repo/packs"))
        .unwrap()
        .map(|x| x.unwrap().path())
        .find(|x| x != &old)
        .unwrap();
    (j, a, b, newest)
}
#[tokio::test]
async fn healthy_replica_survives_corrupt_primary() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    let mut r = j.clone();
    r.target = local(&p.join("copy"));
    j.replication_target = Some(r.target.clone());
    let good = run(&j).await;
    assert!(good.replicated);
    roundtrip(&r, &good, p, b"abc").await;
    fs::write(only(p.join("repo/packs")), b"broken").unwrap();
    let res = run_backup(&j, RunControl::new(), None).await;
    println!(
        "replicated={:?}, secondary after={:?}",
        res.map(|s| s.replicated),
        fs::read(only(p.join("copy/packs")))
    );
    roundtrip(&r, &good, p, b"abc").await;
}
#[tokio::test]
async fn strict_incremental_must_restore() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    j.performance.strict_content_verify = true;
    fs::write(only(p.join("repo/packs")), b"broken").unwrap();
    if let Ok(s) = run_backup(&j, RunControl::new(), None).await {
        if s.partial_errors.is_empty() {
            roundtrip(&j, &s, p, b"abc").await;
        }
    }
}
#[tokio::test]
async fn default_incremental_must_restore() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, s) = first(p).await;
    let db = HavenDb::open(p.join("cache.db")).unwrap();
    db.save_file_cache_with_roots(&j.id, &s.files, &s.source_roots)
        .unwrap();
    let cache = db.load_file_cache(&j.id).unwrap();
    fs::write(only(p.join("repo/packs")), b"broken").unwrap();
    if let Ok(next) = run_backup_with_context(
        &j,
        BackupContext {
            file_cache: Some(&cache),
            previous_snapshots: &[SnapshotSummary::from(&s)],
        },
        RunControl::new(),
        None,
    )
    .await
    {
        println!(
            "type={:?} reused={} original={}",
            next.backup_mode, next.reused_chunks, next.total_bytes
        );
        if next.partial_errors.is_empty() {
            roundtrip(&j, &next, p, b"abc").await;
        }
    }
}
#[cfg(windows)]
#[tokio::test]
async fn temporarily_locked_pack_preserves_latest() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _, b, pack) = two(p).await;
    roundtrip(&j, &b, p, b"second longer").await;
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&pack)
        .unwrap();
    let res = prune_repository(&j).await;
    drop(guard);
    println!("prune={res:?},pack still there={}", pack.exists());
    roundtrip(&j, &b, p, b"second longer").await;
}
#[tokio::test]
async fn preserve_remaining_files_of_damaged_snapshot() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    settle().await;
    let pack = only(p.join("repo/packs"));
    fs::write(p.join("src/unique"), b"only copy").unwrap();
    let b = run(&j).await;
    settle().await;
    fs::write(p.join("src/data"), b"other").unwrap();
    fs::rename(p.join("src/unique"), p.join("elsewhere")).unwrap();
    run(&j).await;
    j.retention.keep_last = 10;
    fs::write(pack, b"broken").unwrap();
    let req = RestoreRequest {
        job_id: j.id.clone(),
        snapshot_id: b.id,
        paths: vec!["src/unique".into()],
        destination: path(&p.join("out")),
        conflict: ConflictStrategy::Overwrite,
        restore_to_original: false,
    };
    assert_eq!(restore_snapshot(&j, &req).await.unwrap(), 1);
    let r = prune_repository(&j).await;
    println!("prune={r:?}");
    assert_eq!(restore_snapshot(&j, &req).await.unwrap(), 1);
}
#[tokio::test]
async fn retain_partial_with_unique_data() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _, mut b, _) = two(p).await;
    b.partial_errors
        .push("one other file was unreadable".into());
    write_manifest(p, &b);
    let r = prune_repository(&j).await;
    println!("prune={r:?}");
    roundtrip(&j, &b, p, b"second longer").await;
}
#[tokio::test]
async fn metadata_totals_must_be_consistent() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, mut s) = first(p).await;
    s.files.retain(|f| f.is_dir);
    assert_eq!(s.total_files, 1);
    write_manifest(p, &s);
    if let Ok(v) = verify_repository(&j).await {
        assert!(
            !v.ok,
            "ok for {} snapshots, {} chunks",
            v.snapshots_checked, v.chunks_checked
        );
    }
}
#[tokio::test]
async fn manifest_id_must_match_inventory_key() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _) = first(p).await;
    fs::rename(
        only(p.join("repo/snapshots")),
        p.join("repo/snapshots/misplaced.snap"),
    )
    .unwrap();
    if let Ok(v) = verify_repository(&j).await {
        assert!(!v.ok);
    }
}
#[tokio::test]
async fn one_unavailable_manifest_must_not_lose_its_pack() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _, b, _) = two(p).await;
    let mf = p.join(format!("repo/snapshots/{}.snap", b.id));
    fs::rename(&mf, p.join("offline")).unwrap();
    let res = prune_repository(&j).await;
    println!("prune={res:?}");
    fs::rename(p.join("offline"), mf).unwrap();
    roundtrip(&j, &b, p, b"second longer").await;
}
#[tokio::test]
async fn no_legacy_image_loss_on_missing_image_directory() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _) = legacy(p);
    let block = only(only(p.join("repo/chunks")));
    fs::rename(p.join("repo/images"), p.join("offline")).unwrap();
    let r = prune_repository(&j).await;
    fs::rename(p.join("offline"), p.join("repo/images")).unwrap();
    assert!(block.exists(), "prune={r:?}");
}
#[tokio::test]
async fn missing_pack_recovery_allows_later_maintenance() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    fs::rename(only(p.join("repo/packs")), p.join("offline")).unwrap();
    j.backup_mode = BackupMode::Full;
    let s = run(&j).await;
    roundtrip(&j, &s, p, b"abc").await;
    assert!(verify_repository(&j).await.unwrap().ok);
    prune_repository(&j).await.unwrap();
}
#[tokio::test]
async fn foreign_only_view_must_not_prune() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    j.sources.clear();
    j.id = "imported".into();
    assert!(prune_repository(&j).await.is_err());
}
#[tokio::test]
async fn cancelled_job_no_manifest() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _) = first(p).await;
    let c = RunControl::new();
    c.cancel();
    assert!(run_backup(&j, c, None).await.is_err());
    assert_eq!(list_repo_snapshots(&j).await.unwrap().len(), 1);
}
#[tokio::test]
async fn legitimate_empty_directory() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    let j = job(p);
    let s = run(&j).await;
    assert_eq!(s.total_files, 0);
    assert!(verify_repository(&j).await.unwrap().ok);
    roundtrip_dir(&j, &s, p).await;
}
async fn roundtrip_dir(j: &BackupJob, s: &Snapshot, p: &Path) {
    let req = RestoreRequest {
        job_id: j.id.clone(),
        snapshot_id: s.id.clone(),
        paths: vec![],
        destination: path(&p.join("out")),
        conflict: ConflictStrategy::Overwrite,
        restore_to_original: false,
    };
    restore_snapshot(j, &req).await.unwrap();
    assert!(p.join("out/src").is_dir());
}
#[tokio::test]
async fn full_heal_then_verify_and_restore() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, a) = first(p).await;
    fs::write(only(p.join("repo/packs")), b"broken").unwrap();
    j.backup_mode = BackupMode::Full;
    let b = run(&j).await;
    roundtrip(&j, &a, p, b"abc").await;
    roundtrip(&j, &b, p, b"abc").await;
    assert!(verify_repository(&j).await.unwrap().ok);
}
#[test]
fn encrypted_image_heal_and_restore_both() {
    let t = tempdir().unwrap();
    let p = t.path();
    let req = image(p, "test-only");
    let a = create_disk_image(&req).unwrap();
    fs::write(only(only(p.join("repo/image_chunks"))), b"broken").unwrap();
    let b = create_disk_image(&req).unwrap();
    check_image(p, &req, a.image_id);
    check_image(p, &req, b.image_id);
}
#[cfg(windows)]
#[tokio::test]
async fn real_source_read_failure_not_clean() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, old) = first(p).await;
    j.backup_mode = BackupMode::Full;
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(p.join("src/data"))
        .unwrap();
    let res = run_backup(&j, RunControl::new(), None).await;
    drop(guard);
    if let Ok(s) = res {
        assert!(!s.partial_errors.is_empty());
        println!(
            "partial={} verify ok={}",
            s.partial_errors.len(),
            verify_repository(&j).await.unwrap().ok
        );
    }
    let _ = prune_repository(&j).await;
    roundtrip(&j, &old, p, b"abc").await;
}
#[cfg(windows)]
#[tokio::test]
async fn real_partial_with_recoverable_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    j.retention.keep_last = 10;
    j.backup_mode = BackupMode::Full;
    fs::write(p.join("src/unique"), b"new file").unwrap();
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(p.join("src/data"))
        .unwrap();
    let res = run_backup(&j, RunControl::new(), None).await;
    drop(guard);
    let Ok(s) = res else { return };
    assert!(!s.partial_errors.is_empty());
    let req = RestoreRequest {
        job_id: j.id.clone(),
        snapshot_id: s.id,
        paths: vec!["src/unique".into()],
        destination: path(&p.join("out")),
        conflict: ConflictStrategy::Overwrite,
        restore_to_original: false,
    };
    assert_eq!(restore_snapshot(&j, &req).await.unwrap(), 1);
    let r = prune_repository(&j).await;
    println!("partial={} prune={r:?}", s.partial_errors.len());
    assert_eq!(restore_snapshot(&j, &req).await.unwrap(), 1);
}
#[tokio::test]
async fn full_must_preserve_existing_replica_on_unrelated_corruption() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    fs::write(p.join("src/a"), b"first").unwrap();
    fs::write(p.join("src/b"), b"other").unwrap();
    let mut j = job(p);
    j.backup_mode = BackupMode::Full;
    j.replication_target = Some(local(&p.join("copy")));
    let mut r = j.clone();
    r.target = local(&p.join("copy"));
    let s = run(&j).await;
    assert!(s.replicated);
    assert!(verify_repository(&r).await.unwrap().ok);
    let pack = only(p.join("repo/packs"));
    let mut bytes = fs::read(&pack).unwrap();
    bytes[0] ^= 1;
    fs::write(&pack, bytes).unwrap();
    let index = only(p.join("repo/index"));
    let v: serde_json::Value = serde_json::from_slice(
        &haven_core::chunker::decompress_chunk(&fs::read(index).unwrap()).unwrap(),
    )
    .unwrap();
    let broken = v["entries"][0]["hash"].as_str().unwrap();
    let first = s
        .files
        .iter()
        .find(|f| f.chunks.iter().any(|h| h == broken))
        .unwrap();
    fs::rename(p.join(&first.path), p.join("no-longer-present")).unwrap();
    let next = run_backup(&j, RunControl::new(), None).await;
    println!("new flag={:?}", next.map(|s| s.replicated));
    assert!(verify_repository(&r).await.unwrap().ok);
}
#[tokio::test]
async fn healthy_repack_keeps_bytes() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    for name in ["data", "b", "c", "d", "e"] {
        fs::write(p.join("src").join(name), name.as_bytes()).unwrap();
    }
    let mut j = job(p);
    j.retention.keep_last = 1;
    j.retention.keep_daily = 0;
    j.retention.keep_weekly = 0;
    j.retention.keep_monthly = 0;
    j.retention.keep_yearly = 0;
    run(&j).await;
    settle().await;
    for name in ["b", "c", "d", "e"] {
        fs::rename(p.join("src").join(name), p.join(name)).unwrap();
    }
    let s = run(&j).await;
    let report = prune_repository(&j).await.unwrap();
    assert_eq!(report.snapshots_removed, 1);
    assert!(report.deletion_errors.is_empty());
    roundtrip(&j, &s, p, b"data").await;
}
#[tokio::test]
async fn paused_then_resumed() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _) = first(p).await;
    let c = RunControl::new();
    c.pause();
    let fut = run_backup(&j, c.clone(), None);
    tokio::pin!(fut);
    assert!(tokio::time::timeout(Duration::from_millis(250), &mut fut)
        .await
        .is_err());
    c.resume();
    let s = tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .unwrap()
        .unwrap();
    roundtrip(&j, &s, p, b"abc").await;
}
#[tokio::test]
async fn snapshot_without_matching_job_not_success_for_that_job() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (a, _) = first(p).await;
    let b = job(p);
    assert_ne!(a.id, b.id);
    let result = verify_repository(&b).await;
    if let Ok(v) = result {
        assert!(
            !v.ok,
            "job {} reports {} snapshots from another job",
            v.job_id, v.snapshots_checked
        );
    }
}
#[tokio::test]
async fn append_only_covers_replica() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = first(p).await;
    j.append_only = true;
    j.replication_target = Some(local(&p.join("copy")));
    let s = run(&j).await;
    assert!(s.replicated);
    let mut r = j.clone();
    r.append_only = false;
    r.target = local(&p.join("copy"));
    r.replication_target = None;
    let _ = delete_snapshot(&r, &s.id).await;
    assert!(load_snapshot(&r, &s.id).await.is_ok());
}
#[tokio::test]
async fn imported_view_leaves_data_untouched() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _, b, pack) = two(p).await;
    fs::rename(
        p.join(format!("repo/snapshots/{}.snap", b.id)),
        p.join("offline"),
    )
    .unwrap();
    j.sources.clear();
    j.id = "imported".into();
    j.enabled = false;
    let result = prune_repository(&j).await;
    assert!(pack.exists(), "import view changed repository: {result:?}");
}
#[tokio::test]
async fn cancelled_during_pause_releases_lock() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, _) = first(p).await;
    let c = RunControl::new();
    c.pause();
    let fut = run_backup(&j, c.clone(), None);
    tokio::pin!(fut);
    assert!(tokio::time::timeout(Duration::from_millis(250), &mut fut)
        .await
        .is_err());
    c.cancel();
    assert!(tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .unwrap()
        .is_err());
    assert_eq!(list_repo_snapshots(&j).await.unwrap().len(), 1);
    prune_repository(&j).await.unwrap();
}
#[tokio::test]
async fn wrong_password_dry_run_must_warn() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    fs::write(p.join("src/data"), b"abc").unwrap();
    let mut j = job(p);
    j.encryption_enabled = true;
    j.passphrase = Some("test1".into());
    run(&j).await;
    j.passphrase = Some("test2".into());
    let preview = dry_run_backup(&j, None).await;
    assert!(run_backup(&j, RunControl::new(), None).await.is_err());
    assert!(
        preview.is_err(),
        "preview accepted wrong password: {preview:?}"
    );
}
#[tokio::test]
async fn encrypted_replica_still_restores_after_clean_incremental() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("src")).unwrap();
    fs::write(p.join("src/data"), b"abc").unwrap();
    let mut j = job(p);
    j.encryption_enabled = true;
    j.passphrase = Some("example".into());
    j.replication_target = Some(local(&p.join("copy")));
    let old = run(&j).await;
    fs::write(p.join("src/data"), b"changed content").unwrap();
    let new = run(&j).await;
    assert!(old.replicated && new.replicated);
    j.target = j.replication_target.take().unwrap();
    roundtrip(&j, &old, p, b"abc").await;
    roundtrip(&j, &new, p, b"changed content").await;
}
#[tokio::test]
async fn valid_legacy_and_new_file_of_same_content() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (mut j, _) = legacy(p);
    j.backup_mode = BackupMode::Full;
    fs::write(p.join("src/data"), b"synthetic disk data").unwrap();
    let s = run(&j).await;
    prune_repository(&j).await.unwrap();
    roundtrip(&j, &s, p, b"synthetic disk data").await;
    check_image(
        p,
        &image(p, ""),
        fs::read_to_string(p.join("image-id")).unwrap(),
    );
}
#[tokio::test]
async fn only_partial_must_not_look_complete() {
    let t = tempdir().unwrap();
    let p = t.path();
    let (j, mut s) = first(p).await;
    s.partial_errors.push("one missing input".into());
    write_manifest(p, &s);
    if let Ok(v) = verify_repository(&j).await {
        assert!(!v.ok, "partial status is not reflected in verify: {v:?}");
    }
}
