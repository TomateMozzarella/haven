import React, { useEffect, useRef } from "react";
import { Eye, Play, X } from "lucide-react";
import type { DryRunBackupReport } from "../types";
import { formatBytes } from "../lib/format";
import type { Dict } from "../lib/i18n";
import { MagneticButton } from "./interactions";

export function DryRunModal({
  open,
  jobName,
  report,
  t,
  reducedMotion,
  onClose,
  onStartNow,
}: {
  open: boolean;
  jobName: string;
  report: DryRunBackupReport | null;
  t: Dict;
  reducedMotion: boolean;
  onClose: () => void;
  onStartNow: () => void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open && !dlg.open) dlg.showModal();
    else if (!open && dlg.open) dlg.close();
  }, [open]);

  return (
    <dialog ref={dialogRef} aria-labelledby="dry-run-title" onClose={onClose}>
      <div className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden w-[min(92vw,540px)]">
        <div className="flex items-center justify-between border-b border-[var(--haven-border)] px-6 py-4">
          <div className="flex items-center gap-2">
            <Eye className="h-4 w-4 text-[var(--haven-accent)]" />
            <div>
              <h1 id="dry-run-title" className="text-base font-semibold">
                {t.dryRunBackupTitle}
              </h1>
              <p className="text-[11px] text-[var(--haven-muted)]">{jobName}</p>
            </div>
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
          {report ? (
            <>
              <div className="grid grid-cols-2 sm:grid-cols-3 gap-3 text-xs">
                {[
                  [t.dryRunTotalFiles, report.total_files.toLocaleString()],
                  [t.dryRunToUpload, report.files_to_upload.toLocaleString()],
                  [t.dryRunSkipped, report.files_skipped_cached.toLocaleString()],
                  [t.dryRunExcluded, report.excluded_count.toLocaleString()],
                  [t.dryRunEstRead, formatBytes(report.estimated_read_bytes)],
                  [t.original, formatBytes(report.total_bytes)],
                ].map(([label, val]) => (
                  <div
                    key={label}
                    className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/60 p-3"
                  >
                    <div className="text-[11px] text-[var(--haven-muted)]">{label}</div>
                    <div className="mt-1 text-sm font-bold">{val}</div>
                  </div>
                ))}
              </div>
              {report.sample_files.length > 0 && (
                <div className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/50 p-3 max-h-36 overflow-y-auto thin-scroll font-mono text-[11px] space-y-1 text-[var(--haven-muted)]">
                  {report.sample_files.map((f) => (
                    <div key={f} className="truncate">
                      {f}
                    </div>
                  ))}
                </div>
              )}
              {report.excluded_sample && report.excluded_sample.length > 0 && (
                <div className="space-y-1.5">
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                    {t.dryRunExcluded} ({report.excluded_sample.length})
                  </div>
                  <div className="rounded-xl border border-amber-500/25 bg-amber-500/5 p-3 max-h-32 overflow-y-auto thin-scroll font-mono text-[11px] space-y-1">
                    {report.excluded_sample.map((ex, i) => (
                      <div key={`${ex.path}-${i}`} className="flex items-center justify-between gap-2">
                        <span className="truncate text-slate-700 dark:text-slate-300">{ex.path}</span>
                        <span className="shrink-0 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-700 dark:text-amber-300">
                          {ex.reason}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </>
          ) : (
            <div className="haven-skeleton h-32 rounded-xl" />
          )}
        </div>

        <div className="flex items-center justify-end gap-3 border-t border-[var(--haven-border)] px-6 py-4 bg-[var(--haven-surface-elevated)]/40">
          <button type="button" onClick={onClose} className="rounded-lg px-4 py-2 text-xs text-[var(--haven-muted)] cursor-pointer">
            {t.close}
          </button>
          <MagneticButton
            onClick={() => {
              onClose();
              onStartNow();
            }}
            reducedMotion={reducedMotion}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-4 py-2 text-xs font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
          >
            <Play className="h-3.5 w-3.5" />
            {t.dryRunStartNow}
          </MagneticButton>
        </div>
      </div>
    </dialog>
  );
}
