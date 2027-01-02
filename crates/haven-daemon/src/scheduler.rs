use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, TimeZone, Utc};
use cron::Schedule as CronSchedule;
use haven_core::model::{BackupJob, RunStatus, Schedule};
use haven_core::platform;
use std::str::FromStr;

fn resolve_local_slot<Tz: TimeZone>(
    tz: &Tz,
    date: NaiveDate,
    hour: u8,
    minute: u8,
) -> Option<DateTime<Utc>> {
    let naive = date.and_hms_opt(hour.min(23) as u32, minute.min(59) as u32, 0)?;
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(early, _) => Some(early.with_timezone(&Utc)),
        LocalResult::None => {
            // DST spring-forward gap: shift forward by 1 hour so the scheduled day still runs.
            let shifted = naive + Duration::hours(1);
            match tz.from_local_datetime(&shifted) {
                LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
                LocalResult::Ambiguous(early, _) => Some(early.with_timezone(&Utc)),
                LocalResult::None => None,
            }
        }
    }
}

/// Determine whether a backup job is currently due using separate `last_scheduled_run_at`,
/// `last_success_at`, and `last_run_at` timestamps so failed or manual runs never suppress
/// scheduled Daily/Weekly slots, plus DST-safe resolution and edge-triggered USB connect (H36, H37).
pub fn is_job_due_at<Tz: TimeZone>(
    job: &BackupJob,
    now_utc: DateTime<Utc>,
    now_local: DateTime<Tz>,
    usb_just_connected: bool,
) -> bool {
    if !job.enabled {
        return false;
    }

    if usb_just_connected {
        return true;
    }

    // Back off after Failed, Warning, or Cancelled runs so the 30s tick loop never thrashes
    // overdue jobs (H36, N10). Cancelled runs back off longer so user cancellation is respected.
    if let Some(last_run) = job.last_run_at {
        let elapsed = now_utc - last_run;
        match job.last_status {
            Some(RunStatus::Failed) | Some(RunStatus::Warning)
                if elapsed < Duration::minutes(5) =>
            {
                return false;
            }
            Some(RunStatus::Cancelled) if elapsed < Duration::minutes(30) => {
                return false;
            }
            _ => {}
        }
    }

    let tz = now_local.timezone();
    let today = now_local.date_naive();

    match &job.schedule {
        Schedule::Manual => false,
        Schedule::Interval { every_minutes } => {
            let mins = (*every_minutes).max(1) as i64;
            let anchor = job.last_scheduled_run_at.or(job.last_success_at);
            match anchor {
                None => true,
                Some(last) => now_utc - last >= Duration::minutes(mins),
            }
        }
        Schedule::Daily { hour, minute } => {
            let today_slot = resolve_local_slot(&tz, today, *hour, *minute);
            if let Some(slot_utc) = today_slot {
                if now_utc >= slot_utc
                    && job
                        .last_scheduled_run_at
                        .map(|l| l < slot_utc)
                        .unwrap_or(true)
                {
                    return true;
                }
            }
            if job.catch_up_missed {
                if let Some(yday) = today.pred_opt() {
                    if let Some(yday_slot) = resolve_local_slot(&tz, yday, *hour, *minute) {
                        if now_utc >= yday_slot
                            && job
                                .last_scheduled_run_at
                                .map(|l| l < yday_slot)
                                .unwrap_or(job.created_at < yday_slot)
                        {
                            return true;
                        }
                    }
                }
            }
            false
        }
        Schedule::Weekly { days, hour, minute } => {
            for delta in 0..=7i64 {
                let Some(date) = today.checked_sub_signed(Duration::days(delta)) else {
                    continue;
                };
                let weekday = date.weekday().num_days_from_monday() as u8;
                if !days.contains(&weekday) {
                    continue;
                }
                let Some(slot_utc) = resolve_local_slot(&tz, date, *hour, *minute) else {
                    continue;
                };
                if slot_utc > now_utc {
                    continue;
                }
                if delta == 0 {
                    return job
                        .last_scheduled_run_at
                        .map(|l| l < slot_utc)
                        .unwrap_or(true);
                }
                if job.catch_up_missed {
                    return job
                        .last_scheduled_run_at
                        .map(|l| l < slot_utc)
                        .unwrap_or(job.created_at < slot_utc);
                }
                return false;
            }
            false
        }
        Schedule::Cron { expression } => {
            let Ok(sched) = CronSchedule::from_str(expression) else {
                return false;
            };
            let anchor = job
                .last_scheduled_run_at
                .or(job.last_success_at)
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;
    use haven_core::model::StorageTarget;

    fn mk_job(schedule: Schedule) -> BackupJob {
        let mut j = BackupJob::new(
            "Sched",
            vec!["/tmp/src".into()],
            StorageTarget::Local {
                path: "/tmp/repo".into(),
                usb_volume_label: None,
                trigger_on_connect: false,
            },
        );
        j.schedule = schedule;
        j.created_at = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        j
    }

    #[test]
    fn failed_morning_run_does_not_block_evening_daily_slot() {
        let mut job = mk_job(Schedule::Daily { hour: 20, minute: 0 });
        job.catch_up_missed = false;
        let morning = Utc.with_ymd_and_hms(2026, 6, 10, 8, 0, 0).unwrap();
        job.last_run_at = Some(morning);
        job.last_status = Some(RunStatus::Failed);
        // last_scheduled_run_at stays None!

        let evening_utc = Utc.with_ymd_and_hms(2026, 6, 10, 20, 5, 0).unwrap();
        assert!(is_job_due_at(&job, evening_utc, evening_utc, false));
    }

    #[test]
    fn manual_early_run_does_not_block_scheduled_daily_slot() {
        let mut job = mk_job(Schedule::Daily { hour: 20, minute: 0 });
        job.catch_up_missed = false;
        let manual_noon = Utc.with_ymd_and_hms(2026, 6, 10, 12, 0, 0).unwrap();
        job.last_run_at = Some(manual_noon);
        job.last_success_at = Some(manual_noon);
        job.last_status = Some(RunStatus::Success);
        // Manual run does not update last_scheduled_run_at.

        let evening_utc = Utc.with_ymd_and_hms(2026, 6, 10, 20, 1, 0).unwrap();
        assert!(is_job_due_at(&job, evening_utc, evening_utc, false));

        // Once scheduled run succeeds at 20:01, it does NOT fire again that day.
        job.last_scheduled_run_at = Some(evening_utc);
        let later_utc = Utc.with_ymd_and_hms(2026, 6, 10, 22, 0, 0).unwrap();
        assert!(!is_job_due_at(&job, later_utc, later_utc, false));
    }

    #[test]
    fn missed_weekly_day_catches_up_when_enabled() {
        // 2026-06-10 is a Wednesday (num_days_from_monday = 2); Monday is 0.
        let mut job = mk_job(Schedule::Weekly {
            days: vec![0],
            hour: 9,
            minute: 0,
        });
        job.catch_up_missed = true;
        job.last_scheduled_run_at = Some(Utc.with_ymd_and_hms(2026, 6, 1, 9, 5, 0).unwrap());

        let wed_utc = Utc.with_ymd_and_hms(2026, 6, 10, 14, 0, 0).unwrap();
        assert!(is_job_due_at(&job, wed_utc, wed_utc, false));

        job.catch_up_missed = false;
        assert!(!is_job_due_at(&job, wed_utc, wed_utc, false));
    }

    #[test]
    fn dst_offset_and_usb_edge_trigger_behave_accurately() {
        let mut job = mk_job(Schedule::Daily { hour: 2, minute: 30 });
        job.catch_up_missed = false;
        let plus2 = FixedOffset::east_opt(2 * 3600).unwrap();
        let before_local = plus2.with_ymd_and_hms(2026, 6, 10, 2, 29, 0).unwrap();
        let after_local = plus2.with_ymd_and_hms(2026, 6, 10, 2, 31, 0).unwrap();
        assert!(!is_job_due_at(
            &job,
            before_local.with_timezone(&Utc),
            before_local,
            false
        ));
        assert!(is_job_due_at(
            &job,
            after_local.with_timezone(&Utc),
            after_local,
            false
        ));

        // Manual schedule never fires when USB stays attached (false), only on connect edge (true).
        let mut usb_job = mk_job(Schedule::Manual);
        usb_job.last_run_at = None;
        let now = Utc.with_ymd_and_hms(2026, 6, 10, 10, 0, 0).unwrap();
        assert!(!is_job_due_at(&usb_job, now, now, false));
        assert!(is_job_due_at(&usb_job, now, now, true));
    }
}
