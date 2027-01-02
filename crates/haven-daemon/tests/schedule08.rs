#[allow(dead_code)]
#[path = "../src/scheduler.rs"]
mod scheduler;
use chrono::{Duration, Utc};
use haven_core::model::{BackupJob, RunStatus, Schedule, StorageTarget};
fn check(status: RunStatus) {
    let now = Utc::now();
    let mut j = BackupJob::new(
        "timer",
        vec![],
        StorageTarget::Local {
            path: "test".into(),
            usb_volume_label: None,
            trigger_on_connect: false,
        },
    );
    j.schedule = Schedule::Interval { every_minutes: 60 };
    j.last_scheduled_run_at = Some(now - Duration::hours(2));
    j.last_run_at = Some(now - Duration::seconds(30));
    j.last_status = Some(status);
    assert!(
        !scheduler::is_job_due_at(&j, now, now, false),
        "due again after 30 seconds"
    );
}
#[test]
fn timer08_warning_backoff() {
    check(RunStatus::Warning)
}
#[test]
fn timer08_cancel_backoff() {
    check(RunStatus::Cancelled)
}
#[test]
fn timer08_failure_backoff() {
    check(RunStatus::Failed)
}
