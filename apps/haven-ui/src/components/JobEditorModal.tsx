import React, { useEffect, useRef, useState } from "react";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  FolderOpen,
  FolderPlus,
  Lock,
  Shield,
  Sliders,
  X,
} from "lucide-react";
import type { BackupJob, CipherSuite, PostBackupAction, Schedule, StorageTarget } from "../types";
import { havenApi } from "../lib/ipc";
import { pickDirectory, pickFile } from "../lib/picker";
import type { Dict } from "../lib/i18n";
import { CheckmarkDraw, TabPillGlide, ToggleSquash } from "./interactions";

type WizardStep = 1 | 2 | 3;
type Step1Pane = "source" | "target";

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
  if (kind === "rclone") {
    return {
      kind: "rclone",
      remote: "onedrive",
      path: "Backups/Haven",
      config_path: "",
      binary_path: "",
    };
  }
  if (kind === "azure_blob") {
    return {
      kind: "azure_blob",
      account: "",
      container: "haven-backups",
      prefix: "",
      sas_token: "",
      shared_key: "",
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
    object_lock_mode: null,
    object_lock_retain_days: null,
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
    advanced_filters: {
      max_file_size_bytes: null,
      regex_exclude: [],
      skip_hidden_files: false,
      skip_system_files: false,
      symlink_policy: "skip",
    },
    anomaly_detection_enabled: true,
    anomaly_change_threshold_pct: 50,
    append_only: false,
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

function extractFolderBasename(path: string): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return "";
  const parts = trimmed.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? trimmed;
}

function shortTargetLabel(kind: StorageTarget["kind"], t: Dict): string {
  switch (kind) {
    case "local":
      return t.targetLocal.split("/")[0].trim();
    case "smb":
      return "NAS";
    case "sftp":
      return "SFTP";
    case "s3":
      return "S3";
    case "web_dav":
      return "WebDAV";
    case "rclone":
      return "Rclone";
    case "azure_blob":
      return "Azure";
  }
}

function targetSummary(target: StorageTarget, t: Dict): string {
  switch (target.kind) {
    case "local":
      return target.path.trim() || "—";
    case "smb":
      return target.share_path.trim() || "—";
    case "sftp":
      return target.host.trim() ? `${target.host}:${target.port}` : "—";
    case "s3":
      return target.bucket.trim() ? `s3://${target.bucket}` : "—";
    case "web_dav":
      return target.url.trim() || shortTargetLabel(target.kind, t);
    case "rclone":
      return target.remote.trim() ? `${target.remote}:${target.path}` : "rclone";
    case "azure_blob":
      return target.account.trim() ? `azure://${target.account}/${target.container}` : "Azure Blob";
  }
}

function suggestJobName(sources: string[], targetKind: StorageTarget["kind"], t: Dict): string {
  const first = sources.map(extractFolderBasename).find(Boolean);
  if (!first) return "";
  const extraCount = sources.map((s) => s.trim()).filter(Boolean).length - 1;
  const srcPart = extraCount > 0 ? `${first} (+${extraCount})` : first;
  return `${srcPart} → ${shortTargetLabel(targetKind, t)}`;
}

function TargetFields({
  target,
  onChange,
  t,
  reducedMotion,
  inputCls,
  secondaryBtnCls,
  layoutId,
  showUsbOptions = true,
}: {
  target: StorageTarget;
  onChange: (next: StorageTarget) => void;
  t: Dict;
  reducedMotion: boolean;
  inputCls: string;
  secondaryBtnCls: string;
  layoutId: string;
  showUsbOptions?: boolean;
}) {
  return (
    <div className="space-y-3.5">
      <TabPillGlide
        layoutId={layoutId}
        size="sm"
        variant="subtle"
        fullWidth
        activeId={target.kind}
        onChange={(kind) => onChange(defaultTargetOf(kind))}
        reducedMotion={reducedMotion}
        items={[
          { id: "local", label: t.targetLocal },
          { id: "smb", label: t.targetSmb },
          { id: "sftp", label: t.targetSftp },
          { id: "s3", label: t.targetS3 },
          { id: "web_dav", label: t.targetWebDav },
          { id: "azure_blob", label: "Azure" },
          { id: "rclone", label: "Rclone" },
        ]}
      />

      {target.kind === "local" && (
        <div className="space-y-3">
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.targetPath}
            </label>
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
                className={secondaryBtnCls}
              >
                <FolderOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                {t.browse}
              </button>
            </div>
          </div>
          {showUsbOptions && (
            <div className="space-y-3 rounded-xl border border-slate-200/90 dark:border-white/10 bg-slate-50/70 dark:bg-slate-900/50 p-3.5">
              <div>
                <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
            </div>
          )}
        </div>
      )}

      {target.kind === "smb" && (
        <div className="grid grid-cols-2 gap-3">
          <div className="col-span-2">
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.usernameOpt}
            </label>
            <input
              value={target.username ?? ""}
              onChange={(e) => onChange({ ...target, username: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.passwordOpt}
            </label>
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
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.host}
            </label>
            <input
              value={target.host}
              onChange={(e) => onChange({ ...target, host: e.target.value })}
              placeholder="backup.example.com"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.port}
            </label>
            <input
              type="number"
              value={target.port}
              onChange={(e) => onChange({ ...target, port: Number(e.target.value) || 22 })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.username}
            </label>
            <input
              value={target.username}
              onChange={(e) => onChange({ ...target, username: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.passwordOpt}
            </label>
            <input
              type="password"
              value={target.password ?? ""}
              onChange={(e) => onChange({ ...target, password: e.target.value })}
              className={inputCls}
            />
          </div>
          <div className="col-span-2">
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.sshKeyPath}
            </label>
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
                className={secondaryBtnCls}
              >
                {t.browse}
              </button>
            </div>
          </div>
          <div className="col-span-2">
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.remotePath}
            </label>
            <input
              value={target.remote_path}
              onChange={(e) => onChange({ ...target, remote_path: e.target.value })}
              className={inputCls}
            />
          </div>
          <div className="col-span-2">
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              SSH Host Key Fingerprint (SHA256:..., optional)
            </label>
            <input
              value={target.host_key_fingerprint ?? ""}
              onChange={(e) =>
                onChange({ ...target, host_key_fingerprint: e.target.value || undefined })
              }
              placeholder="SHA256:... (pinned on Test Connection if empty)"
              className={`${inputCls} font-mono text-xs`}
            />
          </div>
        </div>
      )}

      {target.kind === "s3" && (
        <div className="grid grid-cols-2 gap-3">
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.s3Endpoint}
            </label>
            <input
              value={target.endpoint}
              onChange={(e) => onChange({ ...target, endpoint: e.target.value })}
              placeholder="https://s3.eu-central-1.amazonaws.com"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.s3Region}
            </label>
            <input
              value={target.region}
              onChange={(e) => onChange({ ...target, region: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.s3Bucket}
            </label>
            <input
              value={target.bucket}
              onChange={(e) => onChange({ ...target, bucket: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.s3Prefix}
            </label>
            <input
              value={target.prefix}
              onChange={(e) => onChange({ ...target, prefix: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.s3AccessKey}
            </label>
            <input
              value={target.access_key_id}
              onChange={(e) => onChange({ ...target, access_key_id: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.s3SecretKey}
            </label>
            <input
              type="password"
              value={target.secret_access_key}
              onChange={(e) => onChange({ ...target, secret_access_key: e.target.value })}
              className={inputCls}
            />
          </div>
          <div className="col-span-2 pt-1">
            <ToggleSquash
              checked={target.force_path_style}
              onChange={(v) => onChange({ ...target, force_path_style: v })}
              label={t.s3ForcePathStyle}
              reducedMotion={reducedMotion}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              S3 Object Lock
            </label>
            <select
              value={target.object_lock_mode ?? ""}
              onChange={(e) =>
                onChange({ ...target, object_lock_mode: e.target.value || null })
              }
              className={inputCls}
            >
              <option value="">Off</option>
              <option value="GOVERNANCE">GOVERNANCE</option>
              <option value="COMPLIANCE">COMPLIANCE</option>
            </select>
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              Lock Retention (Days)
            </label>
            <input
              type="number"
              min={0}
              max={3650}
              disabled={!target.object_lock_mode}
              value={target.object_lock_retain_days ?? 30}
              onChange={(e) =>
                onChange({
                  ...target,
                  object_lock_retain_days: Math.max(1, Number(e.target.value) || 30),
                })
              }
              className={`${inputCls} disabled:opacity-45`}
            />
          </div>
        </div>
      )}

      {target.kind === "web_dav" && (
        <div className="grid grid-cols-2 gap-3">
          <div className="col-span-2">
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.webdavUrl}
            </label>
            <input
              value={target.url}
              onChange={(e) => onChange({ ...target, url: e.target.value })}
              placeholder="https://cloud.example.com/remote.php/dav/files/user/haven"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.username}
            </label>
            <input
              value={target.username ?? ""}
              onChange={(e) => onChange({ ...target, username: e.target.value })}
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              {t.passwordToken}
            </label>
            <input
              type="password"
              value={target.password ?? ""}
              onChange={(e) => onChange({ ...target, password: e.target.value })}
              className={inputCls}
            />
          </div>
        </div>
      )}

      {target.kind === "azure_blob" && (
        <div className="grid grid-cols-2 gap-3">
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              Storage Account
            </label>
            <input
              value={target.account}
              onChange={(e) => onChange({ ...target, account: e.target.value })}
              placeholder="myhavenstorage"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              Container
            </label>
            <input
              value={target.container}
              onChange={(e) => onChange({ ...target, container: e.target.value })}
              placeholder="haven-backups"
              className={inputCls}
            />
          </div>
          <div className="col-span-2">
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              Prefix (optional)
            </label>
            <input
              value={target.prefix}
              onChange={(e) => onChange({ ...target, prefix: e.target.value })}
              placeholder="pc-main"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              SAS Token (optional)
            </label>
            <input
              type="password"
              value={target.sas_token ?? ""}
              onChange={(e) => onChange({ ...target, sas_token: e.target.value })}
              placeholder="sv=2023-11-03&ss=b..."
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              Shared Key (optional)
            </label>
            <input
              type="password"
              value={target.shared_key ?? ""}
              onChange={(e) => onChange({ ...target, shared_key: e.target.value })}
              placeholder="Base64 Account Key"
              className={inputCls}
            />
          </div>
        </div>
      )}

      {target.kind === "rclone" && (
        <div className="grid grid-cols-2 gap-3">
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              Rclone Remote (70+ Clouds)
            </label>
            <input
              value={target.remote}
              onChange={(e) => onChange({ ...target, remote: e.target.value })}
              placeholder="onedrive / gdrive / dropbox"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              Remote Path
            </label>
            <input
              value={target.path}
              onChange={(e) => onChange({ ...target, path: e.target.value })}
              placeholder="Backups/Haven"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              rclone.conf Path (optional)
            </label>
            <input
              value={target.config_path ?? ""}
              onChange={(e) => onChange({ ...target, config_path: e.target.value })}
              placeholder="Default rclone config"
              className={inputCls}
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
              rclone Binary (optional)
            </label>
            <input
              value={target.binary_path ?? ""}
              onChange={(e) => onChange({ ...target, binary_path: e.target.value })}
              placeholder="rclone (on PATH)"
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
  const bodyRef = useRef<HTMLDivElement>(null);
  const [step, setStep] = useState<WizardStep>(1);
  const [step1Pane, setStep1Pane] = useState<Step1Pane>("source");
  const [maxReachedStep, setMaxReachedStep] = useState<WizardStep>(1);
  const [nameManuallyEdited, setNameManuallyEdited] = useState(false);
  const [job, setJob] = useState<BackupJob>(() => initialJob ?? createEmptyJob());
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<{ ok: boolean; msg: string } | null>(null);
  const [repTesting, setRepTesting] = useState(false);
  const [repTestResult, setRepTestResult] = useState<{ ok: boolean; msg: string } | null>(null);
  const [saving, setSaving] = useState(false);

  const isEditing = Boolean(initialJob);
  const isDe = t.close === "Schließen";

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open) {
      setJob(initialJob ? structuredClone(initialJob) : createEmptyJob());
      setStep(1);
      setStep1Pane("source");
      setMaxReachedStep(initialJob ? 3 : 1);
      setNameManuallyEdited(Boolean(initialJob?.name?.trim()));
      setTestResult(null);
      setRepTestResult(null);
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open, initialJob]);

  useEffect(() => {
    bodyRef.current?.scrollTo({ top: 0 });
  }, [step]);

  const updateSources = (nextSources: string[]) => {
    setJob((prev) => {
      const nextName = !nameManuallyEdited
        ? suggestJobName(nextSources, prev.target.kind, t)
        : prev.name;
      return { ...prev, sources: nextSources, name: nextName };
    });
  };

  const updateTarget = (nextTarget: StorageTarget) => {
    setTestResult(null);
    setJob((prev) => {
      const nextName = !nameManuallyEdited
        ? suggestJobName(prev.sources, nextTarget.kind, t)
        : prev.name;
      return { ...prev, target: nextTarget, name: nextName };
    });
  };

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

  const hasValidSources = job.sources.some((s) => s.trim().length > 0);
  const canProceedFromStep1 = hasValidSources && job.name.trim().length > 0;

  const goNext = () => {
    if (step === 1 && !canProceedFromStep1) return;
    const next = (step + 1) as WizardStep;
    setStep(next);
    setMaxReachedStep((prev) => (next > prev ? next : prev));
  };

  const goBack = () => {
    if (step > 1) setStep((step - 1) as WizardStep);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (step < 3) {
      goNext();
      return;
    }
    const cleanedSources = job.sources.map((s) => s.trim()).filter(Boolean);
    const finalName = job.name.trim() || suggestJobName(cleanedSources, job.target.kind, t);
    if (!finalName || cleanedSources.length === 0) return;
    setSaving(true);
    try {
      await onSave({ ...job, name: finalName, sources: cleanedSources });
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

  const modeCards: { id: BackupJob["backup_mode"]; title: string; desc: string }[] = [
    { id: "incremental_forever", title: t.modeIncForeverTitle, desc: t.modeIncForeverDesc },
    { id: "full", title: t.modeFullTitle, desc: t.modeFullDesc },
    { id: "incremental", title: t.modeIncTitle, desc: t.modeIncDesc },
    { id: "differential", title: t.modeDiffTitle, desc: t.modeDiffDesc },
    {
      id: "cdp",
      title: "CDP / Nonstop (Real-Time)",
      desc: "Watches source folders continuously and triggers debounced micro-snapshots automatically.",
    },
  ];

  const steps: { id: WizardStep; label: string }[] = [
    { id: 1, label: t.wizardStep1 },
    { id: 2, label: t.wizardStep2 },
    { id: 3, label: t.wizardStep3 },
  ];

  // High-contrast crisp Synvero-style modal inputs & cards
  const inputCls =
    "h-10 w-full rounded-xl border border-slate-200 dark:border-slate-700/80 bg-white dark:bg-slate-900/80 px-3.5 text-sm text-slate-900 dark:text-slate-100 placeholder:text-slate-400 dark:placeholder:text-slate-500 focus:border-sky-600 focus:outline-none focus:ring-2 focus:ring-sky-600/20 transition";

  const secondaryBtnCls =
    "inline-flex h-10 shrink-0 items-center justify-center gap-2 rounded-xl border border-slate-200 dark:border-slate-700/80 bg-white dark:bg-slate-900/80 px-4 text-sm font-medium text-slate-800 dark:text-slate-100 hover:border-sky-500/50 hover:bg-slate-50 dark:hover:bg-slate-800/80 transition cursor-pointer";

  const sectionCardCls =
    "rounded-2xl border border-slate-200/90 dark:border-white/10 bg-slate-50/60 dark:bg-slate-900/45 p-4";

  const sourcePreview =
    job.sources.map((s) => s.trim()).filter(Boolean).join(", ") || "—";

  return (
    <dialog ref={dialogRef} aria-labelledby="job-editor-title" onClose={onClose}>
      <form
        onSubmit={handleSubmit}
        className="flex flex-col rounded-2xl border border-slate-200/90 dark:border-white/10 bg-white dark:bg-[#161e2b] shadow-2xl overflow-hidden w-[min(94vw,760px)] h-[min(86vh,650px)]"
      >
        {/* Clean High-Contrast Header + Compact Pill Stepper (Synvero-style) */}
        <div className="shrink-0 border-b border-slate-200/80 dark:border-white/8 px-6 pt-5 pb-4 space-y-3.5">
          <div className="flex items-center justify-between gap-3">
            <h1 id="job-editor-title" className="text-lg font-semibold tracking-tight text-slate-900 dark:text-slate-100">
              {isEditing ? t.editorEditTitle : t.editorNewTitle}
            </h1>
            <button
              type="button"
              onClick={onClose}
              aria-label={t.close}
              className="flex h-8 w-8 items-center justify-center rounded-xl text-slate-500 dark:text-slate-400 hover:bg-slate-200/80 dark:hover:bg-white/12 hover:text-slate-900 dark:hover:text-white transition-colors cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {steps.map((s) => {
              const active = step === s.id;
              const completed = step > s.id;
              const clickable = isEditing || s.id <= maxReachedStep;
              return (
                <button
                  key={s.id}
                  type="button"
                  disabled={!clickable}
                  onClick={() => clickable && setStep(s.id)}
                  className={`inline-flex h-9 items-center gap-2 rounded-full px-3.5 text-xs font-semibold transition-colors ${
                    active
                      ? "bg-sky-600 text-white shadow-xs"
                      : completed
                        ? "bg-slate-100 dark:bg-slate-800 text-slate-800 dark:text-slate-100 hover:bg-slate-200/80 dark:hover:bg-slate-700 cursor-pointer"
                        : clickable
                          ? "bg-slate-100/80 dark:bg-slate-800/60 text-slate-600 dark:text-slate-300 hover:text-slate-900 dark:hover:text-white cursor-pointer"
                          : "bg-slate-100/70 dark:bg-slate-800/40 text-slate-400 dark:text-slate-500 cursor-not-allowed"
                  }`}
                >
                  {completed && (
                    <CheckmarkDraw
                      className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400"
                      reducedMotion={reducedMotion}
                    />
                  )}
                  <span>
                    {s.id}. {s.label}
                  </span>
                </button>
              );
            })}
          </div>
        </div>

        {/* Fixed-Height Scrollable Body */}
        <div ref={bodyRef} className="thin-scroll flex-1 min-h-0 overflow-y-auto px-6 py-5 space-y-5">
          {/* STEP 1: Job Name + Focused Source / Target Switcher Card (Synvero-style) */}
          {step === 1 && (
            <>
              <div>
                <label className="block text-xs font-semibold text-slate-700 dark:text-slate-200 mb-1.5">
                  {t.jobNameLabel}
                </label>
                <input
                  required
                  value={job.name}
                  onChange={(e) => {
                    const val = e.target.value;
                    setNameManuallyEdited(val.trim().length > 0);
                    setJob((prev) => ({ ...prev, name: val }));
                  }}
                  placeholder={t.jobNamePlaceholder}
                  className={inputCls}
                />
                <p className="text-[11px] text-slate-500 dark:text-slate-400 mt-1">
                  {t.wizardAutoNameHint}
                </p>
              </div>

              <div className={`${sectionCardCls} space-y-4`}>
                {/* 2-Card Focus Selector: 1. SOURCE | 2. TARGET */}
                <div className="grid grid-cols-2 gap-3">
                  <button
                    type="button"
                    onClick={() => setStep1Pane("source")}
                    className={`rounded-xl border p-3 text-left transition-colors cursor-pointer ${
                      step1Pane === "source"
                        ? "border-sky-500 bg-white dark:bg-slate-900 shadow-xs ring-2 ring-sky-500/15"
                        : "border-slate-200/90 dark:border-white/10 bg-white/60 dark:bg-slate-900/40 hover:border-slate-300 dark:hover:border-white/20"
                    }`}
                  >
                    <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                      1. {isDe ? "QUELLE" : "SOURCE"}
                    </div>
                    <div className="mt-1 truncate text-sm font-medium text-slate-900 dark:text-slate-100">
                      {sourcePreview}
                    </div>
                  </button>

                  <button
                    type="button"
                    onClick={() => setStep1Pane("target")}
                    className={`rounded-xl border p-3 text-left transition-colors cursor-pointer ${
                      step1Pane === "target"
                        ? "border-sky-500 bg-white dark:bg-slate-900 shadow-xs ring-2 ring-sky-500/15"
                        : "border-slate-200/90 dark:border-white/10 bg-white/60 dark:bg-slate-900/40 hover:border-slate-300 dark:hover:border-white/20"
                    }`}
                  >
                    <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                      2. {isDe ? "ZIEL" : "TARGET"} ({shortTargetLabel(job.target.kind, t)})
                    </div>
                    <div className="mt-1 truncate text-sm font-medium text-slate-900 dark:text-slate-100">
                      {targetSummary(job.target, t)}
                    </div>
                  </button>
                </div>

                {/* Active Pane: SOURCE */}
                {step1Pane === "source" && (
                  <div className="space-y-3 pt-1">
                    <div className="flex items-center justify-between">
                      <label className="text-xs font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
                        <FolderPlus className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                        {t.sourceFoldersLabel}
                      </label>
                      <button
                        type="button"
                        onClick={() => updateSources([...job.sources, ""])}
                        className="text-xs font-semibold text-sky-600 dark:text-sky-400 hover:underline cursor-pointer"
                      >
                        {t.addPath}
                      </button>
                    </div>

                    <div className="space-y-2.5">
                      {job.sources.map((src, idx) => (
                        <div key={idx} className="flex gap-2">
                          <input
                            value={src}
                            onChange={(e) => {
                              const next = [...job.sources];
                              next[idx] = e.target.value;
                              updateSources(next);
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
                                updateSources(next);
                              }
                            }}
                            className={secondaryBtnCls}
                          >
                            <FolderOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                            {t.browse}
                          </button>
                          {job.sources.length > 1 && (
                            <button
                              type="button"
                              onClick={() =>
                                updateSources(job.sources.filter((_, i) => i !== idx))
                              }
                              className="h-10 w-10 shrink-0 rounded-xl border border-slate-200 dark:border-slate-700 text-rose-600 dark:text-rose-400 hover:bg-rose-50 dark:hover:bg-rose-950/40 transition cursor-pointer"
                            >
                              ×
                            </button>
                          )}
                        </div>
                      ))}
                    </div>

                    {hasValidSources && (
                      <div className="flex justify-end pt-1">
                        <button
                          type="button"
                          onClick={() => setStep1Pane("target")}
                          className="text-xs font-semibold text-sky-600 dark:text-sky-400 hover:underline cursor-pointer"
                        >
                          {isDe ? "Weiter zum Zielspeicher →" : "Configure destination target →"}
                        </button>
                      </div>
                    )}
                  </div>
                )}

                {/* Active Pane: TARGET */}
                {step1Pane === "target" && (
                  <div className="space-y-4 pt-1">
                    <TargetFields
                      target={job.target}
                      onChange={updateTarget}
                      t={t}
                      reducedMotion={reducedMotion}
                      inputCls={inputCls}
                      secondaryBtnCls={secondaryBtnCls}
                      layoutId="wizard-primary-target"
                    />

                    {job.target.kind !== "local" && (
                      <div className="flex flex-wrap items-center gap-3 pt-1">
                        <button
                          type="button"
                          onClick={handleTest}
                          disabled={testing}
                          className={secondaryBtnCls}
                        >
                          {testing ? t.testingConnection : t.testConnection}
                        </button>
                        {testResult && (
                          <span
                            className={`inline-flex items-center gap-1.5 text-xs font-medium ${
                              testResult.ok
                                ? "text-emerald-600 dark:text-emerald-400"
                                : "text-rose-600 dark:text-rose-400"
                            }`}
                          >
                            {testResult.ok && (
                              <CheckmarkDraw
                                className="h-4 w-4 shrink-0"
                                reducedMotion={reducedMotion}
                              />
                            )}
                            {testResult.msg}
                          </span>
                        )}
                      </div>
                    )}

                    {/* Optional 3-2-1 Secondary Offsite Replication */}
                    <div className="rounded-xl border border-slate-200/90 dark:border-white/10 bg-white dark:bg-slate-900/60 p-3.5 space-y-3">
                      <ToggleSquash
                        checked={Boolean(job.replication_target)}
                        onChange={(enabled) => {
                          setRepTestResult(null);
                          setJob({
                            ...job,
                            replication_target: enabled ? defaultTargetOf("s3") : null,
                          });
                        }}
                        label={t.replicationTitle}
                        description={t.replicationDesc}
                        reducedMotion={reducedMotion}
                      />
                      {job.replication_target && (
                        <div className="pt-3 border-t border-slate-200/80 dark:border-white/8 space-y-3">
                          <TargetFields
                            target={job.replication_target}
                            onChange={(next) => {
                              setRepTestResult(null);
                              setJob({ ...job, replication_target: next });
                            }}
                            t={t}
                            reducedMotion={reducedMotion}
                            inputCls={inputCls}
                            secondaryBtnCls={secondaryBtnCls}
                            layoutId="wizard-replication-target"
                            showUsbOptions={false}
                          />
                          <div className="flex items-center gap-3">
                            <button
                              type="button"
                              onClick={handleTestReplication}
                              disabled={repTesting}
                              className={secondaryBtnCls}
                            >
                              {repTesting ? t.testingConnection : t.testReplication}
                            </button>
                            {repTestResult && (
                              <span
                                className={`inline-flex items-center gap-1.5 text-xs font-medium ${
                                  repTestResult.ok
                                    ? "text-emerald-600 dark:text-emerald-400"
                                    : "text-rose-600 dark:text-rose-400"
                                }`}
                              >
                                {repTestResult.ok && (
                                  <CheckmarkDraw
                                    className="h-4 w-4 shrink-0"
                                    reducedMotion={reducedMotion}
                                  />
                                )}
                                {repTestResult.msg}
                              </span>
                            )}
                          </div>
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </div>
            </>
          )}

          {/* STEP 2: Backup Mode, Schedule, Retention & Maintenance */}
          {step === 2 && (
            <>
              <div className="space-y-2.5">
                <p className="text-xs font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
                  <Shield className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {t.backupModeLabel}
                </p>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  {modeCards.map((m) => {
                    const selected = job.backup_mode === m.id;
                    return (
                      <button
                        key={m.id}
                        type="button"
                        onClick={() => setJob({ ...job, backup_mode: m.id })}
                        className={`rounded-2xl border p-3.5 text-left transition-colors cursor-pointer ${
                          selected
                            ? "border-sky-500 bg-sky-50/70 dark:bg-sky-950/35 ring-2 ring-sky-500/15"
                            : "border-slate-200/90 dark:border-white/10 bg-slate-50/60 dark:bg-slate-900/45 hover:border-slate-300 dark:hover:border-white/20"
                        }`}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span
                            className={`text-sm font-semibold ${
                              selected
                                ? "text-sky-700 dark:text-sky-400"
                                : "text-slate-900 dark:text-slate-100"
                            }`}
                          >
                            {m.title}
                          </span>
                          {selected && (
                            <Check className="h-4 w-4 text-sky-600 dark:text-sky-400 shrink-0" />
                          )}
                        </div>
                        <p className="text-xs text-slate-600 dark:text-slate-300 mt-1 leading-relaxed">
                          {m.desc}
                        </p>
                      </button>
                    );
                  })}
                </div>
                {(job.backup_mode === "incremental" || job.backup_mode === "differential") && (
                  <div className="max-w-xs pt-1">
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      {t.fullEveryLabel}
                    </label>
                    <input
                      type="number"
                      min={0}
                      value={job.full_every_n_runs}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          full_every_n_runs: Math.max(0, Number(e.target.value) || 0),
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                )}
                {job.backup_mode === "cdp" && (
                  <div className="max-w-xs pt-1">
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      CDP Debounce Window (seconds, 15–300)
                    </label>
                    <input
                      type="number"
                      min={15}
                      max={300}
                      value={job.cdp_debounce_secs ?? 30}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          cdp_debounce_secs: Math.min(
                            300,
                            Math.max(15, Number(e.target.value) || 30)
                          ),
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                )}
              </div>

              <div className={`${sectionCardCls} space-y-3.5`}>
                <p className="text-xs font-semibold text-slate-700 dark:text-slate-200">
                  {t.tabSchedule}
                </p>
                <TabPillGlide
                  layoutId="wizard-schedule-mode"
                  size="sm"
                  variant="subtle"
                  fullWidth
                  activeId={job.schedule.mode}
                  onChange={setScheduleMode}
                  reducedMotion={reducedMotion}
                  items={[
                    { id: "manual", label: t.schedManual },
                    { id: "interval", label: t.schedInterval },
                    { id: "daily", label: t.schedDaily },
                    { id: "weekly", label: t.schedWeekly },
                    { id: "cron", label: t.schedCron },
                  ]}
                />

                {job.schedule.mode === "interval" && (
                  <div className="max-w-xs">
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      {t.everyMinutes}
                    </label>
                    <input
                      type="number"
                      min={5}
                      value={job.schedule.every_minutes}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          schedule: {
                            mode: "interval",
                            every_minutes: Math.max(5, Number(e.target.value) || 60),
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                )}

                {(job.schedule.mode === "daily" || job.schedule.mode === "weekly") && (
                  <div className="grid grid-cols-2 gap-3 max-w-sm">
                    <div>
                      <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                            schedule: { ...job.schedule, hour: Number(e.target.value) } as Schedule,
                          })
                        }
                        className={inputCls}
                      />
                    </div>
                    <div>
                      <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                              minute: Number(e.target.value),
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
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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

                <div className="pt-2 border-t border-slate-200/80 dark:border-white/8 space-y-3">
                  <ToggleSquash
                    checked={job.catch_up_missed}
                    onChange={(v) => setJob({ ...job, catch_up_missed: v })}
                    label={t.catchUpMissed}
                    description={t.catchUpMissedDesc}
                    reducedMotion={reducedMotion}
                  />
                  <ToggleSquash
                    checked={job.enabled}
                    onChange={(v) => setJob({ ...job, enabled: v })}
                    label={t.jobEnabledLabel}
                    description={t.jobEnabledDesc}
                    reducedMotion={reducedMotion}
                  />
                </div>
              </div>

              <div className={`${sectionCardCls} space-y-3.5`}>
                <p className="text-xs font-semibold text-slate-700 dark:text-slate-200">
                  {t.retentionTitle}
                </p>
                <div className="grid grid-cols-5 gap-2.5">
                  {(
                    [
                      ["keep_last", t.keepLast],
                      ["keep_daily", t.keepDaily],
                      ["keep_weekly", t.keepWeekly],
                      ["keep_monthly", t.keepMonthly],
                      ["keep_yearly", t.keepYearly],
                    ] as const
                  ).map(([field, label]) => (
                    <div key={field}>
                      <label className="block text-[11px] font-medium text-slate-600 dark:text-slate-300 mb-1">
                        {label}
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
                              [field]: Math.max(0, Number(e.target.value) || 0),
                            },
                          })
                        }
                        className={inputCls}
                      />
                    </div>
                  ))}
                </div>
                <p className="text-[11px] text-slate-500 dark:text-slate-400">
                  Safety floor: setting all five retention fields to 0 still keeps at least the newest snapshot during automatic pruning.
                </p>

                <div className="pt-2 border-t border-slate-200/80 dark:border-white/8 space-y-3">
                  <ToggleSquash
                    checked={job.auto_prune_after_backup}
                    onChange={(v) => setJob({ ...job, auto_prune_after_backup: v })}
                    label={t.autoPruneLabel}
                    description={t.autoPruneDesc}
                    reducedMotion={reducedMotion}
                  />
                  <div className="max-w-xs">
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                          verify_sample_percent: Math.min(
                            100,
                            Math.max(0, Number(e.target.value) || 0),
                          ),
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              </div>
            </>
          )}

          {/* STEP 3: Encryption, Filters, Performance & Power */}
          {step === 3 && (
            <>
              <div className={`${sectionCardCls} space-y-3.5`}>
                <p className="text-xs font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
                  <Lock className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {t.tabSecurity}
                </p>
                <ToggleSquash
                  checked={job.encryption_enabled}
                  onChange={(v) => setJob({ ...job, encryption_enabled: v })}
                  label={t.encryptionLabel}
                  description={t.encryptionDesc}
                  reducedMotion={reducedMotion}
                />
                {job.encryption_enabled && (
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-2 border-t border-slate-200/80 dark:border-white/8">
                    <div>
                      <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                        {t.cipherLabel}
                      </label>
                      <select
                        value={job.cipher}
                        onChange={(e) => setJob({ ...job, cipher: e.target.value as CipherSuite })}
                        className={inputCls}
                      >
                        <option value="aes256_gcm">AES-256-GCM (Hardware AES-NI)</option>
                        <option value="xchacha20_poly1305">XChaCha20-Poly1305</option>
                      </select>
                    </div>
                    <div>
                      <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                  </div>
                )}
              </div>

              <div className={`${sectionCardCls} space-y-3.5`}>
                <p className="text-xs font-semibold text-slate-700 dark:text-slate-200">
                  {t.filterPresetsTitle}
                </p>
                <div className="divide-y divide-slate-200/80 dark:divide-white/8 rounded-xl border border-slate-200/90 dark:border-white/10 bg-white dark:bg-slate-900/60">
                  {presetOptions.map((preset) => {
                    const active = job.filter_presets.includes(preset.id);
                    return (
                      <div key={preset.id} className="px-3.5 py-2.5">
                        <ToggleSquash
                          checked={active}
                          onChange={(checked) => {
                            const next = checked
                              ? [...job.filter_presets, preset.id]
                              : job.filter_presets.filter((p) => p !== preset.id);
                            setJob({ ...job, filter_presets: next });
                          }}
                          label={preset.label}
                          description={preset.desc}
                          reducedMotion={reducedMotion}
                        />
                      </div>
                    );
                  })}
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                    placeholder={"*.tmp\n**/Cache/**"}
                    className="w-full rounded-xl border border-slate-200 dark:border-slate-700/80 bg-white dark:bg-slate-900/80 px-3.5 py-2.5 font-mono text-xs text-slate-900 dark:text-slate-100 placeholder:text-slate-400 focus:border-sky-600 focus:outline-none focus:ring-2 focus:ring-sky-600/20"
                  />
                </div>

                {/* v0.4.0 Advanced Filters & Symlinks */}
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-2 border-t border-slate-200/70 dark:border-white/[0.07]">
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      Max File Size (MiB, 0 = unlimited)
                    </label>
                    <input
                      type="number"
                      min={0}
                      value={
                        job.advanced_filters?.max_file_size_bytes
                          ? Math.round(job.advanced_filters.max_file_size_bytes / (1024 * 1024))
                          : 0
                      }
                      onChange={(e) => {
                        const mib = Math.max(0, Number(e.target.value) || 0);
                        setJob({
                          ...job,
                          advanced_filters: {
                            regex_exclude: job.advanced_filters?.regex_exclude ?? [],
                            skip_hidden_files: job.advanced_filters?.skip_hidden_files ?? false,
                            skip_system_files: job.advanced_filters?.skip_system_files ?? false,
                            symlink_policy: job.advanced_filters?.symlink_policy ?? "skip",
                            max_file_size_bytes: mib > 0 ? mib * 1024 * 1024 : null,
                          },
                        });
                      }}
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      Symlink Policy
                    </label>
                    <select
                      value={job.advanced_filters?.symlink_policy ?? "skip"}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          advanced_filters: {
                            max_file_size_bytes: job.advanced_filters?.max_file_size_bytes ?? null,
                            regex_exclude: job.advanced_filters?.regex_exclude ?? [],
                            skip_hidden_files: job.advanced_filters?.skip_hidden_files ?? false,
                            skip_system_files: job.advanced_filters?.skip_system_files ?? false,
                            symlink_policy: e.target.value as "skip" | "store_link" | "follow",
                          },
                        })
                      }
                      className={inputCls}
                    >
                      <option value="skip">Skip symlinks</option>
                      <option value="store_link">Store link target</option>
                      <option value="follow">Follow symlinks</option>
                    </select>
                  </div>
                  <div className="sm:col-span-2">
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      Regex Exclude Patterns (one per line)
                    </label>
                    <textarea
                      rows={2}
                      value={(job.advanced_filters?.regex_exclude ?? []).join("\n")}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          advanced_filters: {
                            max_file_size_bytes: job.advanced_filters?.max_file_size_bytes ?? null,
                            skip_hidden_files: job.advanced_filters?.skip_hidden_files ?? false,
                            skip_system_files: job.advanced_filters?.skip_system_files ?? false,
                            symlink_policy: job.advanced_filters?.symlink_policy ?? "skip",
                            regex_exclude: e.target.value
                              .split("\n")
                              .map((s) => s.trim())
                              .filter(Boolean),
                          },
                        })
                      }
                      placeholder={"(?i)\\.bak\\d+$"}
                      className="w-full rounded-xl border border-slate-200 dark:border-slate-700/80 bg-white dark:bg-slate-900/80 px-3.5 py-2 font-mono text-xs text-slate-900 dark:text-slate-100 placeholder:text-slate-400 focus:border-sky-600 focus:outline-none focus:ring-2 focus:ring-sky-600/20"
                    />
                  </div>
                  <ToggleSquash
                    checked={job.advanced_filters?.skip_hidden_files ?? false}
                    onChange={(v) =>
                      setJob({
                        ...job,
                        advanced_filters: {
                          max_file_size_bytes: job.advanced_filters?.max_file_size_bytes ?? null,
                          regex_exclude: job.advanced_filters?.regex_exclude ?? [],
                          skip_system_files: job.advanced_filters?.skip_system_files ?? false,
                          symlink_policy: job.advanced_filters?.symlink_policy ?? "skip",
                          skip_hidden_files: v,
                        },
                      })
                    }
                    label="Skip hidden files"
                    reducedMotion={reducedMotion}
                  />
                  <ToggleSquash
                    checked={job.advanced_filters?.skip_system_files ?? false}
                    onChange={(v) =>
                      setJob({
                        ...job,
                        advanced_filters: {
                          max_file_size_bytes: job.advanced_filters?.max_file_size_bytes ?? null,
                          regex_exclude: job.advanced_filters?.regex_exclude ?? [],
                          skip_hidden_files: job.advanced_filters?.skip_hidden_files ?? false,
                          symlink_policy: job.advanced_filters?.symlink_policy ?? "skip",
                          skip_system_files: v,
                        },
                      })
                    }
                    label="Skip OS system files"
                    reducedMotion={reducedMotion}
                  />
                </div>
              </div>

              {/* v0.4.0 Ransomware Early Warning & Immutable Append-Only */}
              <div className={`${sectionCardCls} space-y-3.5`}>
                <p className="text-xs font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
                  <Shield className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  Ransomware Guard & Immutability
                </p>
                <div className="space-y-3">
                  <ToggleSquash
                    checked={job.anomaly_detection_enabled ?? true}
                    onChange={(v) => setJob({ ...job, anomaly_detection_enabled: v })}
                    label="Ransomware / Mass-Change Early Warning"
                    description="Halts auto-prune & alerts if too many files change or encrypt."
                    reducedMotion={reducedMotion}
                  />
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      Alert Threshold (% changed/deleted)
                    </label>
                    <input
                      type="number"
                      min={10}
                      max={100}
                      value={job.anomaly_change_threshold_pct ?? 50}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          anomaly_change_threshold_pct: Math.min(
                            100,
                            Math.max(10, Number(e.target.value) || 50)
                          ),
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
                <div className="border-t border-slate-200/70 pt-3 dark:border-white/[0.07]">
                  <ToggleSquash
                    checked={job.append_only ?? false}
                    onChange={(v) => setJob({ ...job, append_only: v })}
                    label="Immutable Append-Only Mode"
                    description="Enforces repository-wide delete/prune protection across all Haven jobs sharing this target; combine with S3 Object Lock for provider-side immutability."
                    reducedMotion={reducedMotion}
                  />
                </div>
              </div>

              <div className={`${sectionCardCls} space-y-4`}>
                <p className="text-xs font-semibold text-slate-700 dark:text-slate-200 flex items-center gap-1.5">
                  <Sliders className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {t.tabPerformance}
                </p>

                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 items-end">
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                            max_bandwidth_kib_s: Math.max(0, Number(e.target.value) || 0),
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                            compression_level: Math.min(
                              19,
                              Math.max(0, Number(e.target.value) || 0),
                            ),
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      {t.threadsLabel}
                    </label>
                    <input
                      type="number"
                      min={0}
                      max={32}
                      value={job.performance.max_threads}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          performance: {
                            ...job.performance,
                            max_threads: Math.min(32, Math.max(0, Number(e.target.value) || 0)),
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>

                <div className="rounded-xl border border-slate-200/90 dark:border-white/10 bg-white dark:bg-slate-900/60 p-3.5 space-y-3">
                  <ToggleSquash
                    checked={job.performance.bandwidth_window_enabled}
                    onChange={(v) =>
                      setJob({
                        ...job,
                        performance: { ...job.performance, bandwidth_window_enabled: v },
                      })
                    }
                    label={t.bwWindowEnable}
                    description={t.bwWindowDesc}
                    reducedMotion={reducedMotion}
                  />
                  {job.performance.bandwidth_window_enabled && (
                    <div className="grid grid-cols-3 gap-3 pt-2 border-t border-slate-200/80 dark:border-white/8">
                      <div>
                        <label className="block text-[11px] font-medium text-slate-600 dark:text-slate-300 mb-1">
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
                                bandwidth_window_start_hour: Math.min(
                                  23,
                                  Math.max(0, Number(e.target.value) || 0),
                                ),
                              },
                            })
                          }
                          className={inputCls}
                        />
                      </div>
                      <div>
                        <label className="block text-[11px] font-medium text-slate-600 dark:text-slate-300 mb-1">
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
                                bandwidth_window_end_hour: Math.min(
                                  23,
                                  Math.max(0, Number(e.target.value) || 0),
                                ),
                              },
                            })
                          }
                          className={inputCls}
                        />
                      </div>
                      <div>
                        <label className="block text-[11px] font-medium text-slate-600 dark:text-slate-300 mb-1">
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
                                bandwidth_window_limit_kib_s: Math.max(
                                  0,
                                  Number(e.target.value) || 0,
                                ),
                              },
                            })
                          }
                          className={inputCls}
                        />
                      </div>
                    </div>
                  )}
                </div>

                <div className="divide-y divide-slate-200/80 dark:divide-white/8 rounded-xl border border-slate-200/90 dark:border-white/10 bg-white dark:bg-slate-900/60">
                  <div className="px-3.5 py-2.5">
                    <ToggleSquash
                      checked={job.performance.adaptive_compression}
                      onChange={(v) =>
                        setJob({
                          ...job,
                          performance: { ...job.performance, adaptive_compression: v },
                        })
                      }
                      label={t.adaptiveCompLabel}
                      description={t.adaptiveCompDesc}
                      reducedMotion={reducedMotion}
                    />
                  </div>
                  <div className="px-3.5 py-2.5">
                    <ToggleSquash
                      checked={job.performance.use_vss}
                      onChange={(v) =>
                        setJob({ ...job, performance: { ...job.performance, use_vss: v } })
                      }
                      label={t.vssLabel}
                      description={t.vssDesc}
                      reducedMotion={reducedMotion}
                    />
                  </div>
                  <div className="px-3.5 py-2.5">
                    <ToggleSquash
                      checked={job.performance.low_io_priority}
                      onChange={(v) =>
                        setJob({
                          ...job,
                          performance: { ...job.performance, low_io_priority: v },
                        })
                      }
                      label={t.lowPriorityLabel}
                      description={t.lowPriorityDesc}
                      reducedMotion={reducedMotion}
                    />
                  </div>
                  <div className="px-3.5 py-2.5">
                    <ToggleSquash
                      checked={job.performance.pause_on_battery}
                      onChange={(v) =>
                        setJob({
                          ...job,
                          performance: { ...job.performance, pause_on_battery: v },
                        })
                      }
                      label={t.pauseBatteryLabel}
                      description={t.pauseBatteryDesc}
                      reducedMotion={reducedMotion}
                    />
                  </div>
                  <div className="px-3.5 py-2.5">
                    <ToggleSquash
                      checked={job.performance.pause_on_metered}
                      onChange={(v) =>
                        setJob({
                          ...job,
                          performance: { ...job.performance, pause_on_metered: v },
                        })
                      }
                      label={t.pauseMeteredLabel}
                      description={t.pauseMeteredDesc}
                      reducedMotion={reducedMotion}
                    />
                  </div>
                </div>

                <div className="max-w-xs">
                  <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-2 border-t border-slate-200/80 dark:border-white/8">
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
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
            </>
          )}
        </div>

        {/* Fixed Crisp Footer */}
        <div className="shrink-0 flex items-center justify-between gap-3 border-t border-slate-200/80 dark:border-white/8 px-6 py-4">
          {step > 1 ? (
            <button type="button" onClick={goBack} className={secondaryBtnCls}>
              <ChevronLeft className="h-4 w-4" />
              {t.wizardBack}
            </button>
          ) : (
            <button type="button" onClick={onClose} className={secondaryBtnCls}>
              {t.cancel}
            </button>
          )}

          {step < 3 ? (
            <button
              key="wizard-btn-next"
              type="button"
              disabled={step === 1 && !canProceedFromStep1}
              onClick={(e) => {
                e.preventDefault();
                goNext();
              }}
              className="inline-flex h-10 items-center gap-1.5 rounded-xl bg-sky-600 hover:bg-sky-500 px-5 text-sm font-medium text-white shadow-xs transition disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer"
            >
              {t.wizardNext}
              <ChevronRight className="h-4 w-4" />
            </button>
          ) : (
            <button
              key="wizard-btn-save"
              type="submit"
              disabled={saving || !canProceedFromStep1}
              className="inline-flex h-10 items-center gap-1.5 rounded-xl bg-sky-600 hover:bg-sky-500 px-5 text-sm font-medium text-white shadow-xs transition disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer"
            >
              {saving ? t.saving : t.saveJob}
            </button>
          )}
        </div>
      </form>
    </dialog>
  );
}
