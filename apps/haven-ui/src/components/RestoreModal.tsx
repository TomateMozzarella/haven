import React, { useEffect, useRef, useState } from "react";
import { Eye, FolderOpen, RotateCcw, X } from "lucide-react";
import type { ConflictStrategy, DryRunRestoreReport } from "../types";
import { havenApi } from "../lib/ipc";
import { pickDirectory } from "../lib/picker";
import { formatBytes } from "../lib/format";
import type { Dict } from "../lib/i18n";
import { HoldToConfirm, MagneticButton } from "./interactions";

export function RestoreModal({
  open,
  jobId,
  snapshotId,
  selectedPaths,
  sourceRoots,
  t,
  onClose,
  onRestore,
  reducedMotion,
}: {
  open: boolean;
  jobId: string;
  snapshotId: string;
  selectedPaths: string[];
  sourceRoots?: Record<string, string>;
  t: Dict;
  onClose: () => void;
  onRestore: (
    destination: string,
    conflict: ConflictStrategy,
    restoreToOriginal: boolean
  ) => Promise<void>;
  reducedMotion: boolean;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const canRestoreOriginal = Boolean(sourceRoots && Object.keys(sourceRoots).length > 0);
  const [restoreToOriginal, setRestoreToOriginal] = useState(false);
  const [destination, setDestination] = useState("C:\\Users\\Restored\\Haven");
  const [conflict, setConflict] = useState<ConflictStrategy>("rename");
  const [preview, setPreview] = useState<DryRunRestoreReport | null>(null);
  const [previewBusy, setPreviewBusy] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open) {
      setPreview(null);
      setRestoreToOriginal(false);
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open]);

  const handleDryRun = async () => {
    if (!jobId || !snapshotId) return;
    setPreviewBusy(true);
    try {
      const report = await havenApi.dryRunRestore({
        job_id: jobId,
        snapshot_id: snapshotId,
        paths: selectedPaths,
        destination: restoreToOriginal ? "" : destination.trim(),
        conflict,
        restore_to_original: restoreToOriginal,
      });
      setPreview(report);
    } finally {
      setPreviewBusy(false);
    }
  };

  const execute = async () => {
    if (!restoreToOriginal && !destination.trim()) return;
    setBusy(true);
    try {
      await onRestore(restoreToOriginal ? "" : destination.trim(), conflict, restoreToOriginal);
      onClose();
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog ref={dialogRef} aria-labelledby="restore-modal-title" onClose={onClose}>
      <div className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden w-[min(92vw,540px)]">
        <div className="flex items-center justify-between border-b border-[var(--haven-border)] px-6 py-4">
          <div className="flex items-center gap-2.5">
            <RotateCcw className="h-4 w-4 text-[var(--haven-accent)]" />
            <h1 id="restore-modal-title" className="text-base font-semibold">
              {t.restoreTitle}
            </h1>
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

        <div className="p-6 space-y-4">
          <p className="text-xs text-[var(--haven-muted)]">
            Snapshot <code className="text-[var(--haven-accent)]">{snapshotId.slice(0, 12)}</code> ·{" "}
            {selectedPaths.length === 0
              ? t.restoreAllHint
              : `${selectedPaths.length} ${t.restoreSelectedHint}`}
          </p>

          {canRestoreOriginal && (
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={() => {
                  setRestoreToOriginal(false);
                  setPreview(null);
                }}
                className={`rounded-xl border px-3 py-2 text-xs font-medium cursor-pointer ${
                  !restoreToOriginal
                    ? "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                    : "border-[var(--haven-border)] bg-[var(--haven-bg)] text-[var(--haven-muted)]"
                }`}
              >
                {t.restoreToCustom}
              </button>
              <button
                type="button"
                onClick={() => {
                  setRestoreToOriginal(true);
                  setPreview(null);
                }}
                className={`rounded-xl border px-3 py-2 text-xs font-medium cursor-pointer ${
                  restoreToOriginal
                    ? "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                    : "border-[var(--haven-border)] bg-[var(--haven-bg)] text-[var(--haven-muted)]"
                }`}
              >
                {t.restoreToOriginal}
              </button>
            </div>
          )}

          {restoreToOriginal ? (
            <div className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/60 p-3 font-mono text-[11px] text-[var(--haven-muted)] space-y-1">
              {Object.entries(sourceRoots ?? {}).map(([label, abs]) => (
                <div key={label} className="truncate">
                  <strong className="text-[var(--haven-accent)]">{label}</strong> → {abs}
                </div>
              ))}
            </div>
          ) : (
            <div>
              <label className="block text-xs text-[var(--haven-muted)] mb-1.5">
                {t.destinationFolder}
              </label>
              <div className="flex gap-2">
                <input
                  autoFocus
                  value={destination}
                  onChange={(e) => {
                    setDestination(e.target.value);
                    setPreview(null);
                  }}
                  className="w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-sm text-[var(--haven-text)] focus:border-[var(--haven-accent)] focus:outline-none"
                />
                <button
                  type="button"
                  onClick={async () => {
                    const picked = await pickDirectory(t.destinationFolder);
                    if (picked) {
                      setDestination(picked);
                      setPreview(null);
                    }
                  }}
                  className="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] px-3 text-xs font-medium cursor-pointer"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  {t.browse}
                </button>
              </div>
            </div>
          )}

          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1.5">
              {t.conflictLabel}
            </label>
            <div className="grid grid-cols-3 gap-2">
              {(
                [
                  ["rename", t.conflictRename],
                  ["skip", t.conflictSkip],
                  ["overwrite", t.conflictOverwrite],
                ] as const
              ).map(([c, label]) => (
                <button
                  key={c}
                  type="button"
                  onClick={() => setConflict(c)}
                  className={`rounded-xl border px-3 py-2 text-xs font-medium cursor-pointer ${
                    conflict === c
                      ? c === "overwrite"
                        ? "border-rose-500/50 bg-rose-500/15 text-rose-400"
                        : "border-[var(--haven-accent-border)] bg-[var(--haven-accent-soft)] text-[var(--haven-accent)]"
                      : "border-[var(--haven-border)] bg-[var(--haven-bg)] text-[var(--haven-muted)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="flex items-center gap-3">
            <button
              type="button"
              onClick={handleDryRun}
              disabled={previewBusy}
              className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-1.5 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
            >
              <Eye className="h-3.5 w-3.5 text-[var(--haven-accent)]" />
              {t.dryRunBtn}
            </button>
            {preview && (
              <span className="text-[11px] text-[var(--haven-muted)]">
                <strong>{preview.total_files}</strong> {t.dryRunResultFiles} (
                {formatBytes(preview.total_bytes)}) ·{" "}
                <strong className={preview.conflicts_existing > 0 ? "text-amber-400" : ""}>
                  {preview.conflicts_existing}
                </strong>{" "}
                {t.dryRunResultConflicts}
              </span>
            )}
          </div>
        </div>

        <div className="flex items-center justify-end gap-3 border-t border-[var(--haven-border)] px-6 py-4 bg-[var(--haven-surface-elevated)]/40">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg px-4 py-2 text-xs text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
          >
            {t.cancel}
          </button>
          {conflict === "overwrite" ? (
            <HoldToConfirm
              label={t.holdOverwrite}
              holdingLabel={t.overwritingFiles}
              onConfirm={execute}
              reducedMotion={reducedMotion}
            />
          ) : (
            <MagneticButton
              onClick={execute}
              disabled={busy}
              reducedMotion={reducedMotion}
              className="rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-5 py-2 text-xs font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
            >
              {busy ? t.restoring : t.restoreNow}
            </MagneticButton>
          )}
        </div>
      </div>
    </dialog>
  );
}
