use haven_core::{db::HavenDb, disks::*, engine::*, model::*};
use std::{
    fs,
    path::Path,
    time::{Duration, UNIX_EPOCH},
};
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
#[tokio::test]
async fn missing_source_must_fail() {
    let t = tempdir().unwrap();
    let j = job(t.path());
    assert!(run_backup(&j, RunControl::new(), None).await.is_err());
}
#[tokio::test]
async fn broken_manifest_must_fail_verify() {
    let t = tempdir().unwrap();
    let (j, s) = first(t.path()).await;
    fs::write(
        t.path().join(format!("repo/snapshots/{}.snap", s.id)),
        b"broken",
    )
    .unwrap();
    if let Ok(v) = verify_repository(&j).await {
        assert!(
            !v.ok,
            "ok for {} snapshots, {} chunks",
            v.snapshots_checked, v.chunks_checked
        );
    }
}
#[tokio::test]
async fn broken_manifest_must_protect_packs() {
    let t = tempdir().unwrap();
    let (j, s) = first(t.path()).await;
    let manifest = t.path().join(format!("repo/snapshots/{}.snap", s.id));
    let good = fs::read(&manifest).unwrap();
    fs::write(&manifest, b"broken").unwrap();
    let _ = prune_repository(&j).await;
    fs::write(&manifest, good).unwrap();
    assert!(verify_repository(&j).await.unwrap().ok);
}
#[tokio::test]
async fn job_retention_must_be_isolated() {
    let t = tempdir().unwrap();
    let (j, s) = first(t.path()).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut other = job(t.path());
    other.retention.keep_last = 1;
    other.retention.keep_daily = 0;
    other.retention.keep_weekly = 0;
    other.retention.keep_monthly = 0;
    other.retention.keep_yearly = 0;
    run_backup(&other, RunControl::new(), None).await.unwrap();
    prune_repository(&other).await.unwrap();
    assert!(load_snapshot(&j, &s.id).await.is_ok());
}
#[tokio::test]
async fn same_second_edit_must_survive() {
    let t = tempdir().unwrap();
    let (j, s) = first(t.path()).await;
    let db = HavenDb::open(t.path().join("test.db")).unwrap();
    db.save_file_cache(&j.id, &s.files).unwrap();
    let cache = db.load_file_cache(&j.id).unwrap();
    let f = t.path().join("src/data");
    fs::write(&f, b"xyz").unwrap();
    fs::File::options()
        .write(true)
        .open(&f)
        .unwrap()
        .set_modified(
            UNIX_EPOCH
                + Duration::from_secs(cache["src/data"].modified_unix as u64)
                + Duration::from_millis(777),
        )
        .unwrap();
    let second = run_backup_with_context(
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
    restore_snapshot(
        &j,
        &RestoreRequest {
            job_id: j.id.clone(),
            snapshot_id: second.id,
            paths: vec![],
            destination: path(&t.path().join("out")),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(fs::read(t.path().join("out/src/data")).unwrap(), b"xyz");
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
#[test]
fn second_encrypted_image_must_restore() {
    let t = tempdir().unwrap();
    let req = image(t.path(), "review-only");
    create_disk_image(&req).unwrap();
    let second = create_disk_image(&req).unwrap();
    check_image(t.path(), &req, second.image_id);
}
#[tokio::test]
async fn prune_must_preserve_images() {
    let t = tempdir().unwrap();
    let (j, _) = first(t.path()).await;
    let req = image(t.path(), "");
    let s = create_disk_image(&req).unwrap();
    let _ = prune_repository(&j).await;
    check_image(t.path(), &req, s.image_id);
}
#[tokio::test]
async fn verify_must_be_read_only() {
    let t = tempdir().unwrap();
    let mut j = job(t.path());
    j.encryption_enabled = true;
    j.passphrase = Some("test-only".into());
    let _ = verify_repository(&j).await;
    assert!(!t.path().join("repo/repo.json").exists());
}
#[tokio::test]
async fn missing_pack_must_not_be_reused_by_full() {
    let t = tempdir().unwrap();
    let (mut j, _) = first(t.path()).await;
    let pack = fs::read_dir(t.path().join("repo/packs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::rename(pack, t.path().join("offline.pack")).unwrap();
    j.backup_mode = BackupMode::Full;
    if run_backup(&j, RunControl::new(), None).await.is_ok() {
        assert!(verify_repository(&j).await.unwrap().ok);
    }
}
#[tokio::test]
async fn replica_status_must_survive_reload() {
    let t = tempdir().unwrap();
    let (mut j, _) = first(t.path()).await;
    j.replication_target = Some(StorageTarget::Local {
        path: path(&t.path().join("replica")),
        usb_volume_label: None,
        trigger_on_connect: false,
    });
    let s = run_backup(&j, RunControl::new(), None).await.unwrap();
    assert!(s.replicated);
    assert!(load_snapshot(&j, &s.id).await.unwrap().replicated);
}
#[tokio::test]
async fn all_zero_policy_must_protect_last_copy() {
    let t = tempdir().unwrap();
    let (mut j, s) = first(t.path()).await;
    j.retention.keep_last = 0;
    j.retention.keep_daily = 0;
    j.retention.keep_weekly = 0;
    j.retention.keep_monthly = 0;
    j.retention.keep_yearly = 0;
    let _ = prune_repository(&j).await;
    assert!(load_snapshot(&j, &s.id).await.is_ok());
}
#[tokio::test]
async fn dry_run_must_account_for_periodic_full() {
    let t = tempdir().unwrap();
    let (mut j, s) = first(t.path()).await;
    let db = HavenDb::open(t.path().join("test.db")).unwrap();
    db.save_file_cache(&j.id, &s.files).unwrap();
    let cache = db.load_file_cache(&j.id).unwrap();
    j.backup_mode = BackupMode::Incremental;
    j.full_every_n_runs = 1;
    let preview = dry_run_backup(&j, Some(&cache)).await.unwrap();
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
    assert_eq!(next.backup_mode, BackupMode::Full);
    assert_eq!(preview.estimated_read_bytes, 3);
}
#[tokio::test]
async fn normal_restore_control() {
    let t = tempdir().unwrap();
    let (j, s) = first(t.path()).await;
    restore_snapshot(
        &j,
        &RestoreRequest {
            job_id: j.id.clone(),
            snapshot_id: s.id,
            paths: vec![],
            destination: path(&t.path().join("out")),
            conflict: ConflictStrategy::Skip,
            restore_to_original: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(fs::read(t.path().join("out/src/data")).unwrap(), b"abc");
}
