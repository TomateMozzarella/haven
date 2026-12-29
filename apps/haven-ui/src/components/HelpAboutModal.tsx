import React, { useEffect, useRef, useState } from "react";
import {
  BookOpen,
  ChevronDown,
  ExternalLink,
  GitBranch,
  History,
  Sparkles,
  X,
} from "lucide-react";
import type { DaemonStatusInfo } from "../types";
import type { Dict } from "../lib/i18n";
import { havenApi } from "../lib/ipc";

const REPO_URL = "https://github.com/TomateMozzarella/haven";

export function HelpAboutModal({
  open,
  daemonStatus,
  t,
  onClose,
}: {
  open: boolean;
  daemonStatus: DaemonStatusInfo | null;
  t: Dict;
  onClose: () => void;
  onExportDiagnostics?: () => Promise<void>;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [openGuideIdx, setOpenGuideIdx] = useState<number>(0);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open && !dlg.open) dlg.showModal();
    else if (!open && dlg.open) dlg.close();
  }, [open]);

  const isDe = t.close === "Schließen";

  const quickLinks = [
    {
      icon: <GitBranch className="h-4 w-4 text-sky-600 dark:text-sky-400" />,
      title: isDe ? "Projekt" : "Project",
      desc: isDe ? "Quellcode & Issues auf GitHub" : "Source code & issues on GitHub",
      url: REPO_URL,
    },
    {
      icon: <History className="h-4 w-4 text-sky-600 dark:text-sky-400" />,
      title: "Changelog",
      desc: isDe ? "Versionshistorie & Änderungen" : "Release history & changes",
      url: `${REPO_URL}/blob/main/CHANGELOG.md`,
    },
    {
      icon: <Sparkles className="h-4 w-4 text-sky-600 dark:text-sky-400" />,
      title: "Updates",
      desc: isDe ? "Aktuelle Windows- & Portable-Releases" : "Latest Windows & portable releases",
      url: `${REPO_URL}/releases`,
    },
    {
      icon: <BookOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />,
      title: isDe ? "Dokumentation" : "Documentation",
      desc: isDe ? "Architektur, Roadmap & Anleitungen" : "Architecture, roadmap & guides",
      url: `${REPO_URL}/tree/main/docs`,
    },
  ];

  const guides = isDe
    ? [
        {
          title: "Streaming-Deduplizierung & Verschlüsselung",
          body: "Haven zerlegt Dateien per Streaming-FastCDC in Blöcke, komprimiert adaptiv mit Zstd, bündelt Chunks in 16-MiB-Packfiles und verschlüsselt alles Ende-zu-Ende (Argon2id + AES-256-GCM oder XChaCha20-Poly1305) — auch bei Multi-GB-Dateien mit minimalem RAM.",
        },
        {
          title: "Backup-Modi, 3-2-1-Replikation & GFS-Aufbewahrung",
          body: "Wähle zwischen Incremental-Forever, Vollbackup, Inkrementell und Differentiell. Optional spiegelt Haven jeden Snapshot automatisch auf ein zweites Offsite-Ziel (3-2-1), bereinigt alte Stände per Auto-Prune und prüft Chunks gegen Bit-Rot.",
        },
        {
          title: "Hintergrund-Daemon & System-Tray",
          body: "Der schlanke Rust-Daemon läuft im Hintergrund und zeigt ein Icon im System-Tray. Ein Linksklick öffnet die Oberfläche; beim Schließen des Fensters wird der komplette WebView2-Speicher wieder freigegeben.",
        },
        {
          title: "Disaster Recovery & 1-Klick-Restore",
          body: "Auf einem neuen PC kannst du jedes bestehende Repository direkt importieren, Dateien im hierarchischen Ordnerbaum durchsuchen, frühere Dateiversionen vergleichen und mit einem Klick an den Originalort wiederherstellen.",
        },
      ]
    : [
        {
          title: "Streaming Deduplication & Encryption",
          body: "Haven splits files with streaming FastCDC, applies adaptive Zstd compression, bundles chunks into 16 MiB packfiles, and encrypts everything end-to-end (Argon2id + AES-256-GCM or XChaCha20-Poly1305) with bounded RAM even on multi-GB files.",
        },
        {
          title: "Backup Modes, 3-2-1 Replication & Retention",
          body: "Choose Incremental-Forever, Full, Incremental, or Differential chains. Optionally mirror every snapshot to a secondary offsite target (3-2-1), run automatic GFS pruning, and schedule sample bit-rot verification.",
        },
        {
          title: "Headless Background Daemon & System Tray",
          body: "The lightweight Rust daemon runs in the background with an embedded System Tray icon. Left-click opens the UI on demand; closing the window frees 100% of WebView2 memory while scheduled backups continue.",
        },
        {
          title: "Disaster Recovery & 1-Click Restore",
          body: "Attach any existing repository on a fresh PC to load all remote snapshots immediately, browse files in a folder tree, compare historical file versions, and restore directly to the original location.",
        },
      ];

  return (
    <dialog ref={dialogRef} aria-labelledby="about-title" onClose={onClose}>
      <div className="flex flex-col rounded-2xl border border-slate-200/90 dark:border-white/10 bg-white dark:bg-[#161e2b] shadow-2xl overflow-hidden w-[min(94vw,700px)] max-h-[86vh]">
        {/* Header */}
        <div className="shrink-0 flex items-center justify-between px-6 py-5 border-b border-slate-200/80 dark:border-white/8">
          <div className="flex items-center gap-3.5">
            <img src="/haven-logo.png" alt="Haven" className="h-10 w-10 object-contain" />
            <div>
              <h1 id="about-title" className="text-lg font-semibold tracking-tight text-slate-900 dark:text-slate-100">
                {t.helpAbout}
              </h1>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                Haven v{daemonStatus?.version ?? "0.4.0"} · Rust + Tauri 2 · GPL-3.0
              </p>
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

        {/* Scrollable Content */}
        <div className="thin-scroll flex-1 overflow-y-auto px-6 py-5 space-y-6">
          {/* QUICK LINKS */}
          <section className="space-y-2.5">
            <h2 className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
              {isDe ? "SCHNELLZUGRIFF" : "QUICK LINKS"}
            </h2>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              {quickLinks.map((item) => (
                <button
                  key={item.title}
                  type="button"
                  onClick={() => void havenApi.openExternal(item.url)}
                  className="group flex items-start justify-between gap-3 rounded-2xl border border-slate-200/90 dark:border-white/10 bg-slate-50/70 dark:bg-slate-900/50 p-4 text-left hover:border-sky-500/60 hover:bg-sky-50/50 dark:hover:bg-sky-950/25 transition-colors cursor-pointer"
                >
                  <div className="flex items-start gap-3 min-w-0">
                    <span className="mt-0.5 shrink-0">{item.icon}</span>
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                        {item.title}
                      </div>
                      <div className="text-xs text-slate-500 dark:text-slate-400 mt-0.5">
                        {item.desc}
                      </div>
                    </div>
                  </div>
                  <ExternalLink className="h-3.5 w-3.5 shrink-0 text-slate-400 group-hover:text-sky-600 dark:group-hover:text-sky-400 transition-colors" />
                </button>
              ))}
            </div>
          </section>

          {/* QUICK GUIDE */}
          <section className="space-y-2.5">
            <h2 className="text-[11px] font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
              {isDe ? "KURZANLEITUNG" : "QUICK GUIDE"}
            </h2>
            <div className="space-y-2">
              {guides.map((g, idx) => {
                const expanded = openGuideIdx === idx;
                return (
                  <div
                    key={g.title}
                    className="rounded-2xl border border-slate-200/90 dark:border-white/10 bg-slate-50/70 dark:bg-slate-900/50 overflow-hidden"
                  >
                    <button
                      type="button"
                      onClick={() => setOpenGuideIdx(expanded ? -1 : idx)}
                      className="flex w-full items-center justify-between gap-3 px-4 py-3.5 text-left text-sm font-semibold text-slate-900 dark:text-slate-100 hover:bg-slate-100/80 dark:hover:bg-white/5 transition-colors cursor-pointer"
                    >
                      <span>{g.title}</span>
                      <ChevronDown
                        className={`h-4 w-4 shrink-0 text-slate-400 transition-transform duration-200 ${
                          expanded ? "rotate-180" : ""
                        }`}
                      />
                    </button>
                    {expanded && (
                      <div className="border-t border-slate-200/80 dark:border-white/8 px-4 py-3 text-xs leading-relaxed text-slate-600 dark:text-slate-300">
                        {g.body}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </section>
        </div>

        {/* Footer */}
        <div className="shrink-0 flex items-center justify-between border-t border-slate-200/80 dark:border-white/8 px-6 py-4">
          <span className="text-xs text-slate-500 dark:text-slate-400">
            Copyright © 2026 TomateMozzarella
          </span>
          <button
            type="button"
            onClick={onClose}
            className="h-10 rounded-xl bg-sky-600 hover:bg-sky-500 px-5 text-sm font-medium text-white shadow-xs transition cursor-pointer"
          >
            {t.close}
          </button>
        </div>
      </div>
    </dialog>
  );
}
