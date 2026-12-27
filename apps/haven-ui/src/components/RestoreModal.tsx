import React, { useEffect, useRef, useState } from "react";
import { RotateCcw, X } from "lucide-react";
import type { ConflictStrategy } from "../types";
import { HoldToConfirm, MagneticButton } from "./interactions";

export function RestoreModal({
  open,
  snapshotId,
  selectedPaths,
  onClose,
  onRestore,
  reducedMotion,
}: {
  open: boolean;
  snapshotId: string;
  selectedPaths: string[];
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
            <RotateCcw className="h-4 w-4 text-emerald-400" />
            <h1 id="restore-modal-title" className="text-base font-semibold">
              Dateien wiederherstellen
            </h1>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Schließen"
            className="rounded-lg p-1.5 text-[var(--haven-muted)] hover:bg-white/5 cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="p-6 space-y-4">
          <p className="text-xs text-[var(--haven-muted)]">
            Snapshot <code className="text-emerald-300">{snapshotId.slice(0, 12)}</code> ·{" "}
            {selectedPaths.length === 0
              ? "Vollständiger Snapshot wird wiederhergestellt."
              : `${selectedPaths.length} ausgewählte Datei(en) werden wiederhergestellt.`}
          </p>

          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1.5">Zielordner</label>
            <input
              autoFocus
              value={destination}
              onChange={(e) => setDestination(e.target.value)}
              className="w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-sm text-[var(--haven-text)] focus:border-emerald-500/60 focus:outline-none"
            />
          </div>

          <div>
            <label className="block text-xs text-[var(--haven-muted)] mb-1.5">Bei vorhandenen Dateien</label>
            <div className="grid grid-cols-3 gap-2">
              {(
                [
                  ["rename", "Umbenennen (Sicher)"],
                  ["skip", "Überspringen"],
                  ["overwrite", "Überschreiben"],
                ] as const
              ).map(([c, label]) => (
                <button
                  key={c}
                  type="button"
                  onClick={() => setConflict(c)}
                  className={`rounded-xl border px-3 py-2 text-xs font-medium cursor-pointer ${
                    conflict === c
                      ? c === "overwrite"
                        ? "border-rose-500/50 bg-rose-500/15 text-rose-300"
                        : "border-emerald-500/50 bg-emerald-500/15 text-emerald-300"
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
            Abbrechen
          </button>
          {conflict === "overwrite" ? (
            <HoldToConfirm
              label="Gedrückt halten zum Überschreiben"
              holdingLabel="Überschreibt bestehende Dateien…"
              onConfirm={execute}
              reducedMotion={reducedMotion}
            />
          ) : (
            <MagneticButton
              onClick={execute}
              disabled={busy}
              reducedMotion={reducedMotion}
              className="rounded-lg bg-emerald-500 hover:bg-emerald-400 px-5 py-2 text-xs font-semibold text-slate-950 cursor-pointer"
            >
              {busy ? "Stellt wieder her…" : "Jetzt wiederherstellen"}
            </MagneticButton>
          )}
        </div>
      </div>
    </dialog>
  );
}
