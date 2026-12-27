import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  Activity,
  Archive,
  BarChart3,
  CheckCircle2,
  Download,
  Edit3,
  FileText,
  FolderArchive,
  HardDrive,
  HelpCircle,
  LayoutDashboard,
  Lock,
  MoreHorizontal,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Settings as SettingsIcon,
  ShieldCheck,
  Sparkles,
  Square,
  Trash2,
  Upload,
} from "lucide-react";
import type {
  AppSettings,
  BackupJob,
  BackupProgress,
  ConflictStrategy,
  DaemonStatusInfo,
  DashboardStats,
  LogEntry,
  Snapshot,
  SnapshotSummary,
  UpdateInfo,
} from "./types";
import { havenApi, isTauriRuntime } from "./lib/ipc";
import {
  formatBytes,
  formatDateTime,
  formatDuration,
  formatSpeed,
  formatUptime,
  targetLabel,
} from "./lib/format";
import {
  ButtonToProgress,
  HoldToConfirm,
  MagneticButton,
  OriginAwareMenu,
  type ProgressButtonState,
  SearchExpand,
  SkeletonHandoff,
  TabPillGlide,
  ToggleSquash,
  VelocityTilt,
} from "./components/interactions";
import { JobEditorModal } from "./components/JobEditorModal";
import { RestoreModal } from "./components/RestoreModal";
import { HelpAboutModal } from "./components/HelpAboutModal";

type NavTab = "overview" | "jobs" | "snapshots" | "stats" | "logs" | "settings";

export function App() {
  const [nav, setNav] = useState<NavTab>("overview");
  const [loading, setLoading] = useState(true);
  const [daemonStatus, setDaemonStatus] = useState<DaemonStatusInfo | null>(null);
  const [jobs, setJobs] = useState<BackupJob[]>([]);
  const [snapshots, setSnapshots] = useState<SnapshotSummary[]>([]);
  const [stats, setStats] = useState<DashboardStats | null>(null);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [progressByJob, setProgressByJob] = useState<Record<string, BackupProgress>>({});
  const [btnStates, setBtnStates] = useState<Record<string, ProgressButtonState>>({});

  // UI search & modal state
  const [jobQuery, setJobQuery] = useState("");
  const [logQuery, setLogQuery] = useState("");
  const [fileQuery, setFileQuery] = useState("");
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingJob, setEditingJob] = useState<BackupJob | null>(null);
  const [deleteTargetJobId, setDeleteTargetJobId] = useState<string | null>(null);
  const [aboutOpen, setAboutOpen] = useState(false);

  // Snapshot inspector & restore state
  const [selectedSnap, setSelectedSnap] = useState<SnapshotSummary | null>(null);
  const [inspectedSnap, setInspectedSnap] = useState<Snapshot | null>(null);
  const [loadingSnap, setLoadingSnap] = useState(false);
  const [selectedFiles, setSelectedFiles] = useState<string[]>([]);
  const [restoreOpen, setRestoreOpen] = useState(false);

  // Settings export/import & updater state
  const [exportPassphrase, setExportPassphrase] = useState("");
  const [exportIncludeSecrets, setExportIncludeSecrets] = useState(false);
  const [updateBtnState, setUpdateBtnState] = useState<ProgressButtonState>("idle");
  const [toast, setToast] = useState<{ kind: "ok" | "err"; text: string } | null>(null);

  const reducedMotion = settings?.reduced_motion ?? false;

  const notify = useCallback((text: string, kind: "ok" | "err" = "ok") => {
    setToast({ kind, text });
    setTimeout(() => setToast((cur) => (cur?.text === text ? null : cur)), 4200);
  }, []);

  const refreshAll = useCallback(async () => {
    try {
      await havenApi.ensureDaemon();
      const [st, jb, sn, dash, lg, cfg] = await Promise.all([
        havenApi.status(),
        havenApi.listJobs(),
        havenApi.listSnapshots(),
        havenApi.getStats(),
        havenApi.listLogs(150),
        havenApi.getSettings(),
      ]);
      setDaemonStatus(st);
      setJobs(jb);
      setSnapshots(sn);
      setStats(dash);
      setLogs(lg);
      setSettings(cfg);
      if (st.update_info) setUpdateInfo(st.update_info);
    } catch (e) {
      notify(e instanceof Error ? e.message : "Daemon nicht erreichbar", "err");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    refreshAll();
    const timer = setInterval(() => {
      havenApi.status().then(setDaemonStatus).catch(() => {});
    }, 8000);
    return () => clearInterval(timer);
  }, [refreshAll]);

  // Apply light/dark theme class on <html>
  useEffect(() => {
    const root = document.documentElement;
    if (settings?.theme === "light") {
      root.classList.remove("dark");
      root.classList.add("light");
    } else {
      root.classList.remove("light");
      root.classList.add("dark");
    }
  }, [settings?.theme]);

  // Subscribe to real-time daemon IPC events
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    havenApi
      .subscribeEvents((evt) => {
        if (evt.event === "progress") {
          const p = evt.payload as BackupProgress;
          setProgressByJob((prev) => ({ ...prev, [p.job_id]: p }));
          setBtnStates((prev) => ({ ...prev, [p.job_id]: "running" }));
        } else if (evt.event === "job_finished") {
          const fin = evt.payload as { job_id: string; job_name: string; status: string; message: string };
          setProgressByJob((prev) => {
            const next = { ...prev };
            delete next[fin.job_id];
            return next;
          });
          setBtnStates((prev) => ({ ...prev, [fin.job_id]: "done" }));
          setTimeout(() => setBtnStates((prev) => ({ ...prev, [fin.job_id]: "idle" })), 2600);
          notify(`${fin.job_name}: ${fin.message}`, fin.status === "failed" ? "err" : "ok");
          refreshAll();
        } else if (evt.event === "update_available") {
          setUpdateInfo(evt.payload as UpdateInfo);
        }
      })
      .then((fn) => {
        unlisten = fn;
      });
    return () => {
      unlisten?.();
    };
  }, [notify, refreshAll]);

  const handleRunBackup = async (job: BackupJob) => {
    setBtnStates((p) => ({ ...p, [job.id]: "running" }));
    try {
      await havenApi.runBackup(job.id);
      if (!isTauriRuntime()) {
        // Simulate smooth progress in standalone browser preview
        let pct = 12;
        const iv = setInterval(() => {
          pct += 22;
          if (pct >= 100) {
            clearInterval(iv);
            setProgressByJob((prev) => {
              const next = { ...prev };
              delete next[job.id];
              return next;
            });
            setBtnStates((p) => ({ ...p, [job.id]: "done" }));
            notify(`Backup '${job.name}' abgeschlossen`);
            setTimeout(() => setBtnStates((p) => ({ ...p, [job.id]: "idle" })), 2200);
          } else {
            setProgressByJob((prev) => ({
              ...prev,
              [job.id]: {
                job_id: job.id,
                run_id: "preview",
                phase: "backing_up",
                current_file: "Documents/Projekt_2026.zip",
                files_done: Math.round(pct * 12),
                files_total: 1200,
                bytes_done: pct * 10_000_000,
                bytes_total: 1_000_000_000,
                bytes_stored: pct * 1_800_000,
                speed_bps: 194_000_000,
                eta_seconds: Math.max(1, Math.round((100 - pct) / 20)),
                percent: pct,
                paused: false,
              },
            }));
          }
        }, 380);
      } else {
        notify(`Backup '${job.name}' gestartet`);
      }
    } catch (e) {
      setBtnStates((p) => ({ ...p, [job.id]: "idle" }));
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleSaveJob = async (job: BackupJob) => {
    await havenApi.upsertJob(job);
    notify(`Backup-Job '${job.name}' gespeichert`);
    await refreshAll();
  };

  const handleDeleteJob = async (jobId: string) => {
    await havenApi.deleteJob(jobId);
    setDeleteTargetJobId(null);
    notify("Backup-Job gelöscht");
    await refreshAll();
  };

  const handleInspectSnapshot = async (snap: SnapshotSummary) => {
    setSelectedSnap(snap);
    setSelectedFiles([]);
    setLoadingSnap(true);
    try {
      const full = await havenApi.inspectSnapshot(snap.job_id, snap.id);
      setInspectedSnap(full);
    } catch (e) {
      notify(e instanceof Error ? e.message : String(e), "err");
    } finally {
      setLoadingSnap(false);
    }
  };

  const handleRestore = async (destination: string, conflict: ConflictStrategy) => {
    if (!selectedSnap) return;
    const res = await havenApi.restore({
      job_id: selectedSnap.job_id,
      snapshot_id: selectedSnap.id,
      paths: selectedFiles,
      destination,
      conflict,
    });
    notify(`${res.restored_files} Datei(en) erfolgreich nach ${destination} wiederhergestellt`);
  };

  const handleUpdateSetting = async <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => {
    if (!settings) return;
    const next = { ...settings, [key]: value };
    setSettings(next);
    try {
      await havenApi.saveSettings(next);
      notify("Einstellungen gespeichert");
    } catch (e) {
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleCheckUpdates = async () => {
    setUpdateBtnState("running");
    try {
      const info = await havenApi.checkUpdates();
      setUpdateInfo(info);
      setUpdateBtnState("done");
      notify(
        info.update_available
          ? `Neue Version v${info.latest_version} verfügbar!`
          : `Haven v${info.current_version} ist aktuell.`
      );
      setTimeout(() => setUpdateBtnState("idle"), 2400);
    } catch (e) {
      setUpdateBtnState("idle");
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleInstallUpdate = async () => {
    if (isTauriRuntime()) {
      try {
        setUpdateBtnState("running");
        const { check } = await import("@tauri-apps/plugin-updater");
        const update = await check();
        if (update) {
          await update.downloadAndInstall();
          setUpdateBtnState("done");
          notify("Update installiert — Haven startet neu…");
          return;
        }
      } catch {
        // Fallback to GitHub Release URL
      } finally {
        setUpdateBtnState("idle");
      }
    }
    if (updateInfo?.release_url) {
      await havenApi.openExternal(updateInfo.release_url);
    }
  };

  const handleExportSettings = async () => {
    try {
      const res = await havenApi.exportSettings(exportIncludeSecrets, exportPassphrase || undefined);
      const rawBytes = Uint8Array.from(atob(res.payload_b64), (c) => c.charCodeAt(0));
      const blob = new Blob([rawBytes], {
        type: res.encrypted ? "application/octet-stream" : "application/json",
      });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = res.encrypted ? "haven-settings.havenbak" : "haven-settings.json";
      a.click();
      URL.revokeObjectURL(url);
      notify("Einstellungen exportiert");
    } catch (e) {
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleImportSettings = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      let bin = "";
      buf.forEach((b) => (bin += String.fromCharCode(b)));
      const res = await havenApi.importSettings(btoa(bin), exportPassphrase || undefined);
      notify(`${res.imported_jobs} Backup-Job(s) & Einstellungen importiert`);
      await refreshAll();
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), "err");
    } finally {
      e.target.value = "";
    }
  };

  const handleExportDiagnostics = async () => {
    const diag = await havenApi.exportDiagnostics();
    const blob = new Blob([JSON.stringify(diag, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `haven-diagnostics-${new Date().toISOString().slice(0, 10)}.json`;
    a.click();
    URL.revokeObjectURL(url);
    notify("Diagnosebericht exportiert");
  };

  const filteredJobs = useMemo(
    () =>
      jobs.filter(
        (j) =>
          !jobQuery ||
          j.name.toLowerCase().includes(jobQuery.toLowerCase()) ||
          j.sources.some((s) => s.toLowerCase().includes(jobQuery.toLowerCase()))
      ),
    [jobs, jobQuery]
  );

  const filteredLogs = useMemo(
    () =>
      logs.filter(
        (l) =>
          !logQuery ||
          l.message.toLowerCase().includes(logQuery.toLowerCase()) ||
          l.level.toLowerCase().includes(logQuery.toLowerCase())
      ),
    [logs, logQuery]
  );

  const filteredSnapFiles = useMemo(
    () =>
      (inspectedSnap?.files ?? []).filter(
        (f) => !f.is_dir && (!fileQuery || f.path.toLowerCase().includes(fileQuery.toLowerCase()))
      ),
    [inspectedSnap, fileQuery]
  );

  const activeProgressList = Object.values(progressByJob);

  return (
    <div className="min-h-screen flex flex-col bg-[var(--haven-bg)] text-[var(--haven-text)]">
      {/* Top Application Header */}
      <header className="sticky top-0 z-30 border-b border-[var(--haven-border)] bg-[var(--haven-surface)]/90 backdrop-blur-md">
        <div className="mx-auto flex max-w-7xl items-center justify-between gap-4 px-5 py-3">
          <div className="flex items-center gap-3">
            <img
              src="/haven-logo.png"
              alt="Haven"
              className="h-9 w-9 rounded-xl shadow-sm border border-[var(--haven-border)]"
            />
            <div>
              <div className="flex items-center gap-2">
                <span className="text-sm font-bold tracking-tight">Haven</span>
                <span className="inline-flex items-center gap-1.5 rounded-full bg-emerald-500/12 px-2 py-0.5 text-[11px] font-medium text-emerald-400">
                  <span className="h-1.5 w-1.5 rounded-full bg-emerald-400" />
                  Daemon {daemonStatus ? formatBytes(daemonStatus.memory_bytes) : "verbunden"}
                </span>
              </div>
              <span className="text-[11px] text-[var(--haven-muted)]">
                Ressourcenschonendes verschlüsseltes Backup
              </span>
            </div>
          </div>

          <TabPillGlide
            activeId={nav}
            onChange={setNav}
            reducedMotion={reducedMotion}
            items={[
              { id: "overview", label: "Übersicht", icon: <LayoutDashboard className="h-3.5 w-3.5" /> },
              { id: "jobs", label: "Backups", icon: <HardDrive className="h-3.5 w-3.5" />, badge: jobs.length },
              { id: "snapshots", label: "Snapshots", icon: <Archive className="h-3.5 w-3.5" /> },
              { id: "stats", label: "Statistiken", icon: <BarChart3 className="h-3.5 w-3.5" /> },
              { id: "logs", label: "Protokolle", icon: <FileText className="h-3.5 w-3.5" /> },
              { id: "settings", label: "Einstellungen", icon: <SettingsIcon className="h-3.5 w-3.5" /> },
            ]}
          />

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setAboutOpen(true)}
              aria-label="Hilfe & Über Haven"
              title="Hilfe & Über Haven"
              className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)] p-2 text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
            >
              <HelpCircle className="h-4 w-4" />
            </button>
            <MagneticButton
              onClick={() => {
                setEditingJob(null);
                setEditorOpen(true);
              }}
              reducedMotion={reducedMotion}
              className="inline-flex items-center gap-1.5 rounded-xl bg-emerald-500 hover:bg-emerald-400 px-3.5 py-2 text-xs font-semibold text-slate-950 shadow-sm cursor-pointer"
            >
              <Plus className="h-4 w-4" />
              Neues Backup
            </MagneticButton>
          </div>
        </div>
      </header>

      {/* Update Available Banner */}
      {updateInfo?.update_available && (
        <div className="border-b border-emerald-500/25 bg-emerald-500/10">
          <div className="mx-auto flex max-w-7xl items-center justify-between px-5 py-2.5 text-xs">
            <span className="inline-flex items-center gap-2 text-emerald-300 font-medium">
              <Sparkles className="h-4 w-4" />
              Neue Haven-Version <strong>v{updateInfo.latest_version}</strong> ist verfügbar (aktuell: v{updateInfo.current_version}).
            </span>
            <ButtonToProgress
              state={updateBtnState}
              idleLabel="Jetzt aktualisieren"
              runningLabel="Lade Update…"
              doneLabel="Aktualisiert"
              onClick={handleInstallUpdate}
              icon={<Download className="h-3.5 w-3.5" />}
              reducedMotion={reducedMotion}
            />
          </div>
        </div>
      )}

      {/* Main Content */}
      <main className="mx-auto w-full max-w-7xl flex-1 px-5 py-6 space-y-6">
        {/* OVERVIEW TAB */}
        {nav === "overview" && (
          <SkeletonHandoff
            loading={loading}
            reducedMotion={reducedMotion}
            skeleton={
              <div className="grid grid-cols-4 gap-4">
                {[0, 1, 2, 3].map((i) => (
                  <div key={i} className="haven-skeleton h-28 rounded-2xl" />
                ))}
              </div>
            }
          >
            <div className="space-y-6">
              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
                {[
                  {
                    label: "Gesicherte Daten",
                    value: formatBytes(stats?.total_original_bytes ?? 0),
                    sub: `${stats?.total_snapshots ?? 0} Snapshots aktiv`,
                    icon: <FolderArchive className="h-4 w-4 text-emerald-400" />,
                  },
                  {
                    label: "Deduplizierungs-Ersparnis",
                    value: `${(stats?.dedup_savings_percent ?? 0).toFixed(1)} %`,
                    sub: `${formatBytes(stats?.dedup_savings_bytes ?? 0)} eingespart`,
                    icon: <ShieldCheck className="h-4 w-4 text-teal-400" />,
                  },
                  {
                    label: "Erfolgsquote",
                    value: `${(stats?.success_rate_percent ?? 100).toFixed(0)} %`,
                    sub: `${stats?.total_runs ?? 0} Läufe · ${stats?.failed_runs ?? 0} Fehler`,
                    icon: <CheckCircle2 className="h-4 w-4 text-emerald-400" />,
                  },
                  {
                    label: "Ø Durchsatz",
                    value: formatSpeed(stats?.avg_throughput_bps ?? 0),
                    sub: `Daemon-Laufzeit: ${daemonStatus ? formatUptime(daemonStatus.uptime_seconds) : "—"}`,
                    icon: <Activity className="h-4 w-4 text-teal-400" />,
                  },
                ].map((kpi) => (
                  <VelocityTilt
                    key={kpi.label}
                    reducedMotion={reducedMotion}
                    className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 shadow-sm"
                  >
                    <div className="flex items-center justify-between text-xs text-[var(--haven-muted)]">
                      <span>{kpi.label}</span>
                      {kpi.icon}
                    </div>
                    <div className="mt-2 text-2xl font-bold tracking-tight">{kpi.value}</div>
                    <div className="mt-1 text-xs text-[var(--haven-muted)]">{kpi.sub}</div>
                  </VelocityTilt>
                ))}
              </div>

              {/* Active Running Backups */}
              {activeProgressList.length > 0 && (
                <section className="rounded-2xl border border-emerald-500/30 bg-[var(--haven-surface)] p-5 space-y-4">
                  <h2 className="text-sm font-semibold">Aktive Backups</h2>
                  {activeProgressList.map((p) => {
                    const job = jobs.find((j) => j.id === p.job_id);
                    return (
                      <div key={p.job_id} className="space-y-2">
                        <div className="flex items-center justify-between text-xs">
                          <span className="font-medium">{job?.name ?? p.job_id}</span>
                          <div className="flex items-center gap-2">
                            <span className="text-[var(--haven-muted)]">
                              {formatSpeed(p.speed_bps)} · {Math.round(p.percent)} %
                            </span>
                            <button
                              type="button"
                              onClick={() =>
                                p.paused ? havenApi.resumeJob(p.job_id) : havenApi.pauseJob(p.job_id)
                              }
                              className="rounded-lg border border-[var(--haven-border)] p-1.5 hover:bg-white/5 cursor-pointer"
                              title={p.paused ? "Fortsetzen" : "Pausieren"}
                            >
                              {p.paused ? <Play className="h-3.5 w-3.5" /> : <Pause className="h-3.5 w-3.5" />}
                            </button>
                            <button
                              type="button"
                              onClick={() => havenApi.cancelJob(p.job_id)}
                              className="rounded-lg border border-rose-500/30 p-1.5 text-rose-400 hover:bg-rose-500/10 cursor-pointer"
                              title="Abbrechen"
                            >
                              <Square className="h-3.5 w-3.5" />
                            </button>
                          </div>
                        </div>
                        <div className="h-2 w-full overflow-hidden rounded-full bg-slate-800">
                          <div
                            className="h-full rounded-full bg-gradient-to-r from-emerald-500 to-teal-400 transition-all duration-300"
                            style={{ width: `${p.percent}%` }}
                          />
                        </div>
                        <p className="truncate text-[11px] text-[var(--haven-muted)]">
                          {p.current_file || "Initialisiere…"}
                        </p>
                      </div>
                    );
                  })}
                </section>
              )}

              {/* Quick Jobs + Recent Runs */}
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
                <section className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-3">
                  <div className="flex items-center justify-between">
                    <h2 className="text-sm font-semibold">Backup-Jobs</h2>
                    <button
                      type="button"
                      onClick={() => setNav("jobs")}
                      className="text-xs text-emerald-400 hover:text-emerald-300 cursor-pointer"
                    >
                      Alle verwalten →
                    </button>
                  </div>
                  {jobs.length === 0 ? (
                    <p className="py-8 text-center text-xs text-[var(--haven-muted)]">
                      Noch keine Backup-Jobs angelegt. Klicke oben rechts auf „Neues Backup“.
                    </p>
                  ) : (
                    jobs.slice(0, 4).map((job) => (
                      <div
                        key={job.id}
                        className="flex items-center justify-between gap-3 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)] px-4 py-3"
                      >
                        <div className="min-w-0">
                          <div className="flex items-center gap-2">
                            <span className="truncate text-sm font-medium">{job.name}</span>
                            {job.encryption_enabled && (
                              <Lock className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
                            )}
                          </div>
                          <p className="text-[11px] text-[var(--haven-muted)]">
                            {targetLabel(job.target.kind)} · Letzter Lauf: {formatDateTime(job.last_run_at)}
                          </p>
                        </div>
                        <ButtonToProgress
                          state={btnStates[job.id] ?? "idle"}
                          progress={progressByJob[job.id]?.percent ?? 0}
                          idleLabel="Jetzt sichern"
                          doneLabel="Gesichert"
                          icon={<Play className="h-3.5 w-3.5" />}
                          onClick={() => handleRunBackup(job)}
                          reducedMotion={reducedMotion}
                        />
                      </div>
                    ))
                  )}
                </section>

                <section className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-3">
                  <h2 className="text-sm font-semibold">Letzte Aktivitäten</h2>
                  {(stats?.recent_runs ?? []).length === 0 ? (
                    <p className="py-8 text-center text-xs text-[var(--haven-muted)]">
                      Noch keine abgeschlossenen Läufe.
                    </p>
                  ) : (
                    (stats?.recent_runs ?? []).slice(0, 5).map((run) => (
                      <div
                        key={run.id}
                        className="flex items-center justify-between rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)] px-4 py-3 text-xs"
                      >
                        <div>
                          <div className="font-medium">{run.job_name}</div>
                          <div className="text-[11px] text-[var(--haven-muted)]">
                            {formatDateTime(run.started_at)} · {formatDuration(run.duration_ms)}
                          </div>
                        </div>
                        <div className="text-right">
                          <span
                            className={`inline-block rounded-full px-2 py-0.5 text-[11px] font-medium ${
                              run.status === "success"
                                ? "bg-emerald-500/15 text-emerald-400"
                                : run.status === "failed"
                                ? "bg-rose-500/15 text-rose-400"
                                : "bg-amber-500/15 text-amber-400"
                            }`}
                          >
                            {run.status === "success" ? "Erfolgreich" : run.status}
                          </span>
                          <div className="mt-0.5 text-[11px] text-[var(--haven-muted)]">
                            {formatBytes(run.bytes_stored)} gespeichert
                          </div>
                        </div>
                      </div>
                    ))
                  )}
                </section>
              </div>
            </div>
          </SkeletonHandoff>
        )}

        {/* BACKUPS / JOBS TAB */}
        {nav === "jobs" && (
          <div className="space-y-4">
            <div className="flex items-center justify-between">
              <div>
                <h1 className="text-lg font-semibold">Backup-Jobs</h1>
                <p className="text-xs text-[var(--haven-muted)]">
                  Lokal/USB, SMB/NAS, SFTP & S3 — verschlüsselt und dedupliziert.
                </p>
              </div>
              <SearchExpand
                value={jobQuery}
                onChange={setJobQuery}
                placeholder="Jobs oder Pfade suchen…"
                reducedMotion={reducedMotion}
              />
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              {filteredJobs.map((job) => (
                <VelocityTilt
                  key={job.id}
                  reducedMotion={reducedMotion}
                  className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-4"
                >
                  <div className="flex items-start justify-between gap-3">
                    <div>
                      <div className="flex items-center gap-2">
                        <h3 className="text-sm font-semibold">{job.name}</h3>
                        {job.encryption_enabled && (
                          <span className="inline-flex items-center gap-1 rounded-md bg-emerald-500/12 px-1.5 py-0.5 text-[10px] font-semibold text-emerald-400">
                            <Lock className="h-3 w-3" />
                            {job.cipher === "aes256_gcm" ? "AES-256-GCM" : "XChaCha20"}
                          </span>
                        )}
                      </div>
                      <p className="mt-1 text-xs text-[var(--haven-muted)]">
                        {targetLabel(job.target.kind)} · {job.sources.length} Quelle(n)
                      </p>
                    </div>

                    <div className="flex items-center gap-2">
                      <ToggleSquash
                        checked={job.enabled}
                        onChange={(v) => handleSaveJob({ ...job, enabled: v })}
                        reducedMotion={reducedMotion}
                      />
                      <OriginAwareMenu
                        reducedMotion={reducedMotion}
                        trigger={({ onClick }) => (
                          <button
                            type="button"
                            onClick={onClick}
                            aria-label="Job-Aktionen"
                            className="rounded-lg border border-[var(--haven-border)] p-1.5 text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
                          >
                            <MoreHorizontal className="h-4 w-4" />
                          </button>
                        )}
                        items={[
                          {
                            label: "Bearbeiten",
                            icon: <Edit3 className="h-3.5 w-3.5" />,
                            onClick: () => {
                              setEditingJob(job);
                              setEditorOpen(true);
                            },
                          },
                          {
                            label: "Integrität prüfen (Verify)",
                            icon: <ShieldCheck className="h-3.5 w-3.5" />,
                            onClick: async () => {
                              try {
                                const r = await havenApi.verifyJob(job.id);
                                notify(
                                  r.ok
                                    ? `Verify OK: ${r.chunks_checked} Chunks intakt`
                                    : "Integritätsfehler gefunden!",
                                  r.ok ? "ok" : "err"
                                );
                              } catch (e) {
                                notify(e instanceof Error ? e.message : String(e), "err");
                              }
                            },
                          },
                          {
                            label: "Aufbewahrung bereinigen (Prune)",
                            icon: <RefreshCw className="h-3.5 w-3.5" />,
                            onClick: async () => {
                              try {
                                const r = await havenApi.pruneJob(job.id);
                                notify(
                                  `Bereinigt: ${r.snapshots_removed} alte Snapshots entfernt (${formatBytes(r.bytes_reclaimed)} frei)`
                                );
                                refreshAll();
                              } catch (e) {
                                notify(e instanceof Error ? e.message : String(e), "err");
                              }
                            },
                          },
                          {
                            label: "Job löschen…",
                            icon: <Trash2 className="h-3.5 w-3.5" />,
                            danger: true,
                            onClick: () => setDeleteTargetJobId(job.id),
                          },
                        ]}
                      />
                    </div>
                  </div>

                  <div className="rounded-xl bg-[var(--haven-bg)] px-3 py-2 text-[11px] text-[var(--haven-muted)] font-mono truncate">
                    {job.sources.join(" · ")}
                  </div>

                  <div className="flex items-center justify-between pt-1">
                    <span className="text-[11px] text-[var(--haven-muted)]">
                      Letzter Lauf: {formatDateTime(job.last_run_at)}
                    </span>
                    <div className="flex items-center gap-2">
                      {deleteTargetJobId === job.id && (
                        <HoldToConfirm
                          label="Halten zum Löschen"
                          onConfirm={() => handleDeleteJob(job.id)}
                          reducedMotion={reducedMotion}
                        />
                      )}
                      <ButtonToProgress
                        state={btnStates[job.id] ?? "idle"}
                        progress={progressByJob[job.id]?.percent ?? 0}
                        idleLabel="Jetzt sichern"
                        doneLabel="Gesichert"
                        icon={<Play className="h-3.5 w-3.5" />}
                        onClick={() => handleRunBackup(job)}
                        reducedMotion={reducedMotion}
                      />
                    </div>
                  </div>
                </VelocityTilt>
              ))}
            </div>
          </div>
        )}

        {/* SNAPSHOTS & RESTORE TAB */}
        {nav === "snapshots" && (
          <div className="grid grid-cols-1 lg:grid-cols-12 gap-5">
            <section className="lg:col-span-5 rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-4 space-y-2.5">
              <h2 className="text-sm font-semibold px-1">Snapshots ({snapshots.length})</h2>
              {snapshots.length === 0 ? (
                <p className="py-10 text-center text-xs text-[var(--haven-muted)]">
                  Keine Snapshots vorhanden.
                </p>
              ) : (
                snapshots.map((s) => {
                  const active = selectedSnap?.id === s.id;
                  return (
                    <button
                      key={s.id}
                      type="button"
                      onClick={() => handleInspectSnapshot(s)}
                      className={`w-full text-left rounded-xl border p-3.5 transition-colors cursor-pointer ${
                        active
                          ? "border-emerald-500/50 bg-emerald-500/10"
                          : "border-[var(--haven-border)] bg-[var(--haven-bg)] hover:border-slate-500/40"
                      }`}
                    >
                      <div className="flex items-center justify-between text-xs font-semibold">
                        <span>{s.job_name}</span>
                        <span className="font-mono text-[11px] text-emerald-400">
                          {s.id.slice(0, 8)}
                        </span>
                      </div>
                      <div className="mt-1 flex items-center justify-between text-[11px] text-[var(--haven-muted)]">
                        <span>{formatDateTime(s.created_at)}</span>
                        <span>
                          {s.total_files} Dateien · {formatBytes(s.total_bytes)}
                        </span>
                      </div>
                    </button>
                  );
                })
              )}
            </section>

            <section className="lg:col-span-7 rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-4">
              {!selectedSnap ? (
                <div className="py-16 text-center text-xs text-[var(--haven-muted)]">
                  Wähle links einen Snapshot aus, um Dateien zu durchsuchen oder wiederherzustellen.
                </div>
              ) : (
                <>
                  <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--haven-border)] pb-3">
                    <div>
                      <h2 className="text-sm font-semibold">{selectedSnap.job_name}</h2>
                      <p className="text-[11px] text-[var(--haven-muted)]">
                        {formatDateTime(selectedSnap.created_at)} · Gespeichert:{" "}
                        {formatBytes(selectedSnap.stored_bytes)} (Original:{" "}
                        {formatBytes(selectedSnap.total_bytes)})
                      </p>
                    </div>
                    <div className="flex items-center gap-2">
                      <SearchExpand
                        value={fileQuery}
                        onChange={setFileQuery}
                        placeholder="Dateien filtern…"
                        reducedMotion={reducedMotion}
                      />
                      <MagneticButton
                        onClick={() => setRestoreOpen(true)}
                        reducedMotion={reducedMotion}
                        className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500 hover:bg-emerald-400 px-3 py-2 text-xs font-semibold text-slate-950 cursor-pointer"
                      >
                        <RotateCcw className="h-3.5 w-3.5" />
                        Wiederherstellen
                      </MagneticButton>
                      <HoldToConfirm
                        label="Löschen"
                        holdingLabel="Entfernt Snapshot…"
                        onConfirm={async () => {
                          await havenApi.deleteSnapshot(selectedSnap.job_id, selectedSnap.id);
                          setSelectedSnap(null);
                          setInspectedSnap(null);
                          notify("Snapshot gelöscht");
                          refreshAll();
                        }}
                        reducedMotion={reducedMotion}
                      />
                    </div>
                  </div>

                  <SkeletonHandoff
                    loading={loadingSnap}
                    reducedMotion={reducedMotion}
                    skeleton={
                      <div className="space-y-2">
                        {[0, 1, 2, 3, 4].map((i) => (
                          <div key={i} className="haven-skeleton h-9 rounded-lg" />
                        ))}
                      </div>
                    }
                  >
                    <div className="max-h-[420px] overflow-y-auto divide-y divide-[var(--haven-border)]">
                      {filteredSnapFiles.map((f) => {
                        const checked = selectedFiles.includes(f.path);
                        return (
                          <label
                            key={f.path}
                            className="flex items-center justify-between gap-3 py-2.5 px-2 text-xs hover:bg-white/5 rounded-lg cursor-pointer"
                          >
                            <span className="inline-flex items-center gap-2.5 min-w-0">
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={(e) =>
                                  setSelectedFiles((prev) =>
                                    e.target.checked
                                      ? [...prev, f.path]
                                      : prev.filter((p) => p !== f.path)
                                  )
                                }
                              />
                              <span className="truncate font-mono">{f.path}</span>
                            </span>
                            <span className="shrink-0 text-[var(--haven-muted)]">
                              {formatBytes(f.size)}
                            </span>
                          </label>
                        );
                      })}
                    </div>
                  </SkeletonHandoff>
                </>
              )}
            </section>
          </div>
        )}

        {/* STATISTICS TAB */}
        {nav === "stats" && (
          <div className="space-y-5">
            <section className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-4">
              <h2 className="text-sm font-semibold">Speicherbelegung & Deduplizierung pro Job</h2>
              {Object.entries(stats?.storage_by_job ?? {}).map(([name, [orig, stored]]) => {
                const ratio = orig > 0 ? Math.max(4, Math.min(100, (stored / orig) * 100)) : 0;
                const savedPct = orig > 0 ? ((orig - stored) / orig) * 100 : 0;
                return (
                  <div key={name} className="space-y-1.5">
                    <div className="flex items-center justify-between text-xs">
                      <span className="font-medium">{name}</span>
                      <span className="text-[var(--haven-muted)]">
                        {formatBytes(stored)} gespeichert / {formatBytes(orig)} original (
                        <strong className="text-emerald-400">{savedPct.toFixed(1)} % gespart</strong>)
                      </span>
                    </div>
                    <div className="h-3 w-full rounded-full bg-slate-800 overflow-hidden">
                      <div
                        className="h-full rounded-full bg-gradient-to-r from-emerald-500 to-teal-400"
                        style={{ width: `${ratio}%` }}
                      />
                    </div>
                  </div>
                );
              })}
            </section>
          </div>
        )}

        {/* LOGS TAB */}
        {nav === "logs" && (
          <section className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-4">
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold">Daemon-Protokolle</h2>
              <div className="flex items-center gap-2">
                <SearchExpand
                  value={logQuery}
                  onChange={setLogQuery}
                  placeholder="Protokolle durchsuchen…"
                  reducedMotion={reducedMotion}
                />
                <button
                  type="button"
                  onClick={handleExportDiagnostics}
                  className="rounded-xl border border-[var(--haven-border)] px-3 py-2 text-xs font-medium hover:bg-white/5 cursor-pointer"
                >
                  Diagnose exportieren
                </button>
              </div>
            </div>

            <div className="max-h-[520px] overflow-y-auto divide-y divide-[var(--haven-border)] font-mono text-xs">
              {filteredLogs.map((entry) => (
                <div key={entry.id} className="flex items-start gap-3 py-2.5">
                  <span className="shrink-0 text-[var(--haven-muted)]">
                    {formatDateTime(entry.timestamp)}
                  </span>
                  <span
                    className={`shrink-0 uppercase text-[10px] font-bold px-1.5 py-0.5 rounded ${
                      entry.level === "error"
                        ? "bg-rose-500/15 text-rose-400"
                        : entry.level === "warn"
                        ? "bg-amber-500/15 text-amber-400"
                        : "bg-emerald-500/15 text-emerald-400"
                    }`}
                  >
                    {entry.level}
                  </span>
                  <span className="text-[var(--haven-text)]">{entry.message}</span>
                </div>
              ))}
            </div>
          </section>
        )}

        {/* SETTINGS TAB */}
        {nav === "settings" && settings && (
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
            <section className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-4">
              <h2 className="text-sm font-semibold">Daemon, Autostart & Darstellung</h2>
              <ToggleSquash
                checked={settings.autostart_daemon}
                onChange={(v) => handleUpdateSetting("autostart_daemon", v)}
                label="Daemon automatisch mit dem System starten"
                description="Läuft ressourcenschonend im Hintergrund (~10 MB RAM), auch wenn das UI geschlossen ist."
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.autostart_tray}
                onChange={(v) => handleUpdateSetting("autostart_tray", v)}
                label="System-Tray-Icon automatisch starten"
                description="Zeigt Status, Benachrichtigungen und Schnellzugriff in der Taskleiste."
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.theme === "dark"}
                onChange={(v) => handleUpdateSetting("theme", v ? "dark" : "light")}
                label="Dunkles Design (Dark Mode)"
                description="Wechselt zwischen dunklem Obsidian-Slate und hellem Design."
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.reduced_motion}
                onChange={(v) => handleUpdateSetting("reduced_motion", v)}
                label="Bewegungen & Animationen reduzieren"
                description="Deaktiviert Tilt, Squash und Feder-Effekte (respektiert zusätzlich Windows-Einstellung)."
                reducedMotion={reducedMotion}
              />
            </section>

            <section className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-4">
              <h2 className="text-sm font-semibold">Benachrichtigungen & In-App-Updates</h2>
              <ToggleSquash
                checked={settings.check_updates_automatically}
                onChange={(v) => handleUpdateSetting("check_updates_automatically", v)}
                label="Automatisch nach neuen Versionen suchen"
                description="Prüft regelmäßig GitHub Releases auf neue Haven-Versionen."
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.notify_on_update}
                onChange={(v) => handleUpdateSetting("notify_on_update", v)}
                label="Bei neuer Version benachrichtigen"
                description="Zeigt eine Windows/Linux-Benachrichtigung, sobald ein Update bereitsteht."
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.notify_on_failure}
                onChange={(v) => handleUpdateSetting("notify_on_failure", v)}
                label="Bei Backup-Fehlern benachrichtigen"
                reducedMotion={reducedMotion}
              />
              <div className="pt-2 flex items-center justify-between border-t border-[var(--haven-border)]">
                <span className="text-xs text-[var(--haven-muted)]">
                  Installierte Version: <strong>v{daemonStatus?.version ?? "0.1.0"}</strong>
                </span>
                <ButtonToProgress
                  state={updateBtnState}
                  idleLabel="Nach Updates suchen"
                  runningLabel="Prüfe GitHub…"
                  doneLabel="Geprüft"
                  icon={<RefreshCw className="h-3.5 w-3.5" />}
                  onClick={handleCheckUpdates}
                  reducedMotion={reducedMotion}
                />
              </div>
            </section>

            <section className="lg:col-span-2 rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-5 space-y-4">
              <h2 className="text-sm font-semibold">Einstellungen exportieren & importieren</h2>
              <p className="text-xs text-[var(--haven-muted)]">
                Sichere alle Backup-Jobs und Einstellungen für einen PC-Umzug — optional verschlüsselt mit Passwort.
              </p>
              <div className="grid grid-cols-1 md:grid-cols-2 gap-4 items-center">
                <input
                  type="password"
                  value={exportPassphrase}
                  onChange={(e) => setExportPassphrase(e.target.value)}
                  placeholder="Optionales Passwort für verschlüsselten Export/Import"
                  className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-xs text-[var(--haven-text)] focus:border-emerald-500/60 focus:outline-none"
                />
                <ToggleSquash
                  checked={exportIncludeSecrets}
                  onChange={setExportIncludeSecrets}
                  label="Zugangsdaten & Passphrases einschließen"
                  reducedMotion={reducedMotion}
                />
              </div>
              <div className="flex flex-wrap gap-3">
                <MagneticButton
                  onClick={handleExportSettings}
                  reducedMotion={reducedMotion}
                  className="inline-flex items-center gap-2 rounded-lg bg-emerald-500 hover:bg-emerald-400 px-4 py-2 text-xs font-semibold text-slate-950 cursor-pointer"
                >
                  <Download className="h-3.5 w-3.5" />
                  Einstellungen exportieren
                </MagneticButton>
                <label className="inline-flex items-center gap-2 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-4 py-2 text-xs font-medium hover:bg-white/5 cursor-pointer">
                  <Upload className="h-3.5 w-3.5" />
                  Einstellungen importieren
                  <input
                    type="file"
                    accept=".json,.havenbak"
                    onChange={handleImportSettings}
                    className="hidden"
                  />
                </label>
              </div>
            </section>
          </div>
        )}
      </main>

      {/* Modals (native <dialog> with showModal) */}
      <JobEditorModal
        open={editorOpen}
        initialJob={editingJob}
        onClose={() => setEditorOpen(false)}
        onSave={handleSaveJob}
        reducedMotion={reducedMotion}
      />

      <RestoreModal
        open={restoreOpen}
        snapshotId={selectedSnap?.id ?? ""}
        selectedPaths={selectedFiles}
        onClose={() => setRestoreOpen(false)}
        onRestore={handleRestore}
        reducedMotion={reducedMotion}
      />

      <HelpAboutModal
        open={aboutOpen}
        daemonStatus={daemonStatus}
        onClose={() => setAboutOpen(false)}
        onExportDiagnostics={handleExportDiagnostics}
      />

      {/* Toast Feedback */}
      {toast && (
        <div
          role="status"
          aria-live="polite"
          className={`fixed bottom-5 right-5 z-50 rounded-xl border px-4 py-2.5 text-xs font-medium shadow-xl ${
            toast.kind === "err"
              ? "border-rose-500/40 bg-rose-950/90 text-rose-200"
              : "border-emerald-500/40 bg-slate-900/95 text-emerald-200"
          }`}
        >
          {toast.text}
        </div>
      )}
    </div>
  );
}
export default App;
