import React, { useEffect, useRef, useState } from "react";
import { CheckCircle2, FolderPlus, Lock, Server, Shield, Sliders, X } from "lucide-react";
import type { BackupJob, CipherSuite, Schedule, StorageTarget } from "../types";
import { havenApi } from "../lib/ipc";
import { MagneticButton, TabPillGlide, ToggleSquash } from "./interactions";

const PRESET_OPTIONS = [
  { id: "system_temp", label: "System & Temp", desc: "Papierkorb, Temp-Ordner, pagefile.sys" },
  { id: "dev_caches", label: "Entwickler-Caches", desc: "node_modules, target/debug, .venv, __pycache__" },
  { id: "browser_caches", label: "Browser-Caches", desc: "GPUCache, Code Cache, CacheStorage" },
  { id: "os_junk", label: "OS-Hilfsdateien", desc: "Thumbs.db, desktop.ini, .DS_Store" },
];

type EditorTab = "general" | "target" | "security" | "schedule" | "filters" | "performance";

function createEmptyJob(): BackupJob {
  const now = new Date().toISOString();
  return {
    id: crypto.randomUUID(),
    name: "",
    enabled: true,
    sources: [""],
    target: { kind: "local", path: "", usb_volume_label: "", trigger_on_connect: false },
    backup_mode: "incremental_forever",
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
      max_threads: 0,
      compression_level: 3,
      adaptive_compression: true,
      pause_on_battery: true,
      low_io_priority: true,
      use_vss: true,
    },
    hooks: { pre_backup_cmd: "", post_backup_cmd: "", abort_on_pre_failure: false },
    created_at: now,
    updated_at: now,
  };
}

export function JobEditorModal({
  open,
  initialJob,
  onClose,
  onSave,
  reducedMotion,
}: {
  open: boolean;
  initialJob: BackupJob | null;
  onClose: () => void;
  onSave: (job: BackupJob) => Promise<void>;
  reducedMotion: boolean;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [tab, setTab] = useState<EditorTab>("general");
  const [job, setJob] = useState<BackupJob>(() => initialJob ?? createEmptyJob());
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<{ ok: boolean; msg: string } | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open) {
      setJob(initialJob ? structuredClone(initialJob) : createEmptyJob());
      setTab("general");
      setTestResult(null);
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open, initialJob]);

  const setTargetKind = (kind: StorageTarget["kind"]) => {
    setTestResult(null);
    if (kind === "local") {
      setJob((j) => ({
        ...j,
        target: { kind: "local", path: "", usb_volume_label: "", trigger_on_connect: false },
      }));
    } else if (kind === "smb") {
      setJob((j) => ({
        ...j,
        target: { kind: "smb", share_path: "", username: "", password: "", domain: "" },
      }));
    } else if (kind === "sftp") {
      setJob((j) => ({
        ...j,
        target: {
          kind: "sftp",
          host: "",
          port: 22,
          username: "",
          password: "",
          private_key_path: "",
          remote_path: "/backups/haven",
        },
      }));
    } else if (kind === "web_dav") {
      setJob((j) => ({
        ...j,
        target: {
          kind: "web_dav",
          url: "https://cloud.example.com/remote.php/dav/files/user/haven",
          username: "",
          password: "",
        },
      }));
    } else {
      setJob((j) => ({
        ...j,
        target: {
          kind: "s3",
          endpoint: "https://s3.eu-central-1.amazonaws.com",
          region: "eu-central-1",
          bucket: "",
          prefix: "haven",
          access_key_id: "",
          secret_access_key: "",
          force_path_style: false,
        },
      }));
    }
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

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleanedSources = job.sources.map((s) => s.trim()).filter(Boolean);
    if (!job.name.trim() || cleanedSources.length === 0) return;
    setSaving(true);
    try {
      await onSave({ ...job, sources: cleanedSources });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const inputCls =
    "w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-sm text-[var(--haven-text)] placeholder:text-[var(--haven-muted)] focus:border-[var(--haven-accent)] focus:outline-none";

  return (
    <dialog ref={dialogRef} aria-labelledby="job-editor-title" onClose={onClose}>
      <form
        onSubmit={handleSubmit}
        className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden"
      >
        <div className="flex items-center justify-between border-b border-[var(--haven-border)] px-6 py-4">
          <div>
            <h1 id="job-editor-title" className="text-base font-semibold text-[var(--haven-text)]">
              {initialJob ? "Backup-Job bearbeiten" : "Neuen Backup-Job anlegen"}
            </h1>
            <p className="text-xs text-[var(--haven-muted)]">
              FastCDC-Deduplizierung, adaptive Zstd-Kompression & Ende-zu-Ende-Verschlüsselung
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Schließen"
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
              { id: "general", label: "Quellen", icon: <FolderPlus className="h-3.5 w-3.5" /> },
              { id: "target", label: "Zielspeicher", icon: <Server className="h-3.5 w-3.5" /> },
              { id: "security", label: "Sicherheit", icon: <Lock className="h-3.5 w-3.5" /> },
              { id: "schedule", label: "Zeitplan", icon: <Shield className="h-3.5 w-3.5" /> },
              { id: "filters", label: "Filter" },
              { id: "performance", label: "Leistung", icon: <Sliders className="h-3.5 w-3.5" /> },
            ]}
          />
        </div>

        <div className="max-h-[60vh] overflow-y-auto px-6 py-5 space-y-4">
          {tab === "general" && (
            <>
              <div>
                <label className="block text-xs font-medium text-[var(--haven-muted)] mb-1.5">
                  Name des Backup-Jobs
                </label>
                <input
                  required
                  autoFocus
                  value={job.name}
                  onChange={(e) => setJob({ ...job, name: e.target.value })}
                  placeholder="z. B. Dokumente & Projekte → NAS"
                  className={inputCls}
                />
              </div>

              <div>
                <div className="flex items-center justify-between mb-1.5">
                  <label className="text-xs font-medium text-[var(--haven-muted)]">
                    Quellordner / Dateien
                  </label>
                  <button
                    type="button"
                    onClick={() => setJob({ ...job, sources: [...job.sources, ""] })}
                    className="text-xs font-medium text-[var(--haven-accent)] hover:underline cursor-pointer"
                  >
                    + Pfad hinzufügen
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
                        placeholder="C:\Users\Name\Documents oder /home/user/docs"
                        className={inputCls}
                      />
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

              <div>
                <label className="block text-xs font-medium text-[var(--haven-muted)] mb-1.5">
                  Backup-Modus (Full / Inkrementell / Differentiell)
                </label>
                <select
                  value={job.backup_mode}
                  onChange={(e) =>
                    setJob({
                      ...job,
                      backup_mode: e.target.value as BackupJob["backup_mode"],
                    })
                  }
                  className={inputCls}
                >
                  <option value="incremental_forever">Incremental-Forever (FastCDC Deduplizierung — Empfohlen)</option>
                  <option value="full">Vollbackup (Full Baseline)</option>
                  <option value="incremental">Inkrementell (Änderungen seit letztem Snapshot)</option>
                  <option value="differential">Differentiell (Änderungen seit letztem Vollbackup)</option>
                </select>
              </div>

              <div className="pt-2">
                <ToggleSquash
                  checked={job.enabled}
                  onChange={(v) => setJob({ ...job, enabled: v })}
                  label="Backup-Job aktiv"
                  description="Wenn deaktiviert, führt der Daemon keine geplanten Läufe für diesen Job aus."
                  reducedMotion={reducedMotion}
                />
              </div>
            </>
          )}

          {tab === "target" && (
            <>
              <div className="grid grid-cols-5 gap-2">
                {(
                  [
                    ["local", "Lokal / USB"],
                    ["smb", "SMB / NAS"],
                    ["sftp", "SFTP / SSH"],
                    ["s3", "S3 Cloud"],
                    ["web_dav", "WebDAV"],
                  ] as const
                ).map(([kind, label]) => (
                  <button
                    key={kind}
                    type="button"
                    onClick={() => setTargetKind(kind)}
                    className={`rounded-xl border px-2.5 py-2.5 text-xs font-semibold transition-colors cursor-pointer ${
                      job.target.kind === kind
                        ? "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                        : "border-[var(--haven-border)] bg-[var(--haven-bg)] text-[var(--haven-muted)] hover:text-[var(--haven-text)]"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>

              {job.target.kind === "web_dav" && (
                <div className="grid grid-cols-2 gap-3">
                  <div className="col-span-2">
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      WebDAV URL (Nextcloud, Hetzner Storage Box, Synology)
                    </label>
                    <input
                      value={job.target.url}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          target: {
                            ...(job.target as Extract<StorageTarget, { kind: "web_dav" }>),
                            url: e.target.value,
                          },
                        })
                      }
                      placeholder="https://cloud.example.com/remote.php/dav/files/user/haven"
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Benutzername</label>
                    <input
                      value={job.target.username ?? ""}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          target: {
                            ...(job.target as Extract<StorageTarget, { kind: "web_dav" }>),
                            username: e.target.value,
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Passwort / App-Token</label>
                    <input
                      type="password"
                      value={job.target.password ?? ""}
                      onChange={(e) =>
                        setJob({
                          ...job,
                          target: {
                            ...(job.target as Extract<StorageTarget, { kind: "web_dav" }>),
                            password: e.target.value,
                          },
                        })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              )}

              {job.target.kind === "local" && (
                <div className="space-y-3">
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Zielpfad</label>
                    <input
                      value={job.target.path}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...job.target, kind: "local", path: e.target.value, usb_volume_label: job.target.kind === "local" ? job.target.usb_volume_label : "", trigger_on_connect: job.target.kind === "local" ? job.target.trigger_on_connect : false } })
                      }
                      placeholder="E:\HavenBackups\Repo oder /mnt/usb/haven"
                      className={inputCls}
                    />
                  </div>
                  <ToggleSquash
                    checked={job.target.trigger_on_connect}
                    onChange={(v) =>
                      setJob({
                        ...job,
                        target: { ...(job.target as Extract<StorageTarget, { kind: "local" }>), trigger_on_connect: v },
                      })
                    }
                    label="Automatisch starten bei USB-Anschluss"
                    description="Startet das Backup automatisch, sobald das Ziellaufwerk angeschlossen wird."
                    reducedMotion={reducedMotion}
                  />
                </div>
              )}

              {job.target.kind === "smb" && (
                <div className="grid grid-cols-2 gap-3">
                  <div className="col-span-2">
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">
                      SMB-Freigabe (UNC oder Mount-Pfad)
                    </label>
                    <input
                      value={job.target.share_path}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "smb" }>), share_path: e.target.value } })
                      }
                      placeholder="\\nas.local\backups\haven"
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Benutzername (optional)</label>
                    <input
                      value={job.target.username ?? ""}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "smb" }>), username: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Passwort (optional)</label>
                    <input
                      type="password"
                      value={job.target.password ?? ""}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "smb" }>), password: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              )}

              {job.target.kind === "sftp" && (
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Host</label>
                    <input
                      value={job.target.host}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "sftp" }>), host: e.target.value } })
                      }
                      placeholder="backup.example.com"
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Port</label>
                    <input
                      type="number"
                      value={job.target.port}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "sftp" }>), port: Number(e.target.value) || 22 } })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Benutzername</label>
                    <input
                      value={job.target.username}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "sftp" }>), username: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">SSH-Key-Pfad</label>
                    <input
                      value={job.target.private_key_path ?? ""}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "sftp" }>), private_key_path: e.target.value } })
                      }
                      placeholder="~/.ssh/id_ed25519"
                      className={inputCls}
                    />
                  </div>
                  <div className="col-span-2">
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Zielverzeichnis auf Server</label>
                    <input
                      value={job.target.remote_path}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "sftp" }>), remote_path: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              )}

              {job.target.kind === "s3" && (
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">S3 Endpoint</label>
                    <input
                      value={job.target.endpoint}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "s3" }>), endpoint: e.target.value } })
                      }
                      placeholder="https://s3.eu-central-1.amazonaws.com"
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Region</label>
                    <input
                      value={job.target.region}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "s3" }>), region: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Bucket</label>
                    <input
                      value={job.target.bucket}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "s3" }>), bucket: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Prefix</label>
                    <input
                      value={job.target.prefix}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "s3" }>), prefix: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Access Key ID</label>
                    <input
                      value={job.target.access_key_id}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "s3" }>), access_key_id: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Secret Access Key</label>
                    <input
                      type="password"
                      value={job.target.secret_access_key}
                      onChange={(e) =>
                        setJob({ ...job, target: { ...(job.target as Extract<StorageTarget, { kind: "s3" }>), secret_access_key: e.target.value } })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              )}

              <div className="flex items-center gap-3 pt-2">
                <button
                  type="button"
                  onClick={handleTest}
                  disabled={testing}
                  className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3.5 py-2 text-xs font-medium hover:bg-white/10 cursor-pointer"
                >
                  {testing ? "Teste Verbindung…" : "Verbindung testen"}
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
            </>
          )}

          {tab === "security" && (
            <div className="space-y-4">
              <ToggleSquash
                checked={job.encryption_enabled}
                onChange={(v) => setJob({ ...job, encryption_enabled: v })}
                label="Ende-zu-Ende-Verschlüsselung (Zero-Knowledge)"
                description="Alle Blöcke & Dateinamen werden vor dem Speichern mit Argon2id + AEAD verschlüsselt."
                reducedMotion={reducedMotion}
              />
              {job.encryption_enabled && (
                <>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Cipher-Algorithmus</label>
                    <select
                      value={job.cipher}
                      onChange={(e) => setJob({ ...job, cipher: e.target.value as CipherSuite })}
                      className={inputCls}
                    >
                      <option value="aes256_gcm">AES-256-GCM (Hardware-beschleunigt AES-NI)</option>
                      <option value="x_cha_cha20_poly1305">XChaCha20-Poly1305 (Modern, Nonce-Misuse-resistent)</option>
                    </select>
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Repository-Passphrase</label>
                    <input
                      type="password"
                      value={job.passphrase ?? ""}
                      onChange={(e) => setJob({ ...job, passphrase: e.target.value })}
                      placeholder="Starkes Passwort für dieses Backup-Repository"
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
                    ["manual", "Manuell"],
                    ["interval", "Intervall"],
                    ["daily", "Täglich"],
                    ["weekly", "Wöchentlich"],
                    ["cron", "Cron"],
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
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">Alle X Minuten</label>
                  <input
                    type="number"
                    min={5}
                    value={job.schedule.every_minutes}
                    onChange={(e) =>
                      setJob({ ...job, schedule: { mode: "interval", every_minutes: Number(e.target.value) || 60 } })
                    }
                    className={inputCls}
                  />
                </div>
              )}

              {(job.schedule.mode === "daily" || job.schedule.mode === "weekly") && (
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Stunde (0–23)</label>
                    <input
                      type="number"
                      min={0}
                      max={23}
                      value={job.schedule.hour}
                      onChange={(e) =>
                        setJob({ ...job, schedule: { ...job.schedule, hour: Number(e.target.value) || 0 } as Schedule })
                      }
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-[var(--haven-muted)] mb-1">Minute (0–59)</label>
                    <input
                      type="number"
                      min={0}
                      max={59}
                      value={job.schedule.minute}
                      onChange={(e) =>
                        setJob({ ...job, schedule: { ...job.schedule, minute: Number(e.target.value) || 0 } as Schedule })
                      }
                      className={inputCls}
                    />
                  </div>
                </div>
              )}

              {job.schedule.mode === "cron" && (
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">Cron-Ausdruck (Sek Min Std Tag Mon Wochentag)</label>
                  <input
                    value={job.schedule.expression}
                    onChange={(e) => setJob({ ...job, schedule: { mode: "cron", expression: e.target.value } })}
                    className={inputCls}
                  />
                </div>
              )}

              <ToggleSquash
                checked={job.catch_up_missed}
                onChange={(v) => setJob({ ...job, catch_up_missed: v })}
                label="Verpasste Backups nachholen"
                description="Startet automatisch, sobald der PC wieder eingeschaltet ist."
                reducedMotion={reducedMotion}
              />

              <div className="pt-2 border-t border-[var(--haven-border)]">
                <p className="text-xs font-semibold text-[var(--haven-text)] mb-2">
                  Aufbewahrungsregeln (GFS-Retention)
                </p>
                <div className="grid grid-cols-5 gap-2">
                  {(
                    [
                      ["keep_last", "Letzte"],
                      ["keep_daily", "Täglich"],
                      ["keep_weekly", "Wöchentl."],
                      ["keep_monthly", "Monatl."],
                      ["keep_yearly", "Jährlich"],
                    ] as const
                  ).map(([field, lbl]) => (
                    <div key={field}>
                      <label className="block text-[11px] text-[var(--haven-muted)] mb-1">{lbl}</label>
                      <input
                        type="number"
                        min={0}
                        value={job.retention[field]}
                        onChange={(e) =>
                          setJob({
                            ...job,
                            retention: { ...job.retention, [field]: Number(e.target.value) || 0 },
                          })
                        }
                        className={inputCls}
                      />
                    </div>
                  ))}
                </div>
              </div>
            </div>
          )}

          {tab === "filters" && (
            <div className="space-y-4">
              <div className="space-y-2.5">
                <p className="text-xs font-semibold text-[var(--haven-text)]">Ein-Klick-Ausschluss-Presets</p>
                {PRESET_OPTIONS.map((p) => {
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
                  Eigene Ausschlussmuster (Glob, eine Zeile pro Regel)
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
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    Bandbreiten-Limit (KiB/s, 0 = unbegrenzt)
                  </label>
                  <input
                    type="number"
                    min={0}
                    value={job.performance.max_bandwidth_kib_s}
                    onChange={(e) =>
                      setJob({
                        ...job,
                        performance: { ...job.performance, max_bandwidth_kib_s: Number(e.target.value) || 0 },
                      })
                    }
                    className={inputCls}
                  />
                </div>
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">
                    Zstd-Kompression (0 = aus, 1–19)
                  </label>
                  <input
                    type="number"
                    min={0}
                    max={19}
                    value={job.performance.compression_level}
                    onChange={(e) =>
                      setJob({
                        ...job,
                        performance: { ...job.performance, compression_level: Number(e.target.value) || 0 },
                      })
                    }
                    className={inputCls}
                  />
                </div>
              </div>
              <ToggleSquash
                checked={job.performance.adaptive_compression}
                onChange={(v) => setJob({ ...job, performance: { ...job.performance, adaptive_compression: v } })}
                label="Adaptive Kompression"
                description="Überspringt bereits komprimierte Dateien (.mp4, .jpg, .zip) für maximalen Durchsatz."
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={job.performance.use_vss}
                onChange={(v) => setJob({ ...job, performance: { ...job.performance, use_vss: v } })}
                label="Windows VSS (Schattenkopien)"
                description="Sichert geöffnete und gesperrte Dateien konsistent unter Windows 11."
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={job.performance.pause_on_battery}
                onChange={(v) => setJob({ ...job, performance: { ...job.performance, pause_on_battery: v } })}
                label="Im Akkubetrieb pausieren"
                description="Schont den Akku auf Laptops bei geplanten Backups."
                reducedMotion={reducedMotion}
              />
              <div className="grid grid-cols-2 gap-3 pt-2 border-t border-[var(--haven-border)]">
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">Pre-Backup Befehl (optional)</label>
                  <input
                    value={job.hooks.pre_backup_cmd ?? ""}
                    onChange={(e) => setJob({ ...job, hooks: { ...job.hooks, pre_backup_cmd: e.target.value } })}
                    className={inputCls}
                  />
                </div>
                <div>
                  <label className="block text-xs text-[var(--haven-muted)] mb-1">Post-Backup Befehl (optional)</label>
                  <input
                    value={job.hooks.post_backup_cmd ?? ""}
                    onChange={(e) => setJob({ ...job, hooks: { ...job.hooks, post_backup_cmd: e.target.value } })}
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
            Abbrechen
          </button>
          <MagneticButton
            type="submit"
            disabled={saving || !job.name.trim()}
            reducedMotion={reducedMotion}
            className="rounded-lg bg-emerald-500 hover:bg-emerald-400 disabled:opacity-50 px-5 py-2 text-xs font-semibold text-slate-950 cursor-pointer"
          >
            {saving ? "Speichert…" : "Backup-Job speichern"}
          </MagneticButton>
        </div>
      </form>
    </dialog>
  );
}
