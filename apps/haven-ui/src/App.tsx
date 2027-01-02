import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { motion } from "motion/react";
import {
  Activity,
  Archive,
  BarChart3,
  CheckCircle2,
  Disc,
  Edit3,
  ExternalLink,
  Eye,
  FolderArchive,
  HardDrive,
  HelpCircle,
  LayoutDashboard,
  Lock,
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
  Square,
  Sun,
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
  DryRunBackupReport,
  LogEntry,
  Snapshot,
  SnapshotSummary,
  UpdateInfo,
  UpdateProgressEvent,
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
  BadgePop,
  ButtonToProgress,
  EASE_CALM,
  HoldToConfirm,
  NumberOdometer,
  OriginAwareMenu,
  type ProgressButtonState,
  SearchExpand,
  SkeletonHandoff,
  type ToastItem,
  ToastStack,
  ToggleSquash,
  VelocityTilt,
} from "./components/interactions";
import { JobEditorModal } from "./components/JobEditorModal";
import { RestoreModal } from "./components/RestoreModal";
import { HelpAboutModal } from "./components/HelpAboutModal";
import { SnapshotTree } from "./components/SnapshotTree";
import { FileVersionsModal } from "./components/FileVersionsModal";
import { ImportRepoModal } from "./components/ImportRepoModal";
import { DryRunModal } from "./components/DryRunModal";
import { SettingsView } from "./components/SettingsView";
import { AnalyticsCharts } from "./components/AnalyticsCharts";
import { DisksView } from "./components/DisksView";
import type { MountedSnapshotInfo } from "./types";

type NavTab = "overview" | "jobs" | "snapshots" | "disks" | "stats" | "settings";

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
  const [fileQuery, setFileQuery] = useState("");
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingJob, setEditingJob] = useState<BackupJob | null>(null);
  const [deleteTargetJobId, setDeleteTargetJobId] = useState<string | null>(null);
  const [aboutOpen, setAboutOpen] = useState(false);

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
  const [exportIncludeJobs, setExportIncludeJobs] = useState(true);
  const [exportIncludeSettings, setExportIncludeSettings] = useState(true);
  const [exportIncludeSecrets, setExportIncludeSecrets] = useState(false);
  const [checkBtnState, setCheckBtnState] = useState<ProgressButtonState>("idle");
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const windowShownRef = useRef(false);
  const daemonBootedRef = useRef(false);
  const notifiedUpdateVersionRef = useRef<string | null>(null);

  const [mounts, setMounts] = useState<MountedSnapshotInfo[]>([]);
  const [mountingSnap, setMountingSnap] = useState(false);

  const lang: Lang = settings?.language === "en" ? "en" : "de";
  const t = useMemo(() => getDict(lang), [lang]);
  const reducedMotion = settings?.reduced_motion ?? false;

  const dismissToast = useCallback((id: string) => {
    setToasts((cur) => cur.filter((item) => item.id !== id));
  }, []);

  const notify = useCallback((text: string, kind: "ok" | "info" | "warn" | "err" = "ok") => {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    setToasts((cur) => [...cur.slice(-3), { id, kind, text }]);
    setTimeout(() => {
      setToasts((cur) => cur.filter((item) => item.id !== id));
    }, 5200);
  }, []);

  const refreshAll = useCallback(async () => {
    try {
      if (!daemonBootedRef.current) {
        daemonBootedRef.current = true;
        await havenApi.ensureDaemon();
      }
      const [st, jb, sn, dash, lg, cfg, mnts] = await Promise.all([
        havenApi.status(),
        havenApi.listJobs(),
        havenApi.listSnapshots(),
        havenApi.getStats(),
        havenApi.listLogs(150),
        havenApi.getSettings(),
        havenApi.listMounts().catch(() => [] as MountedSnapshotInfo[]),
      ]);
      setDaemonStatus(st);
      setJobs(jb);
      setSnapshots(sn);
      setStats(dash);
      setLogs(lg);
      setSettings(cfg);
      setMounts(mnts);
      if (st.update_info) setUpdateInfo(st.update_info);
    } catch (e) {
      setDaemonStatus(null);
      notify(e instanceof Error ? e.message : "Daemon unavailable", "err");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    refreshAll();
    const timer = setInterval(() => {
      havenApi
        .status()
        .then((st) => {
          setDaemonStatus(st);
          if (st.update_info) setUpdateInfo(st.update_info);
        })
        .catch(() => {
          setDaemonStatus(null);
        });
    }, 8000);
    return () => clearInterval(timer);
  }, [refreshAll]);

  // Apply Light/Dark theme + Windows 11 DWM Caption Color + Anti-Flash window.show()
  useEffect(() => {
    const root = document.documentElement;
    root.lang = lang;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");

    const applyTheme = async () => {
      const mode = settings?.theme ?? "system";
      const isDark = mode === "dark" || (mode === "system" && mq.matches);
      root.classList.toggle("dark", isDark);

      try {
        await havenApi.setWindowTheme(isDark);
      } catch {
        // Ignore outside Tauri
      }

      if (!windowShownRef.current && settings !== null) {
        windowShownRef.current = true;
        requestAnimationFrame(() => {
          void havenApi.showMainWindow();
        });
      }
    };

    void applyTheme();
    const onSystemChange = () => {
      void applyTheme();
    };
    mq.addEventListener("change", onSystemChange);
    return () => mq.removeEventListener("change", onSystemChange);
  }, [settings, lang]);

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
          notify(
            `${fin.job_name}: ${fin.message}`,
            fin.status === "success" ? "ok" : fin.status === "cancelled" ? "info" : "err"
          );
          refreshAll();
        } else if (evt.event === "update_available") {
          setUpdateInfo(evt.payload as UpdateInfo);
        } else if (evt.event === "update_progress") {
          setUpdateProgress(evt.payload as UpdateProgressEvent);
        }
      })
      .then((fn) => {
        unlisten = fn;
      });
    return () => {
      unlisten?.();
    };
  }, [notify, refreshAll]);

  // Fire a single deduplicated info toast whenever a new version is discovered
  useEffect(() => {
    if (
      updateInfo?.update_available &&
      updateInfo.latest_version &&
      notifiedUpdateVersionRef.current !== updateInfo.latest_version
    ) {
      notifiedUpdateVersionRef.current = updateInfo.latest_version;
      notify(`${t.updateAvailable}: Haven v${updateInfo.latest_version}`, "info");
    }
  }, [updateInfo, notify, t.updateAvailable]);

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

  const handleTestNotif = async (channel: "desktop" | "webhook" | "ntfy" | "gotify" | "smtp") => {
    try {
      const msg = await havenApi.testNotification(channel);
      notify(msg);
    } catch (e) {
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleCheckUpdates = async () => {
    setCheckBtnState("running");
    try {
      const info = await havenApi.checkUpdates();
      setUpdateInfo(info);
      setCheckBtnState("done");
      notify(
        info.update_available ? `v${info.latest_version}` : `Haven v${info.current_version} — up to date`
      );
      setTimeout(() => setCheckBtnState("idle"), 2400);
    } catch (e) {
      setCheckBtnState("idle");
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleInstallUpdate = async () => {
    setInstallingUpdate(true);
    setUpdateProgress({
      phase: "downloading",
      downloaded_bytes: 0,
      total_bytes: null,
      percent: 4,
    });
    try {
      const res = await havenApi.installUpdate();
      if (!res.started) {
        setInstallingUpdate(false);
        setUpdateProgress(null);
        if (updateInfo?.release_url) {
          await havenApi.openExternal(updateInfo.release_url);
        }
      }
    } catch (e) {
      setInstallingUpdate(false);
      setUpdateProgress(null);
      notify(e instanceof Error ? e.message : String(e), "err");
    }
  };

  const handleExportSettings = async () => {
    try {
      const res = await havenApi.exportSettings(
        exportIncludeSecrets,
        exportPassphrase || undefined,
        exportIncludeJobs,
        exportIncludeSettings
      );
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

  const navItems: { id: NavTab; label: string; icon: React.ReactNode; badge?: number }[] = [
    { id: "overview", label: t.navOverview, icon: <LayoutDashboard className="h-4 w-4" /> },
    { id: "jobs", label: t.navJobs, icon: <HardDrive className="h-4 w-4" />, badge: jobs.length },
    { id: "snapshots", label: t.navSnapshots, icon: <Archive className="h-4 w-4" /> },
    { id: "disks", label: t.navDisks, icon: <Disc className="h-4 w-4" /> },
    { id: "stats", label: t.navStats, icon: <BarChart3 className="h-4 w-4" /> },
    { id: "settings", label: t.navSettings, icon: <SettingsIcon className="h-4 w-4" /> },
  ];

  const activeProgressList = Object.values(progressByJob);
  const currentTitle = navItems.find((n) => n.id === nav)?.label ?? "Haven";

  const handleChangeTheme = (
    nextTheme: AppSettings["theme"],
    e?: React.MouseEvent<HTMLElement>
  ) => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const sysReduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const isNextDark = nextTheme === "dark" || (nextTheme === "system" && mq.matches);

    const applyNextTheme = () => {
      document.documentElement.classList.toggle("dark", isNextDark);
      void handleUpdateSetting("theme", nextTheme);
    };

    const docWithVt = document as Document & {
      startViewTransition?: (cb: () => void) => { ready: Promise<void> };
    };

    if (!reducedMotion && !sysReduced && docWithVt.startViewTransition && e?.currentTarget) {
      const rect = e.currentTarget.getBoundingClientRect();
      const x = rect.left + rect.width / 2;
      const y = rect.top + rect.height / 2;
      const endRadius = Math.hypot(
        Math.max(x, window.innerWidth - x),
        Math.max(y, window.innerHeight - y)
      );
      const transition = docWithVt.startViewTransition(() => applyNextTheme());
      void transition.ready.then(() => {
        document.documentElement.animate(
          {
            clipPath: [
              `circle(0px at ${x}px ${y}px)`,
              `circle(${endRadius}px at ${x}px ${y}px)`,
            ],
          },
          {
            duration: 580,
            easing: "cubic-bezier(0.25, 0.8, 0.25, 1)",
            pseudoElement: "::view-transition-new(root)",
          }
        );
      });
    } else {
      applyNextTheme();
    }
  };

  const cycleTheme = (e: React.MouseEvent<HTMLButtonElement>) => {
    const order: AppSettings["theme"][] = ["system", "light", "dark"];
    const cur = settings?.theme ?? "system";
    const next = order[(order.indexOf(cur) + 1) % order.length];
    handleChangeTheme(next, e);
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
              <div className="text-base font-bold tracking-tight leading-tight">Haven</div>
              <p className="truncate text-[11px] text-[var(--haven-muted)] mt-0.5">{t.subtitle}</p>
            </div>
          </div>

          {/* Vertical Gliding Navigation (Sky-Blue #0284c7 active pill, 250ms calm ease) */}
          <nav className="space-y-1" aria-label="Main navigation">
            {navItems.map((item) => {
              const active = nav === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setNav(item.id)}
                  className={`relative flex h-10 w-full items-center justify-between rounded-xl px-3.5 text-sm font-medium transition-colors cursor-pointer ${
                    active
                      ? "text-white"
                      : "text-slate-600 dark:text-slate-300 hover:text-slate-900 dark:hover:text-slate-100"
                  }`}
                >
                  {active && (
                    <motion.span
                      layoutId={reducedMotion ? undefined : "haven-sidebar-pill"}
                      transition={{ duration: 0.25, ease: EASE_CALM }}
                      className="absolute inset-0 rounded-xl bg-sky-600 shadow-xs"
                    />
                  )}
                  <span className="relative z-10 inline-flex items-center gap-2.5">
                    {item.icon}
                    {item.label}
                  </span>
                  {item.badge !== undefined && item.badge > 0 && (
                    <span className="relative z-10">
                      <BadgePop
                        value={item.badge}
                        active={active}
                        reducedMotion={reducedMotion}
                      />
                    </span>
                  )}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Bottom Clickable Daemon Status & Quick Controls */}
        <div className="space-y-2.5 border-t border-[var(--haven-border)] pt-3">
          <button
            type="button"
            onClick={() => setNav("settings")}
            title={t.navSettings}
            className="glass-surface flex h-10 w-full items-center justify-between rounded-xl px-3.5 text-xs hover:border-sky-600/40 transition cursor-pointer"
          >
            <span className="inline-flex items-center gap-2 font-medium text-slate-900 dark:text-slate-100">
              <span
                className={`h-2 w-2 rounded-full ${
                  daemonStatus
                    ? "bg-emerald-600 dark:bg-emerald-400"
                    : "bg-slate-400 dark:bg-slate-500"
                }`}
              />
              Daemon
            </span>
            <span className="text-slate-500 dark:text-slate-400 tabular-nums">
              {daemonStatus
                ? formatBytes(daemonStatus.memory_bytes)
                : lang === "de"
                  ? "Gestoppt"
                  : "Stopped"}
            </span>
          </button>

          <div className="flex items-center justify-between gap-1.5">
            <button
              type="button"
              onClick={() => handleUpdateSetting("language", lang === "de" ? "en" : "de")}
              title={t.languageLabel}
              className="glass-surface flex h-10 flex-1 items-center justify-center rounded-xl text-xs font-semibold uppercase text-slate-600 dark:text-slate-300 hover:border-sky-600/40 hover:text-slate-900 dark:hover:text-slate-100 transition cursor-pointer"
            >
              {lang}
            </button>
            <button
              type="button"
              onClick={cycleTheme}
              title={t.themeLabel}
              className="glass-surface flex h-10 flex-1 items-center justify-center rounded-xl text-slate-600 dark:text-slate-300 hover:border-sky-600/40 hover:text-slate-900 dark:hover:text-slate-100 transition cursor-pointer"
            >
              {settings?.theme === "light" ? (
                <Sun className="h-4 w-4" />
              ) : settings?.theme === "dark" ? (
                <Moon className="h-4 w-4" />
              ) : (
                <Monitor className="h-4 w-4" />
              )}
            </button>
            <button
              type="button"
              onClick={() => setAboutOpen(true)}
              title={t.helpAbout}
              className="glass-surface flex h-10 flex-1 items-center justify-center rounded-xl text-slate-600 dark:text-slate-300 hover:border-sky-600/40 hover:text-slate-900 dark:hover:text-slate-100 transition cursor-pointer"
            >
              <HelpCircle className="h-4 w-4" />
            </button>
          </div>
        </div>
      </aside>

      {/* Main Content Area */}
      <div className="flex flex-1 flex-col overflow-hidden">
        <main className="no-scrollbar flex-1 overflow-y-auto px-7 py-6 space-y-5">
          {updateInfo?.update_available && (
            <div className="mb-5 space-y-3 rounded-2xl border border-sky-200/80 bg-sky-50/85 px-5 py-4 text-sm text-sky-900 backdrop-blur-md dark:border-sky-400/20 dark:bg-sky-500/10 dark:text-sky-200">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <span>
                  <strong>{t.updateAvailable}:</strong> Haven v{updateInfo.latest_version}
                </span>
                <div className="flex items-center gap-3">
                  <button
                    type="button"
                    disabled={installingUpdate}
                    onClick={() => void handleInstallUpdate()}
                    className="inline-flex h-10 shrink-0 items-center gap-1.5 rounded-xl bg-sky-600 px-4 text-sm font-semibold text-white transition hover:bg-sky-500 disabled:opacity-50 cursor-pointer"
                  >
                    {installingUpdate ? t.updatingNow : t.updateNow}
                  </button>
                  <button
                    type="button"
                    onClick={() => void havenApi.openExternal(updateInfo.release_url)}
                    className="inline-flex h-10 shrink-0 items-center gap-1.5 px-2 text-sm font-semibold text-sky-700 hover:underline dark:text-sky-300 cursor-pointer"
                  >
                    {t.downloadUpdate}
                    <ExternalLink className="h-4 w-4" />
                  </button>
                </div>
              </div>
              {updateProgress && (
                <div className="space-y-1">
                  <div className="flex items-center justify-between text-[11px] font-medium">
                    <span>
                      {updateProgress.phase === "verifying"
                        ? t.updatePhaseVerifying
                        : updateProgress.phase === "installing"
                          ? t.updatePhaseInstalling
                          : `${t.updatePhaseDownloading}${
                              updateProgress.total_bytes
                                ? ` (${formatBytes(updateProgress.downloaded_bytes)} / ${formatBytes(updateProgress.total_bytes)})`
                                : updateProgress.downloaded_bytes > 0
                                  ? ` (${formatBytes(updateProgress.downloaded_bytes)})`
                                  : "…"
                            }`}
                    </span>
                    <span className="tabular-nums">{updateProgress.percent}%</span>
                  </div>
                  <div className="h-2 w-full overflow-hidden rounded-full bg-sky-200/70 dark:bg-sky-950/70">
                    <div
                      className="h-full rounded-full bg-sky-600 transition-all duration-150 dark:bg-sky-400"
                      style={{ width: `${Math.max(4, updateProgress.percent)}%` }}
                    />
                  </div>
                </div>
              )}
            </div>
          )}
          {nav !== "settings" && (
            <div className="flex min-h-10 flex-wrap items-center justify-between gap-3">
              <h1 className="text-2xl font-semibold tracking-tight text-slate-900 dark:text-slate-100">
                {currentTitle}
              </h1>
              {nav === "overview" && (
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void refreshAll()}
                    className="glass-surface inline-flex h-10 items-center gap-2 rounded-xl px-4 text-sm font-medium text-slate-900 dark:text-slate-100 hover:border-sky-600/40 transition cursor-pointer"
                  >
                    <RefreshCw className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                    {t.refresh}
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setEditingJob(null);
                      setEditorOpen(true);
                    }}
                    className="inline-flex h-10 items-center gap-2 rounded-xl bg-sky-600 hover:bg-sky-500 px-4 text-sm font-medium text-white shadow-xs transition cursor-pointer"
                  >
                    <Plus className="h-4 w-4" />
                    {t.newBackup}
                  </button>
                </div>
              )}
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
                    className="glass-surface inline-flex h-10 items-center gap-2 rounded-xl px-4 text-sm font-medium text-slate-900 dark:text-slate-100 hover:border-sky-600/40 transition cursor-pointer"
                  >
                    <Upload className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                    {t.importRepo}
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setEditingJob(null);
                      setEditorOpen(true);
                    }}
                    className="inline-flex h-10 items-center gap-2 rounded-xl bg-sky-600 hover:bg-sky-500 px-4 text-sm font-medium text-white shadow-xs transition cursor-pointer"
                  >
                    <Plus className="h-4 w-4" />
                    {t.newBackup}
                  </button>
                </div>
              )}
            </div>
          )}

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
                      <div className="flex items-center justify-between text-xs text-slate-500 dark:text-slate-400">
                        <span>{kpi.label}</span>
                        {kpi.icon}
                      </div>
                      <div className="mt-2 text-2xl font-bold tracking-tight text-slate-900 dark:text-slate-100">
                        <NumberOdometer value={kpi.value} reducedMotion={reducedMotion} />
                      </div>
                      <div className="mt-1 text-xs text-slate-500 dark:text-slate-400">{kpi.sub}</div>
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
                              {targetLabel(job.target.kind, lang)} · {backupModeLabel(job.backup_mode)} · {t.lastRun}:{" "}
                              {formatDateTime(job.last_run_at, lang)}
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
                              {formatDateTime(run.started_at, lang)} · {formatDuration(run.duration_ms)}
                            </div>
                          </div>
                          <div className="text-right">
                            <span
                              className={`inline-block rounded-full px-2.5 py-0.5 text-[11px] font-medium ${
                                run.status === "success"
                                  ? "bg-emerald-600/12 text-emerald-600 dark:text-emerald-400"
                                  : run.status === "failed"
                                  ? "bg-rose-600/12 text-rose-600 dark:text-rose-400"
                                  : "bg-amber-600/12 text-amber-600 dark:text-amber-400"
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

          {nav === "jobs" &&
            (filteredJobs.length === 0 ? (
              <section className="glass-card rounded-2xl p-10 text-center flex flex-col items-center justify-center space-y-3">
                <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]">
                  <HardDrive className="h-6 w-6" />
                </div>
                <h2 className="text-base font-semibold">{t.emptyJobsTitle}</h2>
                <p className="max-w-md text-xs text-[var(--haven-muted)]">{t.emptyJobsDesc}</p>
              </section>
            ) : (
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              {filteredJobs.map((job) => (
                <div
                  key={job.id}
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
                        {targetLabel(job.target.kind, lang)} · {job.sources.length} {t.sourcesCount}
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
                                if (r.empty_repository) {
                                  notify(
                                    lang === "de"
                                      ? "Keine Sicherungen im Repository gefunden"
                                      : "No backups found in repository",
                                    "info"
                                  );
                                } else if (!r.ok && r.owned_snapshots_checked === 0) {
                                  notify(
                                    lang === "de"
                                      ? "Keine eigenen Sicherungen für diesen Auftrag im Repository"
                                      : "No snapshots owned by this job in repository",
                                    "err"
                                  );
                                } else if (!r.ok && r.owned_complete_snapshots === 0 && (r.partial_snapshots?.length ?? 0) > 0) {
                                  notify(
                                    lang === "de"
                                      ? `Nur unvollständige Sicherungen vorhanden (${r.partial_snapshots?.length} Teilsicherung)`
                                      : `Only partial snapshots present (${r.partial_snapshots?.length} incomplete)`,
                                    "err"
                                  );
                                } else {
                                  notify(
                                    r.ok ? `Verify OK (${r.chunks_checked} chunks)` : "Integrity error",
                                    r.ok ? "ok" : "err"
                                  );
                                }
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
                                if (r.deletion_errors && r.deletion_errors.length > 0) {
                                  notify(
                                    `Prune finished with ${r.deletion_errors.length} deletion error(s): ${r.deletion_errors[0]}`,
                                    "err"
                                  );
                                } else {
                                  notify(
                                    `Pruned ${r.snapshots_removed} snapshot(s) (${formatBytes(r.bytes_reclaimed)})`
                                  );
                                }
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
                      {t.lastRun}: {formatDateTime(job.last_run_at, lang)}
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
                </div>
              ))}
            </div>
            ))}

          {nav === "snapshots" &&
            (snapshots.length === 0 ? (
              <section className="glass-card rounded-2xl p-10 text-center flex flex-col items-center justify-center space-y-3">
                <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]">
                  <Archive className="h-6 w-6" />
                </div>
                <h2 className="text-base font-semibold">{t.noSnapshots}</h2>
                <p className="max-w-md text-xs text-[var(--haven-muted)]">{t.emptySnapshotsDesc}</p>
              </section>
            ) : (
            <div className="grid grid-cols-1 lg:grid-cols-12 gap-5">
              <section className="glass-card lg:col-span-5 rounded-2xl p-4 space-y-2.5">
                <h2 className="text-sm font-semibold px-1">
                  {t.snapshotsTitle} ({snapshots.length})
                </h2>
                {snapshots.map((s) => {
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
                          {formatDateTime(s.created_at, lang)} · {backupModeLabel(s.backup_mode)}
                        </span>
                        <span>
                          {s.total_files} {t.files} · {formatBytes(s.total_bytes)}
                        </span>
                      </div>
                    </button>
                  );
                })}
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
                          {formatDateTime(selectedSnap.created_at, lang)} · {formatBytes(selectedSnap.stored_bytes)}{" "}
                          {t.stored} ({t.original}: {formatBytes(selectedSnap.total_bytes)})
                        </p>
                      </div>
                      <div className="flex flex-wrap items-center gap-2">
                        <SearchExpand
                          value={fileQuery}
                          onChange={setFileQuery}
                          placeholder={t.filterFiles}
                          reducedMotion={reducedMotion}
                        />
                        {(() => {
                          const activeMount = mounts.find((m) => m.snapshot_id === selectedSnap.id);
                          if (activeMount) {
                            return (
                              <>
                                <button
                                  type="button"
                                  onClick={() => void havenApi.openFolder(activeMount.mount_point)}
                                  className="glass-surface inline-flex h-10 items-center gap-1.5 rounded-xl px-3 text-xs font-medium text-emerald-700 dark:text-emerald-400 hover:border-emerald-500/50 transition cursor-pointer"
                                >
                                  <HardDrive className="h-3.5 w-3.5" />
                                  {activeMount.mount_point}
                                </button>
                                <button
                                  type="button"
                                  onClick={async () => {
                                    try {
                                      await havenApi.unmountSnapshot(activeMount.mount_point);
                                      setMounts((cur) =>
                                        cur.filter((m) => m.mount_point !== activeMount.mount_point)
                                      );
                                      notify(
                                        lang === "de"
                                          ? `Snapshot ausgehängt (${activeMount.mount_point})`
                                          : `Unmounted snapshot (${activeMount.mount_point})`,
                                        "info"
                                      );
                                    } catch (e) {
                                      notify(e instanceof Error ? e.message : "Unmount failed", "err");
                                    }
                                  }}
                                  className="glass-surface inline-flex h-10 items-center gap-1.5 rounded-xl px-3 text-xs font-medium text-slate-700 dark:text-slate-200 hover:border-sky-600/40 transition cursor-pointer"
                                >
                                  {lang === "de" ? "Aushängen" : "Unmount"}
                                </button>
                              </>
                            );
                          }
                          return (
                            <button
                              type="button"
                              disabled={mountingSnap}
                              onClick={async () => {
                                setMountingSnap(true);
                                try {
                                  const info = await havenApi.mountSnapshot(
                                    selectedSnap.job_id,
                                    selectedSnap.id
                                  );
                                  setMounts((cur) => [...cur, info]);
                                  notify(
                                    lang === "de"
                                      ? `Snapshot als temporäre entschlüsselte schreibgeschützte Kopie eingehängt: ${info.mount_point} (wird beim Aushängen gelöscht)`
                                      : `Mounted snapshot as temporary decrypted read-only copy at ${info.mount_point} (deleted on unmount)`,
                                    "ok"
                                  );
                                  void havenApi.openFolder(info.mount_point);
                                } catch (e) {
                                  notify(e instanceof Error ? e.message : "Mount failed", "err");
                                } finally {
                                  setMountingSnap(false);
                                }
                              }}
                              className="glass-surface inline-flex h-10 items-center gap-1.5 rounded-xl px-3.5 text-xs font-medium text-slate-900 dark:text-slate-100 hover:border-sky-600/40 transition disabled:opacity-50 cursor-pointer"
                            >
                              <HardDrive className="h-3.5 w-3.5 text-sky-600 dark:text-sky-400" />
                              {mountingSnap
                                ? lang === "de"
                                  ? "Hänge ein…"
                                  : "Mounting…"
                                : lang === "de"
                                  ? "Einhängen"
                                  : "Mount"}
                            </button>
                          );
                        })()}
                        <button
                          type="button"
                          onClick={() => setRestoreOpen(true)}
                          className="inline-flex h-10 items-center gap-1.5 rounded-xl bg-sky-600 hover:bg-sky-500 px-3.5 text-xs font-semibold text-white transition cursor-pointer"
                        >
                          <RotateCcw className="h-3.5 w-3.5" />
                          {t.restore}
                        </button>
                        <HoldToConfirm
                          label={t.deleteBtn}
                          holdingLabel={t.deletingSnap}
                          onConfirm={async () => {
                            try {
                              await havenApi.deleteSnapshot(selectedSnap.job_id, selectedSnap.id);
                              setSelectedSnap(null);
                              setInspectedSnap(null);
                              refreshAll();
                            } catch (e) {
                              notify(e instanceof Error ? e.message : "Delete blocked", "err");
                            }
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
            ))}

          {nav === "stats" &&
            (Object.keys(stats?.storage_by_job ?? {}).length === 0 ? (
              <section className="glass-card rounded-2xl p-10 text-center flex flex-col items-center justify-center space-y-3">
                <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]">
                  <BarChart3 className="h-6 w-6" />
                </div>
                <h2 className="text-base font-semibold">{t.emptyStatsTitle}</h2>
                <p className="max-w-md text-xs text-[var(--haven-muted)]">{t.emptyStatsDesc}</p>
              </section>
            ) : (
            <div className="space-y-4">
              {stats?.daily_series && stats.daily_series.length > 0 && (
                <AnalyticsCharts series={stats.daily_series} lang={lang} />
              )}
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
            </div>
            ))}

          {nav === "disks" && (
            <DisksView
              lang={lang}
              reducedMotion={reducedMotion}
              onToast={(level, msg) =>
                notify(msg, level === "success" ? "ok" : level === "error" ? "err" : "info")
              }
            />
          )}

          {nav === "settings" && settings && (
            <SettingsView
              settings={settings}
              lang={lang}
              t={t}
              daemonStatus={daemonStatus}
              logs={logs}
              reducedMotion={reducedMotion}
              checkBtnState={checkBtnState}
              exportPassphrase={exportPassphrase}
              exportIncludeJobs={exportIncludeJobs}
              exportIncludeSettings={exportIncludeSettings}
              exportIncludeSecrets={exportIncludeSecrets}
              onUpdateSetting={handleUpdateSetting}
              onChangeTheme={handleChangeTheme}
              onCheckUpdates={handleCheckUpdates}
              onTestNotif={handleTestNotif}
              onRefreshLogs={async () => {
                const fresh = await havenApi.listLogs(150);
                setLogs(fresh);
              }}
              onExportPassphraseChange={setExportPassphrase}
              onExportIncludeJobsChange={setExportIncludeJobs}
              onExportIncludeSettingsChange={setExportIncludeSettings}
              onExportIncludeSecretsChange={setExportIncludeSecrets}
              onExportSettings={handleExportSettings}
              onImportSettings={handleImportSettings}
              onExportDiagnostics={handleExportDiagnostics}
            />
          )}
        </main>
      </div>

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

      <ToastStack toasts={toasts} onDismiss={dismissToast} reducedMotion={reducedMotion} />
    </div>
  );
}
export default App;
