import React from "react";
import type { AppSettings } from "../types";
import type { Dict } from "../lib/i18n";
import { MagneticButton, ToggleSquash } from "./interactions";

export function OnboardingModal({
  settings,
  t,
  onChange,
  onComplete,
}: {
  settings: AppSettings;
  t: Dict;
  onChange: (next: AppSettings) => Promise<void>;
  onComplete: () => Promise<void>;
}) {
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/60 p-4 backdrop-blur-sm">
      <div className="glass-card w-full max-w-md rounded-2xl p-6 shadow-2xl">
        <div className="flex flex-col items-center text-center">
          <img
            src="/haven-logo.png"
            alt="Haven"
            className="mb-3 h-16 w-16 object-contain"
          />
          <h1 className="text-xl font-semibold tracking-tight">{t.onboardingTitle}</h1>
          <p className="mt-1 text-xs text-[var(--haven-muted)]">{t.onboardingSubtitle}</p>
        </div>

        <div className="mt-6 space-y-4">
          <div className="flex items-center justify-between">
            <span className="text-sm font-medium">{t.languageLabel}</span>
            <div className="flex gap-1.5">
              {(
                [
                  ["de", "Deutsch"],
                  ["en", "English"],
                ] as const
              ).map(([code, label]) => (
                <button
                  key={code}
                  type="button"
                  onClick={() => void onChange({ ...settings, language: code })}
                  className={`rounded-lg px-3 py-1.5 text-xs font-medium transition cursor-pointer ${
                    settings.language === code
                      ? "bg-[var(--haven-accent)] text-[var(--haven-accent-ink)]"
                      : "bg-[var(--haven-surface-elevated)] text-[var(--haven-muted)] hover:text-[var(--haven-text)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="flex items-center justify-between">
            <span className="text-sm font-medium">{t.themeLabel}</span>
            <div className="flex gap-1.5">
              {(
                [
                  ["system", t.themeSystem],
                  ["light", t.themeLight],
                  ["dark", t.themeDark],
                ] as const
              ).map(([mode, label]) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() => void onChange({ ...settings, theme: mode })}
                  className={`rounded-lg px-3 py-1.5 text-xs font-medium transition cursor-pointer ${
                    settings.theme === mode
                      ? "bg-[var(--haven-accent)] text-[var(--haven-accent-ink)]"
                      : "bg-[var(--haven-surface-elevated)] text-[var(--haven-muted)] hover:text-[var(--haven-text)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="space-y-3 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/70 p-3.5">
            <ToggleSquash
              checked={settings.autostart_daemon}
              onChange={(v) => void onChange({ ...settings, autostart_daemon: v })}
              label={t.autostartDaemon}
              description={t.autostartDaemonDesc}
              reducedMotion={settings.reduced_motion}
            />
            <ToggleSquash
              checked={settings.check_updates_automatically}
              onChange={(v) => void onChange({ ...settings, check_updates_automatically: v })}
              label={t.autoCheckUpdates}
              reducedMotion={settings.reduced_motion}
            />
          </div>
        </div>

        <MagneticButton
          onClick={() => void onComplete()}
          reducedMotion={settings.reduced_motion}
          className="mt-6 w-full rounded-xl bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] py-2.5 text-sm font-semibold text-[var(--haven-accent-ink)] cursor-pointer"
        >
          {t.getStarted}
        </MagneticButton>
      </div>
    </div>
  );
}
