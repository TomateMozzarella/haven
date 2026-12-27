import React, { useEffect, useRef, useState } from "react";
import { CheckCircle2, FolderOpen, FolderPlus, Lock, Server, Shield, Sliders, X } from "lucide-react";
import type { BackupJob, CipherSuite, PostBackupAction, Schedule, StorageTarget } from "../types";
import { havenApi } from "../lib/ipc";
import { pickDirectory, pickFile } from "../lib/picker";
import type { Dict } from "../lib/i18n";
import { MagneticButton, TabPillGlide, ToggleSquash } from "./interactions";

type EditorTab = "general" | "target" | "security" | "schedule" | "filters" | "performance";

function defaultTargetOf(kind: StorageTarget["kind"]): StorageTarget {
  if (kind === "local") {
    return { kind: "local", path: "", usb_volume_label: "", trigger_on_connect: false };
  }
  if (kind === "smb") {
    return { kind: "smb", share_path: "", username: "", password: "", domain: "" };
  }
  if (kind === "sftp") {
    return {
      kind: "sftp",
      host: "",
      port: 22,
      username: "",
      password: "",
      private_key_path: "",
      remote_path: "/backups/haven",
    };
  }
  if (kind === "web_dav") {
    return {
      kind: "web_dav",
      url: "https://cloud.example.com/remote.php/dav/files/user/haven",
      username: "",
      password: "",
    };
  }
  return {
    kind: "s3",
    endpoint: "https://s3.eu-central-1.amazonaws.com",
    region: "eu-central-1",
    bucket: "",
    prefix: "haven",
    access_key_id: "",
    secret_access_key: "",
    force_path_style: false,
  };
}

function createEmptyJob(): BackupJob {
  const now = new Date().toISOString();
  return {
    id: crypto.randomUUID(),
    name: "",
    enabled: true,
    sources: [""],
    target: defaultTargetOf("local"),
    backup_mode: "incremental_forever",
    full_every_n_runs: 0,
    auto_prune_after_backup: false,
    verify_sample_percent: 5,
    replication_target: null,
    encryption_enabled: true,
    cipher: "aes256_gcm",
    passphrase: "",
    schedule: { mode: "daily", hour: 20, minute: 0 },
    catch_up_missed: true,
    retention: { keep_last: 5, keep_daily: 7, keep_weekly: 4, keep_monthly: 12, keep_yearly: 2 },
    include_patterns: [],
    exclude_patterns: [],
    filter_presets: ["system_temp", "dev_caches"],
    performance: {
      max_bandwidth_kib_s: 0,
      bandwidth_window_enabled: false,
      bandwidth_window_start_hour: 8,
      bandwidth_window_end_hour: 22,
      bandwidth_window_limit_kib_s: 5120,
      max_threads: 0,
      compression_level: 3,
      adaptive_compression: true,
      pause_on_battery: true,
      pause_on_metered: false,
      low_io_priority: true,
      use_vss: true,
      post_backup_action: "none",
    },
    hooks: { pre_backup_cmd: "", post_backup_cmd: "", abort_on_pre_failure: false },
    created_at: now,
    updated_at: now,
  };
}

function TargetFields({
  target,
  onChange,
  t,
  reducedMotion,
  inputCls,
  showUsbOptions = true,
}: {
  target: StorageTarget;
  onChange: (next: StorageTarget) => void;
  t: Dict;
  reducedMotion: boolean;
  inputCls: string;
  showUsbOptions?: boolean;
}) {
  return (
    <div className="space-y-3">
      <div className="grid grid-cols-5 gap-2">
        {(
          [
            ["local", t.targetLocal],
            ["smb", t.targetSmb],
            ["sftp", t.targetSftp],
            ["s3", t.targetS3],
            ["web_dav", t.targetWebDav],
          ] as const
        ).map(([kind, label]) => (
          <button
            key={kind}
            type="button"
            onClick={() => onChange(defaultTargetOf(kind))}
            className={`rounded-xl border px-2.5 py-2 text-xs font-semibold transition-colors cursor-pointer ${
              target.kind === kind
                ? "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                : "border-[var(--haven-border)] bg-[var(--haven-bg)] text-[var(--haven-muted)] hover:text-[var(--haven-text)]"
            }`}
          >
            {label}
          </button>
        ))}
      </div>

      {target.kind === "local" && (
        <div className="space-y-3">
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.targetPath}</label>
            <div className="flex gap-2">
              <input
                value={target.path}
                onChange={(e) => onChange({ ...target, path: e.target.value })}
                placeholder="E:\HavenBackups\Repo"
                className={inputCls}
              />
              <button
                type="button"
                onClick={async () => {
                  const picked = await pickDirectory(t.targetPath);
                  if (picked) onChange({ ...target, path: picked });
                }}
                className="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 text-xs font-medium cursor-pointer"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {t.browse}
              </button>
            </div>
          </div>
          {showUsbOptions && (
            <>
              <div>
                <label className="block text-xs text-[var(--haven-muted)] mb-1">
                  {t.usbVolumeLabel}
                </label>
                <input
                  value={target.usb_volume_label ?? ""}
                  onChange={(e) => onChange({ ...target, usb_volume_label: e.target.value })}
                  placeholder={t.usbVolumePlaceholder}
                  className={inputCls}
                />
              </div>
              <ToggleSquash
                checked={target.trigger_on_connect}
                onChange={(v) => onChange({ ...target, trigger_on_connect: v })}
                label={t.usbAutoStart}
                description={t.usbAutoStartDesc}
                reducedMotion={reducedMotion}
              />
            </>
          )}
        </div>
      )}

      {target.kind === "smb" && (
        <div className="grid grid-cols-2 gap-3">
          <div className="col-span-2">
            <label className="block text-xs text-[var(--haven-muted)] mb-1">
              {t.smbShareLabel}
            </label>
            <input
              value={target.share_path}
              onChange={(e) => onChange({ ...target, share_path: e.target.value })}
              placeholder="\\nas.local\backups\haven"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.usernameOpt}</label>
            <input
              value={target.username ?? ""}
              onChange={(e) => onChange({ ...target, username: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.passwordOpt}</label>
            <input
              type="password"
              value={target.password ?? ""}
              onChange={(e) => onChange({ ...target, password: e.target.value })}
              className={inputCls}
            />
          </div>
        </div>
      )}

      {target.kind === "sftp" && (
        <div className="grid grid-cols-2 gap-3">
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.host}</label>
            <input
              value={target.host}
              onChange={(e) => onChange({ ...target, host: e.target.value })}
              placeholder="backup.example.com"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.port}</label>
            <input
              type="number"
              value={target.port}
              onChange={(e) => onChange({ ...target, port: Number(e.target.value) || 22 })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.username}</label>
            <input
              value={target.username}
              onChange={(e) => onChange({ ...target, username: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.passwordOpt}</label>
            <input
              type="password"
              value={target.password ?? ""}
              onChange={(e) => onChange({ ...target, password: e.target.value })}
              className={inputCls}
            />
          </div>
          <div className="col-span-2">
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.sshKeyPath}</label>
            <div className="flex gap-2">
              <input
                value={target.private_key_path ?? ""}
                onChange={(e) => onChange({ ...target, private_key_path: e.target.value })}
                placeholder="~/.ssh/id_ed25519"
                className={inputCls}
              />
              <button
                type="button"
                onClick={async () => {
                  const picked = await pickFile(t.sshKeyPath);
                  if (picked) onChange({ ...target, private_key_path: picked });
                }}
                className="shrink-0 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 text-xs font-medium cursor-pointer"
              >
                {t.browse}
              </button>
            </div>
          </div>
          <div className="col-span-2">
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.remotePath}</label>
            <input
              value={target.remote_path}
              onChange={(e) => onChange({ ...target, remote_path: e.target.value })}
              className={inputCls}
            />
          </div>
        </div>
      )}

      {target.kind === "s3" && (
        <div className="grid grid-cols-2 gap-3">
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.s3Endpoint}</label>
            <input
              value={target.endpoint}
              onChange={(e) => onChange({ ...target, endpoint: e.target.value })}
              placeholder="https://s3.eu-central-1.amazonaws.com"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.s3Region}</label>
            <input
              value={target.region}
              onChange={(e) => onChange({ ...target, region: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.s3Bucket}</label>
            <input
              value={target.bucket}
              onChange={(e) => onChange({ ...target, bucket: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.s3Prefix}</label>
            <input
              value={target.prefix}
              onChange={(e) => onChange({ ...target, prefix: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.s3AccessKey}</label>
            <input
              value={target.access_key_id}
              onChange={(e) => onChange({ ...target, access_key_id: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.s3SecretKey}</label>
            <input
              type="password"
              value={target.secret_access_key}
              onChange={(e) => onChange({ ...target, secret_access_key: e.target.value })}
              className={inputCls}
            />
          </div>
          <div className="col-span-2">
            <ToggleSquash
              checked={target.force_path_style}
              onChange={(v) => onChange({ ...target, force_path_style: v })}
              label={t.s3ForcePathStyle}
              reducedMotion={reducedMotion}
            />
          </div>
        </div>
      )}

      {target.kind === "web_dav" && (
        <div className="grid grid-cols-2 gap-3">
          <div className="col-span-2">
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.webdavUrl}</label>
            <input
              value={target.url}
              onChange={(e) => onChange({ ...target, url: e.target.value })}
              placeholder="https://cloud.example.com/remote.php/dav/files/user/haven"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.username}</label>
            <input
              value={target.username ?? ""}
              onChange={(e) => onChange({ ...target, username: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.passwordToken}</label>
            <input
              type="password"
              value={target.password ?? ""}
              onChange={(e) => onChange({ ...target, password: e.target.value })}
              className={inputCls}
            />
          </div>
        </div>
      )}
    </div>
  );
}

export function JobEditorModal({
  open,
  initialJob,
  t,
  onClose,
  onSave,
  reducedMotion,
}: {
  open: boolean;
  initialJob: BackupJob | null;
  t: Dict;
  onClose: () => void;
  onSave: (job: BackupJob) => Promise<void>;
  reducedMotion: boolean;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [tab, setTab] = useState<EditorTab>("general");
  const [job, setJob] = useState<BackupJob>(() => initialJob ?? createEmptyJob());
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<{ ok: boolean; msg: string } | null>(null);
  const [repTesting, setRepTesting] = useState(false);
  const [repTestResult, setRepTestResult] = useState<{ ok: boolean; msg: string } | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open) {
      setJob(initialJob ? structuredClone(initialJob) : createEmptyJob());
      setTab("general");
      setTestResult(null);
      setRepTestResult(null);
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open, initialJob]);

  const setScheduleMode = (mode: Schedule["mode"]) => {
    if (mode === "manual") setJob((j) => ({ ...j, schedule: { mode: "manual" } }));
    else if (mode === "interval")
      setJob((j) => ({ ...j, schedule: { mode: "interval", every_minutes: 60 } }));
    else if (mode === "daily")
      setJob((j) => ({ ...j, schedule: { mode: "daily", hour: 20, minute: 0 } }));
    else if (mode === "weekly")
      setJob((j) => ({ ...j, schedule: { mode: "weekly", days: [0, 3, 6], hour: 20, minute: 0 } }));
    else setJob((j) => ({ ...j, schedule: { mode: "cron", expression: "0 0 20 * * *" } }));
  };

  const handleTest = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      const msg = await havenApi.testTarget(job.target);
      setTestResult({ ok: true, msg });
    } catch (e) {
      setTestResult({ ok: false, msg: e instanceof Error ? e.message : String(e) });
    } finally {
      setTesting(false);
    }
  };

  const handleTestReplication = async () => {
    if (!job.replication_target) return;
    setRepTesting(true);
    setRepTestResult(null);
    try {
      const msg = await havenApi.testTarget(job.replication_target);
      setRepTestResult({ ok: true, msg });
    } catch (e) {
      setRepTestResult({ ok: false, msg: e instanceof Error ? e.message : String(e) });
    } finally {
      setRepTesting(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleanedSources = job.sources.map((s) => s.trim()).filter(Boolean);
    if (!job.name.trim()) return;
    setSaving(true);
    try {
      await onSave({ ...job, sources: cleanedSources });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const presetOptions = [
    { id: "system_temp", label: t.presetSysTemp, desc: t.presetSysTempDesc },
    { id: "dev_caches", label: t.presetDev, desc: t.presetDevDesc },
    { id: "browser_caches", label: t.presetBrowser, desc: t.presetBrowserDesc },
    { id: "os_junk", label: t.presetOsJunk, desc: t.presetOsJunkDesc },
  ];

  const inputCls =
    "w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-sm text-[var(--haven-text)] placeholder:text-[var(--haven-muted)] focus:border-[var(--haven-accent)] focus:outline-none";

  return (
    <dialog ref={dialogRef} aria-labelledby="job-editor-title" onClose={onClose}>
      <form
        onSubmit={handleSubmit}
        className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden w-[min(95vw,760px)]"
      >
        <div className="flex items-center justify-between border-b border-[var(--haven-border)] px-6 py-4">
          <div>
            <h1 id="job-editor-title" className="text-base font-semibold text-[var(--haven-text)]">
              {initialJob ? t.editorEditTitle : t.editorNewTitle}
            </h1>
            <p className="text-xs text-[var(--haven-muted)]">{t.editorSubtitle}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t.close}
            className="rounded-lg p-1.5 text-[var(--haven-muted)] hover:bg-white/5 hover:text-[var(--haven-text)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="border-b border-[var(--haven-border)] px-6 py-3 overflow-x-auto">
          <TabPillGlide
            layoutId="job-editor-tabs"
            activeId={tab}
            onChange={setTab}
            reducedMotion={reducedMotion}
            items={[
              { id: "general", label: t.tabSources, icon: <FolderPlus className="h-3.5 w-3.5" /> },
              { id: "target", label: t.tabTarget, icon: <Server className="h-3.5 w-3.5" /> },
              { id: "security", label: t.tabSecurity, icon: <Lock className="h-3.5 w-3.5" /> },
              { id: "schedule", label: t.tabSchedule, icon: <Shield className="h-3.5 w-3.5" /> },
              { id: "filters", label: t.tabFilters },
              { id: "performance", label: t.tabPerformance, icon: <Sliders className="h-3.5 w-3.5" /> },
            ]}
          />
        </div>

        <div className="max-h-[62vh] overflow-y-auto px-6 py-5 space-y-4">
          {tab === "general" && (
            <>
              <div>
                <label className="block text-xs font-medium text-[var(--haven-muted)] mb-1.5">
                  {t.jobNameLabel}
                </label>
                <input
                  required
                  autoFocus
                  value={job.name}
                  onChange={(e) => setJob({ ...job, name: e.target.value })}
                  placeholder={t.jobNamePlaceholder}
                  className={inputCls}
                />
              </div>

              <div>
                <div className="flex items-center justify-between mb-1.5">
                  <label className="text-xs font-medium text-[var(--haven-muted)]">
                    {t.sourceFoldersLabel}
                  </label>
                  <button
                    type="button"
                    onClick={() => setJob({ ...job, sources: [...job.sources, ""] })}
                    className="text-xs font-medium text-[var(--haven-accent)] hover:underline cursor-pointer"
                  >
                    {t.addPath}
                  </button>
                </div>
                <div className="space-y-2">
                  {job.sources.map((src, idx) => (
                    <div key={idx} className="flex gap-2">
                      <input
                        value={src}
                        onChange={(e) => {
                          const next = [...job.sources];
                          next[idx] = e.target.value;
                          setJob({ ...job, sources: next });
                        }}
                        placeholder={t.sourcePlaceholder}
                        className={inputCls}
                      />
                      <button
                        type="button"
                        onClick={async () => {
                          const picked = await pickDirectory(t.sourceFoldersLabel);
                          if (picked) {
                            const next = [...job.sources];
                            next[idx] = picked;
                            setJob({ ...job, sources: next });
                          }
                        }}
                        className="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 text-xs font-medium cursor-pointer"
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        {t.browse}
                      </button>
                      {job.sources.length > 1 && (
                        <button
                          type="button"
                          onClick={() =>
                            setJob({ ...job, sources: job.sources.filter((_, i) => i !== idx) })
                          }
                          className="rounded-lg border border-[var(--haven-border)] px-2.5 text-xs text-rose-400 hover:bg-rose-500/10 cursor-pointer"
                        >
                          ×
                        </button>
                      )}
                    </div>
                  ))}
                </div>
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                <div className="sm:col-span-2">
                  <label className="block text-xs font-medium text-[var(--haven-muted)] mb-1.5">
                    {t.backupModeLabel}
                  </label>
                  <select
                    value={job.backup_mode}
                    onChange={(e) =>
                      setJob({ ...job, backup_mode: e.target.value as BackupJob["backup_mode"] })
                    }
                    className={inputCls}
                  >
                    <option value="incremental_forever">{t.modeIncForever}</option>
                    <option value="full">{t.modeFull}</option>
                    <option value="incremental">{t.modeIncremental}</option>
                    <option value="differential">{t.modeDifferential}</option>
                  </select>
                </div>
                <div>
                  <label className="block text-xs font-medium text-[var(--haven-muted)] mb-1.5">
                    {t.fullEveryLabel}
                  </label>
                  <input
                    type="number"
                    min={0}
                    value={job.full_every_n_runs}
                    onChange={(e) =>
                      setJob({ ...job, full_every_n_runs: Math.max(0, Number(e.target.value) || 0) })
                    }
                    className={inputCls}
                  />
                </div>
              </div>

              <div className="pt-2">
                <ToggleSquash
                  checked={job.enabled}
                  onChange={(v) => setJob({ ...job, enabled: v })}
                  label={t.jobEnabledLabel}
                  description={t.jobEnabledDesc}
                  reducedMotion={reducedMotion}
                />
              </div>
            </>
          )}

          {tab === "target" && (
            <div className="space-y-5">
              <TargetFields
                target={job.target}
                onChange={(next) => {
                  setTestResult(null);
                  setJob({ ...job, target: next });
                }}
                t={t}
                reducedMotion={reducedMotion}
                inputCls={inputCls}
              />

              <div className="flex items-center gap-3">
                <button
                  type="button"
                  onClick={handleTest}
                  disabled={testing}
                  className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3.5 py-2 text-xs font-medium hover:bg-white/10 cursor-pointer"
                >
                  {testing ? t.testingConnection : t.testConnection}
                </button>
                {testResult && (
                  <span
                    className={`inline-flex items-center gap-1.5 text-xs ${
                      testResult.ok ? "text-[var(--haven-accent)]" : "text-rose-400"
                    }`}
                  >
                    {testResult.ok && <CheckCircle2 className="h-3.5 w-3.5" />}
                    {testResult.msg}
                  </span>
                )}
              </div>

              {/* 3-2-1 Secondary Offsite Replication Target */}
              <div className="border-t border-[var(--haven-border)] pt-4 space-y-3">
                <p className="text-xs font-semibold text-[var(--haven-text)]">{t.replicationTitle}</p>
                <ToggleSquash
                  checked={Boolean(job.replication_target)}
                  onChange={(enabled) => {
                    setRepTestResult(null);
                    setJob({
                      ...job,
                      replication_target: enabled ? defaultTargetOf("s3") : null,
                    });
                  }}
                  label={t.replicationEnable}
                  description={t.replicationDesc}
                  reducedMotion={reducedMotion}
                />
                {job.replication_target && (
                  <div className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/40 p-4 space-y-3">
                    <TargetFields
                      target={job.replication_target}
                      onChange={(next) => {
                        setRepTestResult(null);
                        setJob({ ...job, replication_target: next });
                      }}
                      t={t}
                      reducedMotion={reducedMotion}
                      inputCls={inputCls}
                      showUsbOptions={false}
                    />
                    <div className="flex items-center gap-3">
                      <button
                        type="button"
                        onClick={handleTestReplication}
                        disabled={repTesting}
                        className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 py-1.5 text-xs font-medium cursor-pointer"
                      >
                        {repTesting ? t.testingConnection : t.testReplication}
                      </button>
                      {repTestResult && (
                        <span
                          className={`inline-flex items-center gap-1.5 text-xs ${
                            repTestResult.ok ? "text-[var(--haven-accent)]" : "text-rose-400"
                          }`}
                        >
                          {repTestResult.ok && <CheckCircle2 className="h-3.5 w-3.5" />}
                          {repTestResult.msg}
                        </span>
                      )}
                    </div>
                  </div>
                )}
              </div>
            </div>
          )}

          {tab === "security" && (
            <div className="space-y-4">
              <ToggleSquash
                checked={job.encryption_enabled}
                onChange={(v) => setJob({ ...job, encryption_enabled: v })}
                label={t.encryptionLabel}
                description={t.encryptionDesc}
                reducedMotion={reducedMotion}
              />
              {job.encryption_enabled && (
                <>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      {t.cipherLabel}
                    </label>
                    <select
                      value={job.cipher}
                      onChange={(e) => setJob({ ...job, cipher: e.target.value as CipherSuite })}
                      className={inputCls}
                    >
                      <option value="aes256_gcm">AES-256-GCM (AES-NI hardware accelerated)</option>
                      <option value="x_cha_cha20_poly1305">
                        XChaCha20-Poly1305 (Modern, nonce-misuse resistant)
                      </option>
                    </select>
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      {t.passphraseLabel}
                    </label>
                    <input
                      type="password"
                      value={job.passphrase ?? ""}
                      onChange={(e) => setJob({ ...job, passphrase: e.target.value })}
                      placeholder={t.passphrasePlaceholder}
                      className={inputCls}
                    />
                  </div>
                </>
              )}
            </div>
          )}

          {tab === "schedule" && (
            <div className="space-y-4">
              <div className="grid grid-cols-5 gap-2">
                {(
                  [
                    ["manual", t.schedManual],
                    ["interval", t.schedInterval],
                    ["daily", t.schedDaily],
                    ["weekly", t.schedWeekly],
                    ["cron", t.schedCron],
                  ] as const
                ).map(([m, label]) => (
                  <button
                    key={m}
                    type="button"
                    onClick={() => setScheduleMode(m)}
                    className={`rounded-xl border px-2 py-2 text-xs font-medium cursor-pointer ${
                      job.schedule.mode === m
                        ? "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                        : "border-[var(--haven-border)] bg-[var(--haven-bg)] text-[var(--haven-muted)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>

              {job.schedule.mode === "interval" && (
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.everyMinutes}
                  </label>
                  <input
                    type="number"
                    min={5}
                    value={job.schedule.every_minutes}
                    onChange={(e) =>
                      setJob({
                        ...job,
                        schedule: { mode: "interval", every_minutes: Number(e.target.value) || 60 },
                      })
                    }
                    className={inputCls}
                  />
                </div>
              )}

              {(job.schedule.mode === "daily" || job.schedule.mode === "weekly") && (
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      {t.hourLabel}
                    </label>
                    <input
                      type="number"
                      min={0}
                      max={23}
                      value={job.schedule.hour}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          schedule: { ...job.schedule, hour: Number(e.target.value) || 0 } as Schedule,
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      {t.minuteLabel}
                    </label>
                    <input
                      type="number"
                      min={0}
                      max={59}
                      value={job.schedule.minute}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          schedule: {
                            ...job.schedule,
                            minute: Number(e.target.value) || 0,
                          } as Schedule,
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              )}

              {job.schedule.mode === "cron" && (
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.cronLabel}
                  </label>
                  <input
                    value={job.schedule.expression}
                    onChange={(e) =>
                      setJob({ ...job, schedule: { mode: "cron", expression: e.target.value } })
                    }
                    className={inputCls}
                  />
                </div>
              )}

              <ToggleSquash
                checked={job.catch_up_missed}
                onChange={(v) => setJob({ ...job, catch_up_missed: v })}
                label={t.catchUpMissed}
                description={t.catchUpMissedDesc}
                reducedMotion={reducedMotion}
              />

              <div className="pt-2 border-t border-[var(--haven-border)]">
                <p className="text-xs font-semibold text-[var(--haven-text)] mb-2">
                  {t.retentionTitle}
                </p>
                <div className="grid grid-cols-5 gap-2">
                  {(
                    [
                      ["keep_last", t.keepLast],
                      ["keep_daily", t.keepDaily],
                      ["keep_weekly", t.keepWeekly],
                      ["keep_monthly", t.keepMonthly],
                      ["keep_yearly", t.keepYearly],
                    ] as const
                  ).map(([field, lbl]) => (
                    <div key={field}>
                      <label className="block text-[11px] text-[var(--haven-muted)] mb-1">
                        {lbl}
                      </label>
                      <input
                        type="number"
                        min={0}
                        value={job.retention[field]}
                        onChange={(e) =>
                          setJob({
                            ...job,
                            retention: {
                              ...job.retention,
                              [field]: Number(e.target.value) || 0,
                            },
                          })
                        }
                        className={inputCls}
                      />
                    </div>
                  ))}
                </div>
              </div>

              <div className="pt-2 border-t border-[var(--haven-border)] space-y-3">
                <p className="text-xs font-semibold text-[var(--haven-text)]">{t.maintenanceTitle}</p>
                <ToggleSquash
                  checked={job.auto_prune_after_backup}
                  onChange={(v) => setJob({ ...job, auto_prune_after_backup: v })}
                  label={t.autoPruneLabel}
                  description={t.autoPruneDesc}
                  reducedMotion={reducedMotion}
                />
                <div className="max-w-xs">
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.verifySampleLabel}
                  </label>
                  <input
                    type="number"
                    min={0}
                    max={100}
                    value={job.verify_sample_percent}
                    onChange={(e) =>
                      setJob({
                        ...job,
                        verify_sample_percent: Math.min(100, Math.max(0, Number(e.target.value) || 0)),
                      })
                    }
                    className={inputCls}
                  />
                </div>
              </div>
            </div>
          )}

          {tab === "filters" && (
            <div className="space-y-4">
              <div className="space-y-2.5">
                <p className="text-xs font-semibold text-[var(--haven-text)]">
                  {t.filterPresetsTitle}
                </p>
                {presetOptions.map((p) => {
                  const active = job.filter_presets.includes(p.id);
                  return (
                    <ToggleSquash
                      key={p.id}
                      checked={active}
                      onChange={(next) =>
                        setJob({
                          ...job,
                          filter_presets: next
                            ? [...job.filter_presets, p.id]
                            : job.filter_presets.filter((x) => x !== p.id),
                        })
                      }
                      label={p.label}
                      description={p.desc}
                      reducedMotion={reducedMotion}
                    />
                  );
                })}
              </div>
              <div>
                <label className="block text-xs text-[var(--haven-muted)] mb-1">
                  {t.excludePatternsLabel}
                </label>
                <textarea
                  rows={3}
                  value={job.exclude_patterns.join("\n")}
                  onChange={(e) =>
                    setJob({
                      ...job,
                      exclude_patterns: e.target.value
                        .split("\n")
                        .map((s) => s.trim())
                        .filter(Boolean),
                    })
                  }
                  placeholder="**/*.log&#10;**/Downloads/*.iso"
                  className={inputCls}
                />
              </div>
            </div>
          )}

          {tab === "performance" && (
            <div className="space-y-4">
              <div className="grid grid-cols-3 gap-3">
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.bandwidthLabel}
                  </label>
                  <input
                    type="number"
                    min={0}
                    value={job.performance.max_bandwidth_kib_s}
                    onChange={(e) =>
                      setJob({
                        ...job,
                        performance: {
                          ...job.performance,
                          max_bandwidth_kib_s: Number(e.target.value) || 0,
                        },
                      })
                    }
                    className={inputCls}
                  />
                </div>
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.threadsLabel}
                  </label>
                  <input
                    type="number"
                    min={0}
                    max={64}
                    value={job.performance.max_threads}
                    onChange={(e) =>
                      setJob({
                        ...job,
                        performance: {
                          ...job.performance,
                          max_threads: Math.max(0, Number(e.target.value) || 0),
                        },
                      })
                    }
                    className={inputCls}
                  />
                </div>
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.compressionLabel}
                  </label>
                  <input
                    type="number"
                    min={0}
                    max={19}
                    value={job.performance.compression_level}
                    onChange={(e) =>
                      setJob({
                        ...job,
                        performance: {
                          ...job.performance,
                          compression_level: Number(e.target.value) || 0,
                        },
                      })
                    }
                    className={inputCls}
                  />
                </div>
              </div>

              <ToggleSquash
                checked={job.performance.bandwidth_window_enabled}
                onChange={(v) =>
                  setJob({ ...job, performance: { ...job.performance, bandwidth_window_enabled: v } })
                }
                label={t.bwWindowEnable}
                description={t.bwWindowDesc}
                reducedMotion={reducedMotion}
              />
              {job.performance.bandwidth_window_enabled && (
                <div className="grid grid-cols-3 gap-3 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/40 p-3">
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      {t.bwWindowStart}
                    </label>
                    <input
                      type="number"
                      min={0}
                      max={23}
                      value={job.performance.bandwidth_window_start_hour}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          performance: {
                            ...job.performance,
                            bandwidth_window_start_hour: Number(e.target.value) || 0,
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      {t.bwWindowEnd}
                    </label>
                    <input
                      type="number"
                      min={0}
                      max={23}
                      value={job.performance.bandwidth_window_end_hour}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          performance: {
                            ...job.performance,
                            bandwidth_window_end_hour: Number(e.target.value) || 0,
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      {t.bwWindowLimit}
                    </label>
                    <input
                      type="number"
                      min={0}
                      value={job.performance.bandwidth_window_limit_kib_s}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          performance: {
                            ...job.performance,
                            bandwidth_window_limit_kib_s: Number(e.target.value) || 0,
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              )}

              <ToggleSquash
                checked={job.performance.adaptive_compression}
                onChange={(v) =>
                  setJob({ ...job, performance: { ...job.performance, adaptive_compression: v } })
                }
                label={t.adaptiveCompLabel}
                description={t.adaptiveCompDesc}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={job.performance.use_vss}
                onChange={(v) =>
                  setJob({ ...job, performance: { ...job.performance, use_vss: v } })
                }
                label={t.vssLabel}
                description={t.vssDesc}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={job.performance.low_io_priority}
                onChange={(v) =>
                  setJob({ ...job, performance: { ...job.performance, low_io_priority: v } })
                }
                label={t.lowPriorityLabel}
                description={t.lowPriorityDesc}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={job.performance.pause_on_battery}
                onChange={(v) =>
                  setJob({ ...job, performance: { ...job.performance, pause_on_battery: v } })
                }
                label={t.pauseBatteryLabel}
                description={t.pauseBatteryDesc}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={job.performance.pause_on_metered}
                onChange={(v) =>
                  setJob({ ...job, performance: { ...job.performance, pause_on_metered: v } })
                }
                label={t.pauseMeteredLabel}
                description={t.pauseMeteredDesc}
                reducedMotion={reducedMotion}
              />

              <div>
                <label className="block text-xs text-[var(--haven-muted)] mb-1">
                  {t.postActionLabel}
                </label>
                <select
                  value={job.performance.post_backup_action}
                  onChange={(e) =>
                    setJob({
                      ...job,
                      performance: {
                        ...job.performance,
                        post_backup_action: e.target.value as PostBackupAction,
                      },
                    })
                  }
                  className={inputCls}
                >
                  <option value="none">{t.postActionNone}</option>
                  <option value="sleep">{t.postActionSleep}</option>
                  <option value="shutdown">{t.postActionShutdown}</option>
                </select>
              </div>

              <div className="grid grid-cols-2 gap-3 pt-2 border-t border-[var(--haven-border)]">
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.preHookLabel}
                  </label>
                  <input
                    value={job.hooks.pre_backup_cmd ?? ""}
                    onChange={(e) =>
                      setJob({ ...job, hooks: { ...job.hooks, pre_backup_cmd: e.target.value } })
                    }
                    className={inputCls}
                  />
                </div>
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    {t.postHookLabel}
                  </label>
                  <input
                    value={job.hooks.post_backup_cmd ?? ""}
                    onChange={(e) =>
                      setJob({ ...job, hooks: { ...job.hooks, post_backup_cmd: e.target.value } })
                    }
                    className={inputCls}
                  />
                </div>
              </div>
            </div>
          )}
        </div>

        <div className="flex items-center justify-end gap-3 border-t border-[var(--haven-border)] px-6 py-4 bg-[var(--haven-surface-elevated)]/40">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg px-4 py-2 text-xs font-medium text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
          >
            {t.cancel}
          </button>
          <MagneticButton
            type="submit"
            disabled={saving || !job.name.trim()}
            reducedMotion={reducedMotion}
            className="rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] disabled:opacity-50 px-5 py-2 text-xs font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
          >
            {saving ? t.saving : t.saveJob}
          </MagneticButton>
        </div>
      </form>
    </dialog>
  );
}
