use chrono::{Datelike, Duration, Local, Timelike, Utc};
use cron::Schedule as CronSchedule;
use haven_core::model::{BackupJob, Schedule, StorageTarget};
use haven_core::platform;
use std::str::FromStr;

/// Determine whether a backup job is currently due according to its schedule, USB volume ID, or missed-backup catch-up.
pub fn is_job_due(job: &BackupJob) -> bool {
    if !job.enabled {
        return false;
    }

    // USB auto-trigger: resolve drive by volume label/serial OR configured path so drive-letter changes still trigger.
    if let StorageTarget::Local {
        ref path,
        ref usb_volume_label,
        trigger_on_connect: true,
    } = job.target
    {
        if platform::resolve_usb_target_path(path, usb_volume_label.as_deref()).is_some() {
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

/// Detect whether the host is currently running on battery power.
pub fn is_on_battery() -> bool {
    platform::is_on_battery()
}

/// Detect whether the host is currently on a metered network connection.
pub fn is_metered_connection() -> bool {
    platform::is_metered_connection()
}
