import React, { useEffect, useRef, useState } from "react";
import { RotateCcw, X } from "lucide-react";
import type { ConflictStrategy } from "../types";
import type { Dict } from "../lib/i18n";
import { HoldToConfirm, MagneticButton } from "./interactions";

export function RestoreModal({
  open,
  snapshotId,
  selectedPaths,
  t,
  onClose,
  onRestore,
  reducedMotion,
}: {
  open: boolean;
  snapshotId: string;
  selectedPaths: string[];
  t: Dict;
  onClose: () => void;
  onRestore: (destination: string, conflict: ConflictStrategy) => Promise<void>;
  reducedMotion: boolean;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [destination, setDestination] = useState("C:\\Users\\Restored\\Haven");
  const [conflict, setConflict] = useState<ConflictStrategy>("rename");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open && !dlg.open) dlg.showModal();
    else if (!open && dlg.open) dlg.close();
  }, [open]);

  const execute = async () => {
    if (!destination.trim()) return;
    setBusy(true);
    try {
      await onRestore(destination.trim(), conflict);
      onClose();
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog ref={dialogRef} aria-labelledby="restore-modal-title" onClose={onClose}>
      <div className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden">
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
            aria-label="Close"
            className="rounded-lg p-1.5 text-[var(--haven-muted)] hover:bg-white/5 cursor-pointer"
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

          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1.5">{t.destinationFolder}</label>
            <input
              autoFocus
              value={destination}
              onChange={(e) => setDestination(e.target.value)}
              className="w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-sm text-[var(--haven-text)] focus:border-[var(--haven-accent)] focus:outline-none"
            />
          </div>

          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1.5">{t.conflictLabel}</label>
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
