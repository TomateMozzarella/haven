import React, { useEffect, useRef, useState } from "react";
import { CheckCircle2, FolderOpen, ShieldCheck, X } from "lucide-react";
import type { CipherSuite, StorageTarget } from "../types";
import { havenApi } from "../lib/ipc";
import { pickDirectory, pickFile } from "../lib/picker";
import type { Dict } from "../lib/i18n";
import { MagneticButton, ToggleSquash } from "./interactions";

export function ImportRepoModal({
  open,
  t,
  reducedMotion,
  onClose,
  onImported,
}: {
  open: boolean;
  t: Dict;
  reducedMotion: boolean;
  onClose: () => void;
  onImported: (message: string) => Promise<void>;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState("Recovered Backup");
  const [target, setTarget] = useState<StorageTarget>({
    kind: "local",
    path: "",
    usb_volume_label: "",
    trigger_on_connect: false,
  });
  const [encryptionEnabled, setEncryptionEnabled] = useState(true);
  const [cipher, setCipher] = useState<CipherSuite>("aes256_gcm");
  const [passphrase, setPassphrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [status, setStatus] = useState<{ ok: boolean; msg: string } | null>(null);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open) {
      setStatus(null);
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open]);

  const inputCls =
    "w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-sm text-[var(--haven-text)] focus:border-[var(--haven-accent)] focus:outline-none";

  const setKind = (kind: StorageTarget["kind"]) => {
    setStatus(null);
    if (kind === "local") setTarget({ kind: "local", path: "", usb_volume_label: "", trigger_on_connect: false });
    else if (kind === "smb") setTarget({ kind: "smb", share_path: "", username: "", password: "", domain: "" });
    else if (kind === "sftp") setTarget({ kind: "sftp", host: "", port: 22, username: "", password: "", private_key_path: "", remote_path: "/backups/haven" });
    else if (kind === "web_dav") setTarget({ kind: "web_dav", url: "https://cloud.example.com/remote.php/dav/files/user/haven", username: "", password: "" });
    else setTarget({ kind: "s3", endpoint: "https://s3.eu-central-1.amazonaws.com", region: "eu-central-1", bucket: "", prefix: "haven", access_key_id: "", secret_access_key: "", force_path_style: false });
  };

  const handleTest = async () => {
    setTesting(true);
    setStatus(null);
    try {
      const msg = await havenApi.testTarget(target);
      setStatus({ ok: true, msg });
    } catch (e) {
      setStatus({ ok: false, msg: e instanceof Error ? e.message : String(e) });
    } finally {
      setTesting(false);
    }
  };

  const handleImport = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    setBusy(true);
    setStatus(null);
    try {
      const res = await havenApi.importRepository({
        name: name.trim(),
        target,
        encryption_enabled: encryptionEnabled,
        cipher,
        passphrase: passphrase || undefined,
      });
      await onImported(`${res.job.name}: ${res.snapshots_imported} snapshot(s) recovered`);
      onClose();
    } catch (err) {
      setStatus({ ok: false, msg: err instanceof Error ? err.message : String(err) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog ref={dialogRef} aria-labelledby="import-repo-title" onClose={onClose}>
      <form
        onSubmit={handleImport}
        className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden w-[min(94vw,640px)]"
      >
        <div className="flex items-center justify-between border-b border-[var(--haven-border)] px-6 py-4">
          <div>
            <div className="flex items-center gap-2">
              <ShieldCheck className="h-4 w-4 text-[var(--haven-accent)]" />
              <h1 id="import-repo-title" className="text-base font-semibold">
                {t.importRepoTitle}
              </h1>
            </div>
            <p className="mt-0.5 text-xs text-[var(--haven-muted)]">{t.importRepoSubtitle}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t.close}
            className="flex h-8 w-8 items-center justify-center rounded-xl text-slate-500 dark:text-slate-400 hover:bg-slate-200/80 dark:hover:bg-white/12 hover:text-slate-900 dark:hover:text-white transition-colors cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="max-h-[60vh] overflow-y-auto p-6 space-y-4">
          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1">{t.importRepoName}</label>
            <input value={name} onChange={(e) => setName(e.target.value)} required className={inputCls} />
          </div>

          <div className="grid grid-cols-5 gap-2">
            {(
              [
                ["local", t.targetLocal],
                ["smb", t.targetSmb],
                ["sftp", t.targetSftp],
                ["s3", t.targetS3],
                ["web_dav", t.targetWebDav],
              ] as const
            ).map(([k, lbl]) => (
              <button
                key={k}
                type="button"
                onClick={() => setKind(k)}
                className={`rounded-xl border px-2 py-2 text-xs font-semibold cursor-pointer ${
                  target.kind === k
                    ? "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                    : "border-[var(--haven-border)] bg-[var(--haven-bg)] text-[var(--haven-muted)]"
                }`}
              >
                {lbl}
              </button>
            ))}
          </div>

          {target.kind === "local" && (
            <div className="flex gap-2">
              <input
                value={target.path}
                onChange={(e) => setTarget({ ...target, path: e.target.value })}
                placeholder="E:\HavenBackups\Repo"
                className={inputCls}
              />
              <button
                type="button"
                onClick={async () => {
                  const picked = await pickDirectory(t.targetPath);
                  if (picked) setTarget({ ...target, path: picked });
                }}
                className="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 py-2 text-xs font-medium cursor-pointer"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {t.browse}
              </button>
            </div>
          )}

          {target.kind === "smb" && (
            <div className="grid grid-cols-2 gap-3">
              <input className={`col-span-2 ${inputCls}`} value={target.share_path} onChange={(e) => setTarget({ ...target, share_path: e.target.value })} placeholder="\\nas\backups\haven" />
              <input className={inputCls} value={target.username ?? ""} onChange={(e) => setTarget({ ...target, username: e.target.value })} placeholder={t.usernameOpt} />
              <input type="password" className={inputCls} value={target.password ?? ""} onChange={(e) => setTarget({ ...target, password: e.target.value })} placeholder={t.passwordOpt} />
            </div>
          )}

          {target.kind === "sftp" && (
            <div className="grid grid-cols-2 gap-3">
              <input className={inputCls} value={target.host} onChange={(e) => setTarget({ ...target, host: e.target.value })} placeholder={t.host} />
              <input type="number" className={inputCls} value={target.port} onChange={(e) => setTarget({ ...target, port: Number(e.target.value) || 22 })} placeholder={t.port} />
              <input className={inputCls} value={target.username} onChange={(e) => setTarget({ ...target, username: e.target.value })} placeholder={t.username} />
              <input type="password" className={inputCls} value={target.password ?? ""} onChange={(e) => setTarget({ ...target, password: e.target.value })} placeholder={t.password} />
              <div className="col-span-2 flex gap-2">
                <input className={inputCls} value={target.private_key_path ?? ""} onChange={(e) => setTarget({ ...target, private_key_path: e.target.value })} placeholder={t.sshKeyPath} />
                <button
                  type="button"
                  onClick={async () => {
                    const f = await pickFile(t.sshKeyPath);
                    if (f) setTarget({ ...target, private_key_path: f });
                  }}
                  className="shrink-0 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 text-xs cursor-pointer"
                >
                  {t.browse}
                </button>
              </div>
              <input className={`col-span-2 ${inputCls}`} value={target.remote_path} onChange={(e) => setTarget({ ...target, remote_path: e.target.value })} placeholder={t.remotePath} />
              <input className={`col-span-2 ${inputCls} font-mono text-xs`} value={target.host_key_fingerprint ?? ""} onChange={(e) => setTarget({ ...target, host_key_fingerprint: e.target.value || undefined })} placeholder="SSH Host Key Fingerprint (SHA256:..., optional)" />
            </div>
          )}

          {target.kind === "s3" && (
            <div className="grid grid-cols-2 gap-3">
              <input className={inputCls} value={target.endpoint} onChange={(e) => setTarget({ ...target, endpoint: e.target.value })} placeholder={t.s3Endpoint} />
              <input className={inputCls} value={target.region} onChange={(e) => setTarget({ ...target, region: e.target.value })} placeholder={t.s3Region} />
              <input className={inputCls} value={target.bucket} onChange={(e) => setTarget({ ...target, bucket: e.target.value })} placeholder={t.s3Bucket} />
              <input className={inputCls} value={target.prefix} onChange={(e) => setTarget({ ...target, prefix: e.target.value })} placeholder={t.s3Prefix} />
              <input className={inputCls} value={target.access_key_id} onChange={(e) => setTarget({ ...target, access_key_id: e.target.value })} placeholder={t.s3AccessKey} />
              <input type="password" className={inputCls} value={target.secret_access_key} onChange={(e) => setTarget({ ...target, secret_access_key: e.target.value })} placeholder={t.s3SecretKey} />
            </div>
          )}

          {target.kind === "web_dav" && (
            <div className="grid grid-cols-2 gap-3">
              <input className={`col-span-2 ${inputCls}`} value={target.url} onChange={(e) => setTarget({ ...target, url: e.target.value })} placeholder={t.webdavUrl} />
              <input className={inputCls} value={target.username ?? ""} onChange={(e) => setTarget({ ...target, username: e.target.value })} placeholder={t.username} />
              <input type="password" className={inputCls} value={target.password ?? ""} onChange={(e) => setTarget({ ...target, password: e.target.value })} placeholder={t.passwordToken} />
            </div>
          )}

          <div className="space-y-3 border-t border-[var(--haven-border)] pt-3">
            <ToggleSquash
              checked={encryptionEnabled}
              onChange={setEncryptionEnabled}
              label={t.encryptionLabel}
              reducedMotion={reducedMotion}
            />
            {encryptionEnabled && (
              <div className="grid grid-cols-2 gap-3">
                <select value={cipher} onChange={(e) => setCipher(e.target.value as CipherSuite)} className={inputCls}>
                  <option value="aes256_gcm">AES-256-GCM</option>
                  <option value="x_cha_cha20_poly1305">XChaCha20-Poly1305</option>
                </select>
                <input
                  type="password"
                  value={passphrase}
                  onChange={(e) => setPassphrase(e.target.value)}
                  placeholder={t.passphrasePlaceholder}
                  className={inputCls}
                />
              </div>
            )}
          </div>

          <div className="flex items-center gap-3">
            <button
              type="button"
              onClick={handleTest}
              disabled={testing}
              className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 py-2 text-xs font-medium cursor-pointer"
            >
              {testing ? t.testingConnection : t.testConnection}
            </button>
            {status && (
              <span className={`inline-flex items-center gap-1.5 text-xs ${status.ok ? "text-[var(--haven-accent)]" : "text-rose-400"}`}>
                {status.ok && <CheckCircle2 className="h-3.5 w-3.5" />}
                {status.msg}
              </span>
            )}
          </div>
        </div>

        <div className="flex items-center justify-end gap-3 border-t border-[var(--haven-border)] px-6 py-4 bg-[var(--haven-surface-elevated)]/40">
          <button type="button" onClick={onClose} className="rounded-lg px-4 py-2 text-xs text-[var(--haven-muted)] cursor-pointer">
            {t.cancel}
          </button>
          <MagneticButton
            type="submit"
            disabled={busy || !name.trim()}
            reducedMotion={reducedMotion}
            className="rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-5 py-2 text-xs font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
          >
            {busy ? t.importingRepo : t.importRepoBtn}
          </MagneticButton>
        </div>
      </form>
    </dialog>
  );
}
