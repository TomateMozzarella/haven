use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};
use tracing::{info, warn};

/// Ring-like coalescing debouncer for Continuous Data Protection (CDP).
/// Coalesces rapid bursts of filesystem writes (e.g. IDE saves, document autosaves)
/// until `debounce_window` of quiet time elapses (or `max_wait` is reached).
#[derive(Debug)]
pub struct CdpDebouncer {
    dirty_paths: HashSet<PathBuf>,
    last_event: Option<Instant>,
    first_event: Option<Instant>,
    debounce_window: Duration,
    max_wait: Duration,
}

impl CdpDebouncer {
    pub fn new(debounce_secs: u64) -> Self {
        let secs = debounce_secs.clamp(15, 300);
        Self {
            dirty_paths: HashSet::new(),
            last_event: None,
            first_event: None,
            debounce_window: Duration::from_secs(secs),
            max_wait: Duration::from_secs((secs * 4).min(900)),
        }
    }

    pub fn record(&mut self, path: PathBuf, now: Instant) {
        self.dirty_paths.insert(path);
        self.last_event = Some(now);
        if self.first_event.is_none() {
            self.first_event = Some(now);
        }
    }

    /// Returns `Some(changed_paths)` when the quiet debounce window (or max_wait cap) has elapsed.
    pub fn poll_ready(&mut self, now: Instant) -> Option<Vec<PathBuf>> {
        if self.dirty_paths.is_empty() {
            return None;
        }
        let quiet_elapsed = self
            .last_event
            .is_some_and(|t| now.saturating_duration_since(t) >= self.debounce_window);
        let max_elapsed = self
            .first_event
            .is_some_and(|t| now.saturating_duration_since(t) >= self.max_wait);
        if quiet_elapsed || max_elapsed {
            self.last_event = None;
            self.first_event = None;
            Some(self.dirty_paths.drain().collect())
        } else {
            None
        }
    }

    pub fn pending_count(&self) -> usize {
        self.dirty_paths.len()
    }
}

/// Active OS filesystem watcher handle for a single CDP job.
/// Dropping or calling `stop()` cleanly tears down the watcher and debounce task.
pub struct CdpWatcherHandle {
    _watcher: RecommendedWatcher,
    stop_signal: Arc<Notify>,
}

impl CdpWatcherHandle {
    pub fn stop(&self) {
        self.stop_signal.notify_waiters();
    }
}

impl Drop for CdpWatcherHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Spawn a lightweight recursive filesystem watcher (Windows `ReadDirectoryChangesW` / Linux `inotify`)
/// that coalesces changes via `CdpDebouncer` and invokes `on_trigger(changed_count)` when ready.
pub fn spawn_cdp_watcher<F>(
    job_id: String,
    sources: Vec<String>,
    debounce_secs: u64,
    on_trigger: F,
) -> crate::error::Result<CdpWatcherHandle>
where
    F: Fn(usize) + Send + Sync + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<PathBuf>();
    let stop_signal = Arc::new(Notify::new());

    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(event) = res {
            match event.kind {
                EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {
                    for path in event.paths {
                        let _ = tx.send(path);
                    }
                }
                _ => {}
            }
        }
    })
    .map_err(|e| crate::error::HavenError::Storage(format!("CDP watcher init failed: {e}")))?;

    let mut watched_count = 0usize;
    for src in &sources {
        let p = PathBuf::from(src);
        if p.exists() {
            if let Err(e) = watcher.watch(&p, RecursiveMode::Recursive) {
                warn!(job_id = %job_id, path = %src, error = %e, "CDP could not watch source");
            } else {
                watched_count += 1;
            }
        }
    }
    info!(
        job_id = %job_id,
        watched_sources = watched_count,
        debounce_secs,
        "CDP real-time filesystem watcher started"
    );

    let stop_clone = Arc::clone(&stop_signal);
    tokio::spawn(async move {
        let mut debouncer = CdpDebouncer::new(debounce_secs);
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                _ = stop_clone.notified() => {
                    break;
                }
                maybe_path = rx.recv() => {
                    match maybe_path {
                        Some(path) => debouncer.record(path, Instant::now()),
                        None => break,
                    }
                }
                _ = tick.tick() => {
                    if let Some(batch) = debouncer.poll_ready(Instant::now()) {
                        on_trigger(batch.len());
                    }
                }
            }
        }
    });

    Ok(CdpWatcherHandle {
        _watcher: watcher,
        stop_signal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debouncer_coalesces_bursts_and_fires_after_quiet_window() {
        let mut d = CdpDebouncer::new(15);
        let t0 = Instant::now();
        d.record(PathBuf::from("src/a.rs"), t0);
        d.record(PathBuf::from("src/a.rs"), t0 + Duration::from_secs(3));
        d.record(PathBuf::from("src/b.rs"), t0 + Duration::from_secs(5));
        assert_eq!(d.pending_count(), 2);

        // Still inside 15s quiet window from t0+5s
        assert!(d.poll_ready(t0 + Duration::from_secs(18)).is_none());

        // Past 15s quiet window (t0 + 21s >= t0 + 5s + 15s) -> fires with 2 deduplicated paths
        let ready = d.poll_ready(t0 + Duration::from_secs(21)).unwrap();
        assert_eq!(ready.len(), 2);
        assert_eq!(d.pending_count(), 0);
    }
}
