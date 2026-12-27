import React, { useCallback, useEffect, useMemo, useState } from "react";
import { motion } from "motion/react";
import {
  Activity,
  Archive,
  BarChart3,
  CheckCircle2,
  Download,
  Edit3,
  Eye,
  FileText,
  FolderArchive,
  HardDrive,
  HelpCircle,
  LayoutDashboard,
  Lock,
  Mail,
  Monitor,
  Moon,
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
  Sun,
  Trash2,
  Upload,
  Wand2,
} from "lucide-react";
import type {
  AppSettings,
  BackupJob,
  BackupProgress,
  ConflictStrategy,
  DaemonStatusInfo,
  DashboardStats,
  DryRunBackupReport,
  LogEntry,
  Snapshot,
  SnapshotSummary,
  UpdateInfo,
} from "./types";
import { havenApi, isTauriRuntime } from "./lib/ipc";
import {
  backupModeLabel,
  formatBytes,
  formatDateTime,
  formatDuration,
  formatSpeed,
  formatUptime,
  targetLabel,
} from "./lib/format";
import { getDict, type Lang } from "./lib/i18n";
import {
  ButtonToProgress,
  HoldToConfirm,
  MagneticButton,
  OriginAwareMenu,
  type ProgressButtonState,
  SearchExpand,
  SkeletonHandoff,
  ToggleSquash,
  VelocityTilt,
} from "./components/interactions";
import { JobEditorModal } from "./components/JobEditorModal";
import { RestoreModal } from "./components/RestoreModal";
import { HelpAboutModal } from "./components/HelpAboutModal";
import { OnboardingModal } from "./components/OnboardingModal";
import { SnapshotTree } from "./components/SnapshotTree";
import { FileVersionsModal } from "./components/FileVersionsModal";
import { ImportRepoModal } from "./components/ImportRepoModal";
import { DryRunModal } from "./components/DryRunModal";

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

  const [jobQuery, setJobQuery] = useState("");
  const [logQuery, setLogQuery] = useState("");
  const [fileQuery, setFileQuery] = useState("");
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingJob, setEditingJob] = useState<BackupJob | null>(null);
  const [deleteTargetJobId, setDeleteTargetJobId] = useState<string | null>(null);
  const [aboutOpen, setAboutOpen] = useState(false);
  const [forceOnboarding, setForceOnboarding] = useState(false);

  const [selectedSnap, setSelectedSnap] = useState<SnapshotSummary | null>(null);
  const [inspectedSnap, setInspectedSnap] = useState<Snapshot | null>(null);
  const [loadingSnap, setLoadingSnap] = useState(false);
  const [selectedFiles, setSelectedFiles] = useState<string[]>([]);
  const [restoreOpen, setRestoreOpen] = useState(false);
  const [restoreOverrideSnapId, setRestoreOverrideSnapId] = useState<string | null>(null);
  const [importOpen, setImportOpen] = useState(false);
  const [dryRunJob, setDryRunJob] = useState<BackupJob | null>(null);
  const [dryRunReport, setDryRunReport] = useState<DryRunBackupReport | null>(null);
  const [versionsFile, setVersionsFile] = useState<string | null>(null);

  const [exportPassphrase, setExportPassphrase] = useState("");
  const [exportIncludeSecrets, setExportIncludeSecrets] = useState(false);
  const [updateBtnState, setUpdateBtnState] = useState<ProgressButtonState>("idle");
  const [toast, setToast] = useState<{ kind: "ok" | "err"; text: string } | null>(null);

  const lang: Lang = settings?.language === "en" ? "en" : "de";
  const t = useMemo(() => getDict(lang), [lang]);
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
      notify(e instanceof Error ? e.message : "Daemon unavailable", "err");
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

  // Apply System / Dark / Light theme cleanly (Synvero pattern)
  useEffect(() => {
    const root = document.documentElement;
    root.lang = lang;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const mode = settings?.theme ?? "system";
      const isDark = mode === "dark" || (mode === "system" && mq.matches);
      root.classList.toggle("dark", isDark);
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [settings?.theme, lang]);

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
            notify(`${job.name}: ${t.backedUp}`);
            setTimeout(() => setBtnStates((p) => ({ ...p, [job.id]: "idle" })), 2200);
          } else {
            setProgressByJob((prev) => ({
              ...prev,
              [job.id]: {
                job_id: job.id,
                run_id: "preview",
                phase: "backing_up",
                current_file: "Documents/Archive_2026.zip",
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
        notify(`${job.name} started`);
      }
    } catch (e) {
      setBtnStates((p) => ({ ...p, [job.id]: "idle" }));
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleSaveJob = async (job: BackupJob) => {
    await havenApi.upsertJob(job);
    notify(job.name);
    await refreshAll();
  };

  const handleDeleteJob = async (jobId: string) => {
    await havenApi.deleteJob(jobId);
    setDeleteTargetJobId(null);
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

  const handleRestore = async (
    destination: string,
    conflict: ConflictStrategy,
    restoreToOriginal: boolean
  ) => {
    if (!selectedSnap) return;
    const snapId = restoreOverrideSnapId ?? selectedSnap.id;
    const res = await havenApi.restore({
      job_id: selectedSnap.job_id,
      snapshot_id: snapId,
      paths: selectedFiles,
      destination,
      conflict,
      restore_to_original: restoreToOriginal,
    });
    setRestoreOverrideSnapId(null);
    notify(
      `${res.restored_files} ${t.files} → ${restoreToOriginal ? t.restoreToOriginal : destination}`
    );
  };

  const handleSaveSettings = async (next: AppSettings) => {
    setSettings(next);
    try {
      await havenApi.saveSettings(next);
    } catch (e) {
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleUpdateSetting = async <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => {
    if (!settings) return;
    await handleSaveSettings({ ...settings, [key]: value });
  };

  const handleTestNotif = async (channel: "desktop" | "webhook" | "ntfy" | "smtp") => {
    try {
      const msg = await havenApi.testNotification(channel);
      notify(msg);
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
        info.update_available ? `v${info.latest_version}` : `Haven v${info.current_version} — up to date`
      );
      setTimeout(() => setUpdateBtnState("idle"), 2400);
    } catch (e) {
      setUpdateBtnState("idle");
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleInstallUpdate = async () => {
    try {
      setUpdateBtnState("running");
      const res = await havenApi.installUpdate();
      setUpdateBtnState(res.started ? "done" : "idle");
      notify(res.message);
      if (!res.started && updateInfo?.release_url) {
        await havenApi.openExternal(updateInfo.release_url);
      }
    } catch (e) {
      setUpdateBtnState("idle");
      notify(e instanceof Error ? e.message : String(e), "err");
      if (updateInfo?.release_url) {
        await havenApi.openExternal(updateInfo.release_url);
      }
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
      notify(t.exportSettings);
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
      notify(`${res.imported_jobs} job(s) imported`);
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
    notify(t.exportDiagnostics);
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

  const navItems: { id: NavTab; label: string; icon: React.ReactNode; badge?: number }[] = [
    { id: "overview", label: t.navOverview, icon: <LayoutDashboard className="h-4 w-4" /> },
    { id: "jobs", label: t.navJobs, icon: <HardDrive className="h-4 w-4" />, badge: jobs.length },
    { id: "snapshots", label: t.navSnapshots, icon: <Archive className="h-4 w-4" /> },
    { id: "stats", label: t.navStats, icon: <BarChart3 className="h-4 w-4" /> },
    { id: "logs", label: t.navLogs, icon: <FileText className="h-4 w-4" /> },
    { id: "settings", label: t.navSettings, icon: <SettingsIcon className="h-4 w-4" /> },
  ];

  const activeProgressList = Object.values(progressByJob);
  const currentTitle = navItems.find((n) => n.id === nav)?.label ?? "Haven";

  const cycleTheme = () => {
    const order: AppSettings["theme"][] = ["system", "light", "dark"];
    const cur = settings?.theme ?? "system";
    const next = order[(order.indexOf(cur) + 1) % order.length];
    void handleUpdateSetting("theme", next);
  };

  return (
    <div className="haven-canvas flex h-screen w-screen overflow-hidden text-[var(--haven-text)]">
      {/* Left Frosted Glass Sidebar (Synvero-inspired calm navigation) */}
      <aside className="glass-sidebar flex w-60 shrink-0 flex-col justify-between p-4">
        <div className="space-y-6">
          {/* Brand Header */}
          <div className="flex items-center gap-3 px-1">
            <img src="/haven-logo.png" alt="Haven" className="h-9 w-9 object-contain" />
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <span className="text-base font-bold tracking-tight">Haven</span>
                <span className="text-[10px] font-medium text-[var(--haven-muted)]">
                  v{(daemonStatus?.version ?? "0.3.0").split(".").slice(0, 2).join(".")}
                </span>
              </div>
              <p className="truncate text-[11px] text-[var(--haven-muted)]">{t.subtitle}</p>
            </div>
          </div>

          {/* Primary CTA */}
          <MagneticButton
            onClick={() => {
              setEditingJob(null);
              setEditorOpen(true);
            }}
            reducedMotion={reducedMotion}
            className="flex w-full items-center justify-center gap-2 rounded-xl bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-3.5 py-2.5 text-xs font-semibold text-[var(--haven-accent-ink)] shadow-xs cursor-pointer"
          >
            <Plus className="h-4 w-4" />
            {t.newBackup}
          </MagneticButton>

          {/* Vertical Gliding Navigation */}
          <nav className="space-y-1" aria-label="Main navigation">
            {navItems.map((item) => {
              const active = nav === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setNav(item.id)}
                  className={`relative flex w-full items-center justify-between rounded-xl px-3 py-2.5 text-sm font-medium transition-colors cursor-pointer ${
                    active
                      ? "text-[var(--haven-accent)]"
                      : "text-[var(--haven-muted)] hover:text-[var(--haven-text)]"
                  }`}
                >
                  {active && (
                    <motion.span
                      layoutId={reducedMotion ? undefined : "haven-sidebar-pill"}
                      transition={{ type: "spring", stiffness: 480, damping: 34 }}
                      className="absolute inset-0 rounded-xl bg-[var(--haven-accent-soft)] border border-[var(--haven-accent-border)]"
                    />
                  )}
                  <span className="relative z-10 inline-flex items-center gap-2.5">
                    {item.icon}
                    {item.label}
                  </span>
                  {item.badge !== undefined && item.badge > 0 && (
                    <span className="relative z-10 rounded-full bg-[var(--haven-accent-soft)] px-2 py-0.5 text-[10px] font-semibold text-[var(--haven-accent)]">
                      {item.badge}
                    </span>
                  )}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Bottom Daemon Status & Quick Controls */}
        <div className="space-y-3 border-t border-[var(--haven-border)] pt-3">
          <div className="flex items-center justify-between rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/60 px-3 py-2 text-[11px]">
            <span className="inline-flex items-center gap-1.5 font-medium">
              <span className="h-2 w-2 rounded-full bg-[var(--haven-accent)]" />
              Daemon
            </span>
            <span className="text-[var(--haven-muted)]">
              {daemonStatus ? formatBytes(daemonStatus.memory_bytes) : t.daemonConnected}
            </span>
          </div>

          <div className="flex items-center justify-between gap-1.5">
            <button
              type="button"
              onClick={() => handleUpdateSetting("language", lang === "de" ? "en" : "de")}
              title={t.languageLabel}
              className="flex-1 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface)] py-1.5 text-[11px] font-semibold uppercase text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
            >
              {lang}
            </button>
            <button
              type="button"
              onClick={cycleTheme}
              title={t.themeLabel}
              className="flex flex-1 items-center justify-center rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface)] py-1.5 text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
            >
              {settings?.theme === "light" ? (
                <Sun className="h-3.5 w-3.5" />
              ) : settings?.theme === "dark" ? (
                <Moon className="h-3.5 w-3.5" />
              ) : (
                <Monitor className="h-3.5 w-3.5" />
              )}
            </button>
            <button
              type="button"
              onClick={() => setAboutOpen(true)}
              title={t.helpAbout}
              className="flex flex-1 items-center justify-center rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface)] py-1.5 text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
            >
              <HelpCircle className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </aside>

      {/* Main Content Area */}
      <div className="flex flex-1 flex-col overflow-hidden">
        {updateInfo?.update_available && (
          <div className="border-b border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] px-6 py-2.5 flex items-center justify-between text-xs">
            <span className="inline-flex items-center gap-2 text-[var(--haven-accent)] font-medium">
              <Sparkles className="h-4 w-4" />
              {t.updateBanner} <strong>v{updateInfo.latest_version}</strong> {t.updateAvailableText} v
              {updateInfo.current_version}).
            </span>
            <ButtonToProgress
              state={updateBtnState}
              idleLabel={t.updateNow}
              runningLabel={t.updateLoading}
              doneLabel={t.updateDone}
              onClick={handleInstallUpdate}
              icon={<Download className="h-3.5 w-3.5" />}
              reducedMotion={reducedMotion}
            />
          </div>
        )}

        <main className="thin-scroll flex-1 overflow-y-auto px-7 py-6 space-y-6">
          <div className="flex items-center justify-between">
            <h1 className="text-xl font-semibold tracking-tight">{currentTitle}</h1>
            {nav === "jobs" && (
              <div className="flex items-center gap-2">
                <SearchExpand
                  value={jobQuery}
                  onChange={setJobQuery}
                  placeholder={t.searchJobs}
                  reducedMotion={reducedMotion}
                />
                <button
                  type="button"
                  onClick={() => setImportOpen(true)}
                  className="inline-flex items-center gap-1.5 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-surface)] px-3 py-2 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
                >
                  <Upload className="h-3.5 w-3.5 text-[var(--haven-accent)]" />
                  {t.importRepo}
                </button>
              </div>
            )}
            {nav === "logs" && (
              <div className="flex items-center gap-2">
                <SearchExpand
                  value={logQuery}
                  onChange={setLogQuery}
                  placeholder={t.searchLogs}
                  reducedMotion={reducedMotion}
                />
                <button
                  type="button"
                  onClick={handleExportDiagnostics}
                  className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-surface)] px-3 py-2 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
                >
                  {t.exportDiagnostics}
                </button>
              </div>
            )}
          </div>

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
                <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">
                  {[
                    {
                      label: t.kpiProtectedData,
                      value: formatBytes(stats?.total_original_bytes ?? 0),
                      sub: `${stats?.total_snapshots ?? 0} ${t.kpiSnapshotsActive}`,
                      icon: <FolderArchive className="h-4 w-4 text-[var(--haven-accent)]" />,
                    },
                    {
                      label: t.kpiDedupSavings,
                      value: `${(stats?.dedup_savings_percent ?? 0).toFixed(1)} %`,
                      sub: `${formatBytes(stats?.dedup_savings_bytes ?? 0)} ${t.kpiSaved}`,
                      icon: <ShieldCheck className="h-4 w-4 text-[var(--haven-accent)]" />,
                    },
                    {
                      label: t.kpiSuccessRate,
                      value: `${(stats?.success_rate_percent ?? 100).toFixed(0)} %`,
                      sub: `${stats?.total_runs ?? 0} ${t.kpiRuns} · ${stats?.failed_runs ?? 0} ${t.kpiErrors}`,
                      icon: <CheckCircle2 className="h-4 w-4 text-[var(--haven-accent)]" />,
                    },
                    {
                      label: t.kpiThroughput,
                      value: formatSpeed(stats?.avg_throughput_bps ?? 0),
                      sub: `${t.kpiDaemonUptime}: ${daemonStatus ? formatUptime(daemonStatus.uptime_seconds) : "—"}`,
                      icon: <Activity className="h-4 w-4 text-[var(--haven-accent)]" />,
                    },
                  ].map((kpi) => (
                    <VelocityTilt
                      key={kpi.label}
                      reducedMotion={reducedMotion}
                      className="glass-card rounded-2xl p-5"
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

                {activeProgressList.length > 0 && (
                  <section className="glass-card rounded-2xl border-[var(--haven-accent-border)] p-5 space-y-4">
                    <h2 className="text-sm font-semibold">{t.activeBackups}</h2>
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
                                title={p.paused ? t.resume : t.pause}
                              >
                                {p.paused ? <Play className="h-3.5 w-3.5" /> : <Pause className="h-3.5 w-3.5" />}
                              </button>
                              <button
                                type="button"
                                onClick={() => havenApi.cancelJob(p.job_id)}
                                className="rounded-lg border border-rose-500/30 p-1.5 text-rose-400 hover:bg-rose-500/10 cursor-pointer"
                                title={t.cancel}
                              >
                                <Square className="h-3.5 w-3.5" />
                              </button>
                            </div>
                          </div>
                          <div className="h-2 w-full overflow-hidden rounded-full bg-[var(--haven-surface-elevated)]">
                            <div
                              className="h-full rounded-full bg-[var(--haven-accent)] transition-all duration-300"
                              style={{ width: `${p.percent}%` }}
                            />
                          </div>
                          <p className="truncate text-[11px] text-[var(--haven-muted)]">
                            {p.current_file || t.initializing}
                          </p>
                        </div>
                      );
                    })}
                  </section>
                )}

                <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
                  <section className="glass-card rounded-2xl p-5 space-y-3">
                    <div className="flex items-center justify-between">
                      <h2 className="text-sm font-semibold">{t.backupJobs}</h2>
                      <button
                        type="button"
                        onClick={() => setNav("jobs")}
                        className="text-xs text-[var(--haven-accent)] hover:underline cursor-pointer"
                      >
                        {t.manageAll}
                      </button>
                    </div>
                    {jobs.length === 0 ? (
                      <p className="py-8 text-center text-xs text-[var(--haven-muted)]">{t.noJobsHint}</p>
                    ) : (
                      jobs.slice(0, 4).map((job) => (
                        <div
                          key={job.id}
                          className="flex items-center justify-between gap-3 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/60 px-4 py-3"
                        >
                          <div className="min-w-0">
                            <div className="flex items-center gap-2">
                              <span className="truncate text-sm font-medium">{job.name}</span>
                              {job.encryption_enabled && (
                                <Lock className="h-3.5 w-3.5 shrink-0 text-[var(--haven-accent)]" />
                              )}
                            </div>
                            <p className="text-[11px] text-[var(--haven-muted)]">
                              {targetLabel(job.target.kind)} · {backupModeLabel(job.backup_mode)} · {t.lastRun}:{" "}
                              {formatDateTime(job.last_run_at)}
                            </p>
                          </div>
                          <ButtonToProgress
                            state={btnStates[job.id] ?? "idle"}
                            progress={progressByJob[job.id]?.percent ?? 0}
                            idleLabel={t.backupNow}
                            doneLabel={t.backedUp}
                            icon={<Play className="h-3.5 w-3.5" />}
                            onClick={() => handleRunBackup(job)}
                            reducedMotion={reducedMotion}
                          />
                        </div>
                      ))
                    )}
                  </section>

                  <section className="glass-card rounded-2xl p-5 space-y-3">
                    <h2 className="text-sm font-semibold">{t.recentActivity}</h2>
                    {(stats?.recent_runs ?? []).length === 0 ? (
                      <p className="py-8 text-center text-xs text-[var(--haven-muted)]">{t.noRunsYet}</p>
                    ) : (
                      (stats?.recent_runs ?? []).slice(0, 5).map((run) => (
                        <div
                          key={run.id}
                          className="flex items-center justify-between rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/60 px-4 py-3 text-xs"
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
                                  ? "bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                                  : run.status === "failed"
                                  ? "bg-rose-500/15 text-rose-400"
                                  : "bg-amber-500/15 text-amber-400"
                              }`}
                            >
                              {run.status === "success" ? t.statusSuccess : run.status}
                            </span>
                            <div className="mt-0.5 text-[11px] text-[var(--haven-muted)]">
                              {formatBytes(run.bytes_stored)} {t.stored}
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

          {nav === "jobs" && (
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              {filteredJobs.map((job) => (
                <VelocityTilt
                  key={job.id}
                  reducedMotion={reducedMotion}
                  className="glass-card rounded-2xl p-5 space-y-4"
                >
                  <div className="flex items-start justify-between gap-3">
                    <div>
                      <div className="flex flex-wrap items-center gap-2">
                        <h3 className="text-sm font-semibold">{job.name}</h3>
                        <span className="rounded-md bg-[var(--haven-surface-elevated)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--haven-muted)]">
                          {backupModeLabel(job.backup_mode)}
                        </span>
                        {job.encryption_enabled && (
                          <span className="inline-flex items-center gap-1 rounded-md bg-[var(--haven-accent-soft)] px-1.5 py-0.5 text-[10px] font-semibold text-[var(--haven-accent)]">
                            <Lock className="h-3 w-3" />
                            {job.cipher === "aes256_gcm" ? "AES-256-GCM" : "XChaCha20"}
                          </span>
                        )}
                      </div>
                      <p className="mt-1 text-xs text-[var(--haven-muted)]">
                        {targetLabel(job.target.kind)} · {job.sources.length} {t.sourcesCount}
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
                            aria-label="Job actions"
                            className="rounded-lg border border-[var(--haven-border)] p-1.5 text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
                          >
                            <MoreHorizontal className="h-4 w-4" />
                          </button>
                        )}
                        items={[
                          {
                            label: t.edit,
                            icon: <Edit3 className="h-3.5 w-3.5" />,
                            onClick: () => {
                              setEditingJob(job);
                              setEditorOpen(true);
                            },
                          },
                          {
                            label: t.dryRunPreview,
                            icon: <Eye className="h-3.5 w-3.5" />,
                            onClick: async () => {
                              setDryRunJob(job);
                              setDryRunReport(null);
                              try {
                                const report = await havenApi.dryRunBackup(job.id);
                                setDryRunReport(report);
                              } catch (e) {
                                setDryRunJob(null);
                                notify(e instanceof Error ? e.message : String(e), "err");
                              }
                            },
                          },
                          {
                            label: t.syncSnapshots,
                            icon: <RefreshCw className="h-3.5 w-3.5" />,
                            onClick: async () => {
                              try {
                                const r = await havenApi.syncRepoSnapshots(job.id);
                                notify(`${r.snapshots_synced} snapshot(s) synced`);
                                refreshAll();
                              } catch (e) {
                                notify(e instanceof Error ? e.message : String(e), "err");
                              }
                            },
                          },
                          {
                            label: t.verifyIntegrity,
                            icon: <ShieldCheck className="h-3.5 w-3.5" />,
                            onClick: async () => {
                              try {
                                const r = await havenApi.verifyJob(job.id);
                                notify(
                                  r.ok ? `Verify OK (${r.chunks_checked} chunks)` : "Integrity error",
                                  r.ok ? "ok" : "err"
                                );
                              } catch (e) {
                                notify(e instanceof Error ? e.message : String(e), "err");
                              }
                            },
                          },
                          {
                            label: t.pruneRetention,
                            icon: <RefreshCw className="h-3.5 w-3.5" />,
                            onClick: async () => {
                              try {
                                const r = await havenApi.pruneJob(job.id);
                                notify(
                                  `Pruned ${r.snapshots_removed} snapshot(s) (${formatBytes(r.bytes_reclaimed)})`
                                );
                                refreshAll();
                              } catch (e) {
                                notify(e instanceof Error ? e.message : String(e), "err");
                              }
                            },
                          },
                          {
                            label: t.deleteJobMenu,
                            icon: <Trash2 className="h-3.5 w-3.5" />,
                            danger: true,
                            onClick: () => setDeleteTargetJobId(job.id),
                          },
                        ]}
                      />
                    </div>
                  </div>

                  <div className="rounded-xl bg-[var(--haven-bg)]/60 px-3 py-2 text-[11px] text-[var(--haven-muted)] font-mono truncate">
                    {job.sources.join(" · ")}
                  </div>

                  <div className="flex items-center justify-between pt-1">
                    <span className="text-[11px] text-[var(--haven-muted)]">
                      {t.lastRun}: {formatDateTime(job.last_run_at)}
                    </span>
                    <div className="flex items-center gap-2">
                      {deleteTargetJobId === job.id && (
                        <HoldToConfirm
                          label={t.holdToDelete}
                          onConfirm={() => handleDeleteJob(job.id)}
                          reducedMotion={reducedMotion}
                        />
                      )}
                      <ButtonToProgress
                        state={btnStates[job.id] ?? "idle"}
                        progress={progressByJob[job.id]?.percent ?? 0}
                        idleLabel={t.backupNow}
                        doneLabel={t.backedUp}
                        icon={<Play className="h-3.5 w-3.5" />}
                        onClick={() => handleRunBackup(job)}
                        reducedMotion={reducedMotion}
                      />
                    </div>
                  </div>
                </VelocityTilt>
              ))}
            </div>
          )}

          {nav === "snapshots" && (
            <div className="grid grid-cols-1 lg:grid-cols-12 gap-5">
              <section className="glass-card lg:col-span-5 rounded-2xl p-4 space-y-2.5">
                <h2 className="text-sm font-semibold px-1">
                  {t.snapshotsTitle} ({snapshots.length})
                </h2>
                {snapshots.length === 0 ? (
                  <p className="py-10 text-center text-xs text-[var(--haven-muted)]">{t.noSnapshots}</p>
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
                            ? "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)]"
                            : "border-[var(--haven-border)] bg-[var(--haven-bg)]/50 hover:border-[var(--haven-accent-border)]"
                        }`}
                      >
                        <div className="flex items-center justify-between text-xs font-semibold">
                          <span>{s.job_name}</span>
                          <span className="font-mono text-[11px] text-[var(--haven-accent)]">
                            {s.id.slice(0, 8)}
                          </span>
                        </div>
                        <div className="mt-1 flex items-center justify-between text-[11px] text-[var(--haven-muted)]">
                          <span>
                            {formatDateTime(s.created_at)} · {backupModeLabel(s.backup_mode)}
                          </span>
                          <span>
                            {s.total_files} {t.files} · {formatBytes(s.total_bytes)}
                          </span>
                        </div>
                      </button>
                    );
                  })
                )}
              </section>

              <section className="glass-card lg:col-span-7 rounded-2xl p-5 space-y-4">
                {!selectedSnap ? (
                  <div className="py-16 text-center text-xs text-[var(--haven-muted)]">
                    {t.selectSnapshotHint}
                  </div>
                ) : (
                  <>
                    <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--haven-border)] pb-3">
                      <div>
                        <h2 className="text-sm font-semibold">{selectedSnap.job_name}</h2>
                        <p className="text-[11px] text-[var(--haven-muted)]">
                          {formatDateTime(selectedSnap.created_at)} · {formatBytes(selectedSnap.stored_bytes)}{" "}
                          {t.stored} ({t.original}: {formatBytes(selectedSnap.total_bytes)})
                        </p>
                      </div>
                      <div className="flex items-center gap-2">
                        <SearchExpand
                          value={fileQuery}
                          onChange={setFileQuery}
                          placeholder={t.filterFiles}
                          reducedMotion={reducedMotion}
                        />
                        <MagneticButton
                          onClick={() => setRestoreOpen(true)}
                          reducedMotion={reducedMotion}
                          className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-3 py-2 text-xs font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
                        >
                          <RotateCcw className="h-3.5 w-3.5" />
                          {t.restore}
                        </MagneticButton>
                        <HoldToConfirm
                          label={t.deleteBtn}
                          holdingLabel={t.deletingSnap}
                          onConfirm={async () => {
                            await havenApi.deleteSnapshot(selectedSnap.job_id, selectedSnap.id);
                            setSelectedSnap(null);
                            setInspectedSnap(null);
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
                      <SnapshotTree
                        files={inspectedSnap?.files ?? []}
                        query={fileQuery}
                        selectedPaths={selectedFiles}
                        t={t}
                        onChangeSelected={setSelectedFiles}
                        onOpenVersions={(relPath) => setVersionsFile(relPath)}
                      />
                    </SkeletonHandoff>
                  </>
                )}
              </section>
            </div>
          )}

          {nav === "stats" && (
            <section className="glass-card rounded-2xl p-5 space-y-4">
              <h2 className="text-sm font-semibold">{t.statsTitle}</h2>
              {Object.entries(stats?.storage_by_job ?? {}).map(([name, [orig, stored]]) => {
                const ratio = orig > 0 ? Math.max(4, Math.min(100, (stored / orig) * 100)) : 0;
                const savedPct = orig > 0 ? ((orig - stored) / orig) * 100 : 0;
                return (
                  <div key={name} className="space-y-1.5">
                    <div className="flex items-center justify-between text-xs">
                      <span className="font-medium">{name}</span>
                      <span className="text-[var(--haven-muted)]">
                        {formatBytes(stored)} {t.stored} / {formatBytes(orig)} (
                        <strong className="text-[var(--haven-accent)]">
                          {savedPct.toFixed(1)} % {t.savedPct}
                        </strong>
                        )
                      </span>
                    </div>
                    <div className="h-3 w-full rounded-full bg-[var(--haven-surface-elevated)] overflow-hidden">
                      <div
                        className="h-full rounded-full bg-[var(--haven-accent)]"
                        style={{ width: `${ratio}%` }}
                      />
                    </div>
                  </div>
                );
              })}
            </section>
          )}

          {nav === "logs" && (
            <section className="glass-card rounded-2xl p-5">
              <div className="thin-scroll max-h-[540px] overflow-y-auto divide-y divide-[var(--haven-border)] font-mono text-xs">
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
                          : "bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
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

          {nav === "settings" && settings && (
            <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
              <section className="glass-card rounded-2xl p-5 space-y-4">
                <h2 className="text-sm font-semibold">{t.settingsDaemonTitle}</h2>
                <ToggleSquash
                  checked={settings.autostart_daemon}
                  onChange={(v) => handleUpdateSetting("autostart_daemon", v)}
                  label={t.autostartDaemon}
                  description={t.autostartDaemonDesc}
                  reducedMotion={reducedMotion}
                />
                <ToggleSquash
                  checked={settings.reduced_motion}
                  onChange={(v) => handleUpdateSetting("reduced_motion", v)}
                  label={t.reducedMotion}
                  description={t.reducedMotionDesc}
                  reducedMotion={reducedMotion}
                />
                <div className="flex items-center justify-between pt-2 border-t border-[var(--haven-border)]">
                  <span className="text-sm font-medium">{t.themeLabel}</span>
                  <div className="inline-flex rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] p-0.5 text-xs">
                    {(
                      [
                        ["system", t.themeSystem],
                        ["light", t.themeLight],
                        ["dark", t.themeDark],
                      ] as const
                    ).map(([m, lbl]) => (
                      <button
                        key={m}
                        type="button"
                        onClick={() => handleUpdateSetting("theme", m)}
                        className={`rounded-md px-3 py-1 font-medium cursor-pointer ${
                          settings.theme === m
                            ? "bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                            : "text-[var(--haven-muted)]"
                        }`}
                      >
                        {lbl}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="flex items-center justify-between">
                  <span className="text-sm font-medium">{t.languageLabel}</span>
                  <div className="inline-flex rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] p-0.5 text-xs">
                    {(["de", "en"] as const).map((code) => (
                      <button
                        key={code}
                        type="button"
                        onClick={() => handleUpdateSetting("language", code)}
                        className={`rounded-md px-3 py-1 font-medium cursor-pointer ${
                          lang === code
                            ? "bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                            : "text-[var(--haven-muted)]"
                        }`}
                      >
                        {code === "de" ? "Deutsch" : "English"}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="pt-2 border-t border-[var(--haven-border)]">
                  <button
                    type="button"
                    onClick={() => setForceOnboarding(true)}
                    className="inline-flex items-center gap-2 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
                  >
                    <Wand2 className="h-3.5 w-3.5 text-[var(--haven-accent)]" />
                    {t.openSetupAssistant}
                  </button>
                </div>
              </section>

              <section className="glass-card rounded-2xl p-5 space-y-4">
                <h2 className="text-sm font-semibold">{t.settingsNotifTitle}</h2>
                <ToggleSquash
                  checked={settings.check_updates_automatically}
                  onChange={(v) => handleUpdateSetting("check_updates_automatically", v)}
                  label={t.autoCheckUpdates}
                  description={t.autoCheckUpdatesDesc}
                  reducedMotion={reducedMotion}
                />
                <ToggleSquash
                  checked={settings.notify_on_update}
                  onChange={(v) => handleUpdateSetting("notify_on_update", v)}
                  label={t.notifyUpdate}
                  reducedMotion={reducedMotion}
                />
                <ToggleSquash
                  checked={settings.notify_on_failure}
                  onChange={(v) => handleUpdateSetting("notify_on_failure", v)}
                  label={t.notifyFailure}
                  reducedMotion={reducedMotion}
                />
                <div className="space-y-2.5 pt-2 border-t border-[var(--haven-border)]">
                  <div>
                    <div className="flex items-center justify-between mb-1">
                      <label className="text-xs text-[var(--haven-muted)]">{t.webhookLabel}</label>
                      <button
                        type="button"
                        onClick={() => handleTestNotif("webhook")}
                        className="text-[11px] font-medium text-[var(--haven-accent)] hover:underline cursor-pointer"
                      >
                        {t.sendTest}
                      </button>
                    </div>
                    <input
                      value={settings.webhook_url ?? ""}
                      onChange={(e) => handleUpdateSetting("webhook_url", e.target.value)}
                      placeholder="https://discord.com/api/webhooks/..."
                      className="w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-1.5 text-xs focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                  </div>
                  <div>
                    <div className="flex items-center justify-between mb-1">
                      <label className="text-xs text-[var(--haven-muted)]">{t.ntfyTopicLabel}</label>
                      <button
                        type="button"
                        onClick={() => handleTestNotif("ntfy")}
                        className="text-[11px] font-medium text-[var(--haven-accent)] hover:underline cursor-pointer"
                      >
                        {t.sendTest}
                      </button>
                    </div>
                    <input
                      value={settings.ntfy_topic ?? ""}
                      onChange={(e) => handleUpdateSetting("ntfy_topic", e.target.value)}
                      placeholder="haven-alerts"
                      className="w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-1.5 text-xs focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                  </div>
                  <div className="flex justify-end">
                    <button
                      type="button"
                      onClick={() => handleTestNotif("desktop")}
                      className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-2.5 py-1 text-[11px] font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
                    >
                      {t.testDesktop}
                    </button>
                  </div>
                </div>
                <div className="pt-2 flex items-center justify-between border-t border-[var(--haven-border)]">
                  <span className="text-xs text-[var(--haven-muted)]">
                    {t.installedVersion}: <strong>v{daemonStatus?.version ?? "0.3.0"}</strong>
                  </span>
                  <ButtonToProgress
                    state={updateBtnState}
                    idleLabel={t.checkUpdates}
                    runningLabel={t.checkingGithub}
                    doneLabel={t.checked}
                    icon={<RefreshCw className="h-3.5 w-3.5" />}
                    onClick={handleCheckUpdates}
                    reducedMotion={reducedMotion}
                  />
                </div>
              </section>

              <section className="glass-card lg:col-span-2 rounded-2xl p-5 space-y-4">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <Mail className="h-4 w-4 text-[var(--haven-accent)]" />
                    <h2 className="text-sm font-semibold">{t.smtpTitle}</h2>
                  </div>
                  <button
                    type="button"
                    onClick={() => handleTestNotif("smtp")}
                    className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-1.5 text-xs font-medium text-[var(--haven-accent)] hover:border-[var(--haven-accent-border)] cursor-pointer"
                  >
                    {t.sendTest}
                  </button>
                </div>
                <ToggleSquash
                  checked={settings.smtp?.enabled ?? false}
                  onChange={(v) =>
                    handleUpdateSetting("smtp", { ...settings.smtp, enabled: v })
                  }
                  label={t.smtpEnable}
                  reducedMotion={reducedMotion}
                />
                {settings.smtp?.enabled && (
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-3 text-xs">
                    <input
                      value={settings.smtp.host}
                      onChange={(e) =>
                        handleUpdateSetting("smtp", { ...settings.smtp, host: e.target.value })
                      }
                      placeholder={t.smtpHost}
                      className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                    <input
                      type="number"
                      value={settings.smtp.port}
                      onChange={(e) =>
                        handleUpdateSetting("smtp", {
                          ...settings.smtp,
                          port: Number(e.target.value) || 587,
                        })
                      }
                      placeholder={t.smtpPort}
                      className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                    <div className="flex items-center">
                      <ToggleSquash
                        checked={settings.smtp.starttls}
                        onChange={(v) =>
                          handleUpdateSetting("smtp", { ...settings.smtp, starttls: v })
                        }
                        label={t.smtpStarttls}
                        reducedMotion={reducedMotion}
                      />
                    </div>
                    <input
                      value={settings.smtp.username}
                      onChange={(e) =>
                        handleUpdateSetting("smtp", { ...settings.smtp, username: e.target.value })
                      }
                      placeholder={t.smtpUser}
                      className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                    <input
                      type="password"
                      value={settings.smtp.password ?? ""}
                      onChange={(e) =>
                        handleUpdateSetting("smtp", { ...settings.smtp, password: e.target.value })
                      }
                      placeholder={t.smtpPass}
                      className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                    <div />
                    <input
                      value={settings.smtp.from}
                      onChange={(e) =>
                        handleUpdateSetting("smtp", { ...settings.smtp, from: e.target.value })
                      }
                      placeholder={t.smtpFrom}
                      className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                    <input
                      value={settings.smtp.to}
                      onChange={(e) =>
                        handleUpdateSetting("smtp", { ...settings.smtp, to: e.target.value })
                      }
                      placeholder={t.smtpTo}
                      className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 md:col-span-2 focus:border-[var(--haven-accent)] focus:outline-none"
                    />
                  </div>
                )}
              </section>

              <section className="glass-card lg:col-span-2 rounded-2xl p-5 space-y-4">
                <h2 className="text-sm font-semibold">{t.exportImportTitle}</h2>
                <p className="text-xs text-[var(--haven-muted)]">{t.exportImportDesc}</p>
                <div className="grid grid-cols-1 md:grid-cols-2 gap-4 items-center">
                  <input
                    type="password"
                    value={exportPassphrase}
                    onChange={(e) => setExportPassphrase(e.target.value)}
                    placeholder={t.exportPassPlaceholder}
                    className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-xs text-[var(--haven-text)] focus:border-[var(--haven-accent)] focus:outline-none"
                  />
                  <ToggleSquash
                    checked={exportIncludeSecrets}
                    onChange={setExportIncludeSecrets}
                    label={t.includeSecrets}
                    reducedMotion={reducedMotion}
                  />
                </div>
                <div className="flex flex-wrap gap-3">
                  <MagneticButton
                    onClick={handleExportSettings}
                    reducedMotion={reducedMotion}
                    className="inline-flex items-center gap-2 rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-4 py-2 text-xs font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
                  >
                    <Download className="h-3.5 w-3.5" />
                    {t.exportSettings}
                  </MagneticButton>
                  <label className="inline-flex items-center gap-2 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-4 py-2 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer">
                    <Upload className="h-3.5 w-3.5" />
                    {t.importSettings}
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
      </div>

      {/* First-Run Setup Assistant (Synvero-style OnboardingModal) */}
      {settings && (!settings.onboarding_completed || forceOnboarding) && (
        <OnboardingModal
          settings={settings}
          t={t}
          onChange={handleSaveSettings}
          onComplete={async () => {
            await handleSaveSettings({ ...settings, onboarding_completed: true });
            setForceOnboarding(false);
          }}
        />
      )}

      <JobEditorModal
        open={editorOpen}
        initialJob={editingJob}
        t={t}
        onClose={() => setEditorOpen(false)}
        onSave={handleSaveJob}
        reducedMotion={reducedMotion}
      />

      <RestoreModal
        open={restoreOpen}
        jobId={selectedSnap?.job_id ?? ""}
        snapshotId={restoreOverrideSnapId ?? selectedSnap?.id ?? ""}
        selectedPaths={selectedFiles}
        sourceRoots={inspectedSnap?.source_roots ?? selectedSnap?.source_roots}
        t={t}
        onClose={() => {
          setRestoreOpen(false);
          setRestoreOverrideSnapId(null);
        }}
        onRestore={handleRestore}
        reducedMotion={reducedMotion}
      />

      <FileVersionsModal
        open={Boolean(versionsFile && selectedSnap)}
        jobId={selectedSnap?.job_id ?? ""}
        relPath={versionsFile ?? ""}
        t={t}
        onClose={() => setVersionsFile(null)}
        onPickVersionRestore={(snapId, relPath) => {
          setRestoreOverrideSnapId(snapId);
          setSelectedFiles([relPath]);
          setRestoreOpen(true);
        }}
      />

      <ImportRepoModal
        open={importOpen}
        t={t}
        reducedMotion={reducedMotion}
        onClose={() => setImportOpen(false)}
        onImported={async (msg) => {
          notify(msg);
          await refreshAll();
        }}
      />

      <DryRunModal
        open={Boolean(dryRunJob)}
        jobName={dryRunJob?.name ?? ""}
        report={dryRunReport}
        t={t}
        reducedMotion={reducedMotion}
        onClose={() => {
          setDryRunJob(null);
          setDryRunReport(null);
        }}
        onStartNow={() => {
          if (dryRunJob) void handleRunBackup(dryRunJob);
        }}
      />

      <HelpAboutModal
        open={aboutOpen}
        daemonStatus={daemonStatus}
        t={t}
        onClose={() => setAboutOpen(false)}
        onExportDiagnostics={handleExportDiagnostics}
      />

      {toast && (
        <div
          role="status"
          aria-live="polite"
          className={`fixed bottom-5 right-5 z-50 rounded-xl border px-4 py-2.5 text-xs font-medium shadow-xl ${
            toast.kind === "err"
              ? "border-rose-500/40 bg-rose-950/90 text-rose-200"
              : "border-[var(--haven-accent-border)] bg-[var(--haven-surface-elevated)] text-[var(--haven-text)]"
          }`}
        >
          {toast.text}
        </div>
      )}
    </div>
  );
}
export default App;
