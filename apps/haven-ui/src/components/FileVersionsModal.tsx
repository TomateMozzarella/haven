import React, { useEffect, useRef, useState } from "react";
import { History, RotateCcw, X } from "lucide-react";
import type { FileVersionEntry } from "../types";
import { havenApi } from "../lib/ipc";
import { backupModeLabel, formatBytes, formatDateTime } from "../lib/format";
import type { Dict } from "../lib/i18n";

export function FileVersionsModal({
  open,
  jobId,
  relPath,
  t,
  onClose,
  onPickVersionRestore,
}: {
  open: boolean;
  jobId: string;
  relPath: string;
  t: Dict;
  onClose: () => void;
  onPickVersionRestore: (snapshotId: string, relPath: string) => void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [versions, setVersions] = useState<FileVersionEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open) {
      if (!dlg.open) dlg.showModal();
      setLoading(true);
      setError(null);
      havenApi
        .listFileVersions(jobId, relPath)
        .then(setVersions)
        .catch((e) => setError(e instanceof Error ? e.message : String(e)))
        .finally(() => setLoading(false));
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open, jobId, relPath]);

  return (
    <dialog ref={dialogRef} aria-labelledby="versions-modal-title" onClose={onClose}>
      <div className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden w-[min(92vw,580px)]">
        <div className="flex items-center justify-between border-b border-[var(--haven-border)] px-6 py-4">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <History className="h-4 w-4 text-[var(--haven-accent)]" />
              <h1 id="versions-modal-title" className="text-base font-semibold">
                {t.fileVersionsTitle}
              </h1>
            </div>
            <p className="mt-0.5 truncate font-mono text-[11px] text-[var(--haven-muted)]">
              {relPath}
            </p>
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

        <div className="max-h-[55vh] overflow-y-auto p-5 space-y-2">
          {loading && (
            <div className="space-y-2">
              {[0, 1, 2].map((i) => (
                <div key={i} className="haven-skeleton h-14 rounded-xl" />
              ))}
            </div>
          )}
          {error && <p className="text-xs text-rose-400">{error}</p>}
          {!loading && !error && versions.length === 0 && (
            <p className="py-8 text-center text-xs text-[var(--haven-muted)]">{t.noVersionsFound}</p>
          )}
          {!loading &&
            !error &&
            versions.map((v, idx) => (
              <div
                key={v.snapshot_id}
                className="flex items-center justify-between gap-3 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/60 px-4 py-3 text-xs"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <span className="font-semibold">{formatDateTime(v.created_at)}</span>
                    {idx === 0 && (
                      <span className="rounded-full bg-[var(--haven-accent-soft)] px-2 py-0.5 text-[10px] font-semibold text-[var(--haven-accent)]">
                        Latest
                      </span>
                    )}
                    <span className="rounded bg-[var(--haven-surface-elevated)] px-1.5 py-0.5 text-[10px] text-[var(--haven-muted)]">
                      {backupModeLabel(v.backup_mode)}
                    </span>
                  </div>
                  <p className="mt-0.5 text-[11px] text-[var(--haven-muted)] font-mono">
                    {formatBytes(v.size)} · {v.snapshot_id.slice(0, 10)}
                    {v.file_hash ? ` · #${v.file_hash.slice(0, 8)}` : ""}
                  </p>
                </div>
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onPickVersionRestore(v.snapshot_id, relPath);
                  }}
                  className="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-3 py-1.5 text-[11px] font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
                >
                  <RotateCcw className="h-3 w-3" />
                  {t.restoreThisVersion}
                </button>
              </div>
            ))}
        </div>
      </div>
    </dialog>
  );
}
