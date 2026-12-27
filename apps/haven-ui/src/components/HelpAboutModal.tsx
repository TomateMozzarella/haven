import React, { useEffect, useRef } from "react";
import { BookOpen, Bug, Download, ExternalLink, Github, ShieldCheck, X } from "lucide-react";
import type { DaemonStatusInfo } from "../types";
import { havenApi } from "../lib/ipc";
import { formatBytes, formatUptime } from "../lib/format";
import type { Dict } from "../lib/i18n";

const GITHUB_BASE = "https://github.com/TomateMozzarella/haven";

export function HelpAboutModal({
  open,
  daemonStatus,
  t,
  onClose,
  onExportDiagnostics,
}: {
  open: boolean;
  daemonStatus: DaemonStatusInfo | null;
  t: Dict;
  onClose: () => void;
  onExportDiagnostics: () => void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open && !dlg.open) dlg.showModal();
    else if (!open && dlg.open) dlg.close();
  }, [open]);

  return (
    <dialog ref={dialogRef} aria-labelledby="about-modal-title" onClose={onClose}>
      <div className="rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-surface)] shadow-2xl overflow-hidden">
        <div className="flex items-center justify-between border-b border-[var(--haven-border)] px-6 py-4">
          <h1 id="about-modal-title" className="text-base font-semibold">
            {t.helpAbout}
          </h1>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close"
            className="flex h-8 w-8 items-center justify-center rounded-xl text-slate-500 dark:text-slate-400 hover:bg-slate-200/80 dark:hover:bg-white/12 hover:text-slate-900 dark:hover:text-white transition-colors cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="p-6 space-y-5">
          <div className="flex items-center gap-4">
            <img
              src="/haven-logo.png"
              alt="Haven Logo"
              className="h-16 w-16 rounded-2xl border border-[var(--haven-border)] bg-[var(--haven-bg)] p-1.5"
            />
            <div>
              <h2 className="text-xl font-bold tracking-tight">Haven</h2>
              <p className="text-xs text-[var(--haven-muted)]">{t.aboutSubtitle}</p>
              <div className="mt-1.5 flex flex-wrap gap-2 text-[11px]">
                <span className="rounded-md bg-[var(--haven-accent-soft)] px-2 py-0.5 font-medium text-[var(--haven-accent)]">
                  UI v0.1.0
                </span>
                <span className="rounded-md bg-[var(--haven-surface-elevated)] px-2 py-0.5 font-medium text-[var(--haven-text)]">
                  Daemon v{daemonStatus?.version ?? "0.1.0"}
                </span>
                <span className="rounded-md bg-[var(--haven-surface-elevated)] px-2 py-0.5 text-[var(--haven-muted)]">
                  GPL-3.0-or-later
                </span>
              </div>
            </div>
          </div>

          <div className="grid grid-cols-3 gap-3 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)] p-3.5 text-xs">
            <div>
              <span className="text-[var(--haven-muted)] block">{t.platform}</span>
              <span className="font-medium">{daemonStatus?.platform ?? "Windows 11 / Linux"}</span>
            </div>
            <div>
              <span className="text-[var(--haven-muted)] block">{t.kpiDaemonUptime}</span>
              <span className="font-medium">
                {daemonStatus ? formatUptime(daemonStatus.uptime_seconds) : "—"}
              </span>
            </div>
            <div>
              <span className="text-[var(--haven-muted)] block">{t.daemonRam}</span>
              <span className="font-medium text-[var(--haven-accent)]">
                {daemonStatus ? formatBytes(daemonStatus.memory_bytes) : "—"}
              </span>
            </div>
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            {[
              { label: t.githubRepo, url: GITHUB_BASE, icon: <Github className="h-4 w-4" /> },
              { label: t.releasesUpdates, url: `${GITHUB_BASE}/releases`, icon: <Download className="h-4 w-4" /> },
              { label: t.issuesIdeas, url: `${GITHUB_BASE}/issues`, icon: <Bug className="h-4 w-4" /> },
              { label: t.documentation, url: `${GITHUB_BASE}/tree/main/docs`, icon: <BookOpen className="h-4 w-4" /> },
            ].map((link) => (
              <button
                key={link.url}
                type="button"
                onClick={() => havenApi.openExternal(link.url)}
                className="flex items-center justify-between rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3.5 py-2.5 text-xs font-medium hover:border-[var(--haven-accent-border)] transition-colors cursor-pointer"
              >
                <span className="inline-flex items-center gap-2">
                  <span className="text-[var(--haven-accent)]">{link.icon}</span>
                  {link.label}
                </span>
                <ExternalLink className="h-3.5 w-3.5 text-[var(--haven-muted)]" />
              </button>
            ))}
          </div>

          <div className="flex items-center justify-between pt-3 border-t border-[var(--haven-border)] text-xs text-[var(--haven-muted)]">
            <span className="inline-flex items-center gap-1.5">
              <ShieldCheck className="h-4 w-4 text-[var(--haven-accent)]" />
              Copyright © 2026 TomateMozzarella · GNU GPL v3.0
            </span>
            <button
              type="button"
              onClick={onExportDiagnostics}
              className="rounded-lg border border-[var(--haven-border)] px-3 py-1.5 text-xs font-medium text-[var(--haven-text)] hover:bg-white/5 cursor-pointer"
            >
              {t.exportDiagnostics}
            </button>
          </div>
        </div>
      </div>
    </dialog>
  );
}
