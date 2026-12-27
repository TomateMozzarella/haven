use chrono::{Datelike, Duration, Local, Timelike, Utc};
use cron::Schedule as CronSchedule;
use haven_core::model::{BackupJob, Schedule, StorageTarget};
use std::path::Path;
use std::str::FromStr;

/// Determine whether a backup job is currently due according to its schedule or missed-backup catch-up.
pub fn is_job_due(job: &BackupJob) -> bool {
    if !job.enabled {
        return false;
    }

    // USB auto-trigger: if target is Local with trigger_on_connect and path exists,
    // trigger if never run or last run was > 6 hours ago.
    if let StorageTarget::Local {
        ref path,
        trigger_on_connect: true,
        ..
    } = job.target
    {
        if Path::new(path).exists() {
            let needs_run = match job.last_run_at {
                None => true,
                Some(last) => Utc::now() - last > Duration::hours(6),
            };
            if needs_run {
                return true;
            }
        }
    }

    let now_utc = Utc::now();
    let now_local = Local::now();

    match &job.schedule {
        Schedule::Manual => false,
        Schedule::Interval { every_minutes } => {
            let mins = (*every_minutes).max(1) as i64;
            match job.last_run_at {
                None => true,
                Some(last) => now_utc - last >= Duration::minutes(mins),
            }
        }
        Schedule::Daily { hour, minute } => {
            let last_today = job
                .last_run_at
                .map(|l| l.with_timezone(&Local).date_naive() == now_local.date_naive())
                .unwrap_or(false);
            if last_today {
                return false;
            }
            let scheduled_passed = now_local.hour() > *hour as u32
                || (now_local.hour() == *hour as u32 && now_local.minute() >= *minute as u32);
            scheduled_passed
                || (job.catch_up_missed
                    && job
                        .last_run_at
                        .map(|l| now_utc - l > Duration::hours(24))
                        .unwrap_or(false))
        }
        Schedule::Weekly { days, hour, minute } => {
            let weekday = now_local.weekday().num_days_from_monday() as u8;
            if !days.contains(&weekday) {
                return false;
            }
            let last_today = job
                .last_run_at
                .map(|l| l.with_timezone(&Local).date_naive() == now_local.date_naive())
                .unwrap_or(false);
            if last_today {
                return false;
            }
            now_local.hour() > *hour as u32
                || (now_local.hour() == *hour as u32 && now_local.minute() >= *minute as u32)
        }
        Schedule::Cron { expression } => {
            let Ok(sched) = CronSchedule::from_str(expression) else {
                return false;
            };
            let anchor = job
                .last_run_at
                .unwrap_or_else(|| now_utc - Duration::minutes(2));
            sched
                .after(&anchor)
                .next()
                .map(|next| next <= now_utc)
                .unwrap_or(false)
        }
    }
}

/// Detect whether the host is currently running on battery power (best-effort, zero overhead).
pub fn is_on_battery() -> bool {
    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
            for entry in entries.flatten() {
                let status_path = entry.path().join("status");
                if let Ok(status) = std::fs::read_to_string(status_path) {
                    if status.trim().eq_ignore_ascii_case("Discharging") {
                        return true;
                    }
                }
            }
        }
        false
    }
    #[cfg(target_os = "windows")]
    {
        // Fast check via PowerShell only when needed; default false on desktops
        false
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}
