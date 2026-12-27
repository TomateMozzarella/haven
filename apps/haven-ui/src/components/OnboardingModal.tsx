import React from "react";
import type { AppSettings } from "../types";
import type { Dict } from "../lib/i18n";
import { TabPillGlide, ToggleSquash } from "./interactions";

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
          <div className="flex items-center justify-between gap-3">
            <span className="text-sm font-medium">{t.languageLabel}</span>
            <TabPillGlide
              layoutId="onboarding-lang-pill"
              size="sm"
              activeId={settings.language === "en" ? "en" : "de"}
              onChange={(code) => void onChange({ ...settings, language: code })}
              reducedMotion={settings.reduced_motion}
              items={[
                { id: "de", label: "Deutsch" },
                { id: "en", label: "English" },
              ]}
            />
          </div>

          <div className="flex items-center justify-between gap-3">
            <span className="text-sm font-medium">{t.themeLabel}</span>
            <TabPillGlide
              layoutId="onboarding-theme-pill"
              size="sm"
              activeId={settings.theme}
              onChange={(mode) => void onChange({ ...settings, theme: mode })}
              reducedMotion={settings.reduced_motion}
              items={[
                { id: "system", label: t.themeSystem },
                { id: "light", label: t.themeLight },
                { id: "dark", label: t.themeDark },
              ]}
            />
          </div>

          <div className="space-y-3 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/70 p-3.5">
            <ToggleSquash
              checked={settings.autostart_daemon}
              onChange={(v) => void onChange({ ...settings, autostart_daemon: v })}
              label={t.autostartDaemon}
              description={t.autostartDaemonDesc}
              reducedMotion={settings.reduced_motion}
            />
            <div className="border-t border-[var(--haven-border)] pt-3">
              <ToggleSquash
                checked={settings.check_updates_automatically}
                onChange={(v) => void onChange({ ...settings, check_updates_automatically: v })}
                label={t.autoCheckUpdates}
                reducedMotion={settings.reduced_motion}
              />
            </div>
          </div>
        </div>

        <button
          type="button"
          onClick={() => void onComplete()}
          className="mt-6 w-full rounded-xl bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] py-2.5 text-sm font-semibold text-[var(--haven-accent-ink)] transition cursor-pointer"
        >
          {t.getStarted}
        </button>
      </div>
    </div>
  );
}
