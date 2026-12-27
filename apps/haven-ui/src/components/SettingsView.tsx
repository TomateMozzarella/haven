import React, { useState } from "react";
import {
  Activity,
  Bell,
  Download,
  FileDown,
  Mail,
  RefreshCw,
  Sliders,
  Upload,
  Wand2,
} from "lucide-react";
import type { AppSettings, DaemonStatusInfo } from "../types";
import type { Dict, Lang } from "../lib/i18n";
import { formatBytes, formatUptime } from "../lib/format";
import {
  ButtonToProgress,
  type ProgressButtonState,
  TabPillGlide,
  ToggleSquash,
} from "./interactions";

type SettingsCategory = "general" | "notifications" | "backup" | "diagnostics";

export function SettingsView({
  settings,
  lang,
  t,
  daemonStatus,
  reducedMotion,
  updateBtnState,
  exportPassphrase,
  exportIncludeSecrets,
  onUpdateSetting,
  onOpenOnboarding,
  onCheckUpdates,
  onTestNotif,
  onExportPassphraseChange,
  onExportIncludeSecretsChange,
  onExportSettings,
  onImportSettings,
  onExportDiagnostics,
}: {
  settings: AppSettings;
  lang: Lang;
  t: Dict;
  daemonStatus: DaemonStatusInfo | null;
  reducedMotion: boolean;
  updateBtnState: ProgressButtonState;
  exportPassphrase: string;
  exportIncludeSecrets: boolean;
  onUpdateSetting: <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => Promise<void>;
  onOpenOnboarding: () => void;
  onCheckUpdates: () => Promise<void>;
  onTestNotif: (channel: "desktop" | "webhook" | "ntfy" | "smtp") => Promise<void>;
  onExportPassphraseChange: (val: string) => void;
  onExportIncludeSecretsChange: (val: boolean) => void;
  onExportSettings: () => Promise<void>;
  onImportSettings: (e: React.ChangeEvent<HTMLInputElement>) => Promise<void>;
  onExportDiagnostics: () => Promise<void>;
}) {
  const [category, setCategory] = useState<SettingsCategory>("general");

  const inputCls =
    "w-full rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-2 text-xs text-[var(--haven-text)] placeholder:text-[var(--haven-muted)] focus:border-[var(--haven-accent)] focus:outline-none";

  return (
    <div className="space-y-5">
      {/* Synvero-style Category Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-xs text-[var(--haven-muted)]">{t.settingsSubtitle}</p>
        <TabPillGlide
          layoutId="settings-category-tabs"
          size="sm"
          activeId={category}
          onChange={setCategory}
          reducedMotion={reducedMotion}
          items={[
            { id: "general", label: t.settingsTabGeneral, icon: <Sliders className="h-3.5 w-3.5" /> },
            {
              id: "notifications",
              label: t.settingsTabNotifications,
              icon: <Bell className="h-3.5 w-3.5" />,
            },
            {
              id: "backup",
              label: t.settingsTabBackupImport,
              icon: <Download className="h-3.5 w-3.5" />,
            },
            {
              id: "diagnostics",
              label: t.settingsTabDiagnostics,
              icon: <Activity className="h-3.5 w-3.5" />,
            },
          ]}
        />
      </div>

      {/* CATEGORY 1: GENERAL */}
      {category === "general" && (
        <div className="space-y-4">
          <section className="glass-card rounded-2xl p-5 space-y-4">
            <h2 className="text-sm font-semibold">{t.settingsDaemonTitle}</h2>

            <div className="flex flex-wrap items-center justify-between gap-3 py-1">
              <span className="text-sm font-medium">{t.languageLabel}</span>
              <TabPillGlide
                layoutId="settings-language-pill"
                size="sm"
                activeId={lang}
                onChange={(code) => void onUpdateSetting("language", code)}
                reducedMotion={reducedMotion}
                items={[
                  { id: "de", label: "Deutsch" },
                  { id: "en", label: "English" },
                ]}
              />
            </div>

            <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--haven-border)] pt-4">
              <span className="text-sm font-medium">{t.themeLabel}</span>
              <TabPillGlide
                layoutId="settings-theme-pill"
                size="sm"
                activeId={settings.theme}
                onChange={(mode) => void onUpdateSetting("theme", mode)}
                reducedMotion={reducedMotion}
                items={[
                  { id: "system", label: t.themeSystem },
                  { id: "light", label: t.themeLight },
                  { id: "dark", label: t.themeDark },
                ]}
              />
            </div>

            <div className="border-t border-[var(--haven-border)] pt-4 space-y-3.5">
              <ToggleSquash
                checked={settings.autostart_daemon}
                onChange={(v) => void onUpdateSetting("autostart_daemon", v)}
                label={t.autostartDaemon}
                description={t.autostartDaemonDesc}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.reduced_motion}
                onChange={(v) => void onUpdateSetting("reduced_motion", v)}
                label={t.reducedMotion}
                description={t.reducedMotionDesc}
                reducedMotion={reducedMotion}
              />
            </div>

            <div className="border-t border-[var(--haven-border)] pt-4">
              <button
                type="button"
                onClick={onOpenOnboarding}
                className="inline-flex items-center gap-2 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3.5 py-2 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
              >
                <Wand2 className="h-3.5 w-3.5 text-[var(--haven-accent)]" />
                {t.openSetupAssistant}
              </button>
            </div>
          </section>

          <section className="glass-card rounded-2xl p-5 space-y-4">
            <h2 className="text-sm font-semibold">{t.updatesSectionTitle}</h2>
            <ToggleSquash
              checked={settings.check_updates_automatically}
              onChange={(v) => void onUpdateSetting("check_updates_automatically", v)}
              label={t.autoCheckUpdates}
              description={t.autoCheckUpdatesDesc}
              reducedMotion={reducedMotion}
            />
            <div className="flex items-center justify-between border-t border-[var(--haven-border)] pt-4">
              <span className="text-xs text-[var(--haven-muted)]">
                {t.installedVersion}:{" "}
                <strong className="text-[var(--haven-text)]">
                  v{daemonStatus?.version ?? "0.3.1"}
                </strong>
              </span>
              <ButtonToProgress
                state={updateBtnState}
                idleLabel={t.checkUpdates}
                runningLabel={t.checkingGithub}
                doneLabel={t.checked}
                icon={<RefreshCw className="h-3.5 w-3.5" />}
                onClick={() => void onCheckUpdates()}
                reducedMotion={reducedMotion}
              />
            </div>
          </section>
        </div>
      )}

      {/* CATEGORY 2: NOTIFICATIONS */}
      {category === "notifications" && (
        <div className="space-y-4">
          <section className="glass-card rounded-2xl p-5 space-y-4">
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold">{t.settingsTabNotifications}</h2>
              <button
                type="button"
                onClick={() => void onTestNotif("desktop")}
                className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-1.5 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
              >
                {t.testDesktop}
              </button>
            </div>
            <ToggleSquash
              checked={settings.notify_on_update}
              onChange={(v) => void onUpdateSetting("notify_on_update", v)}
              label={t.notifyUpdate}
              description={t.notifyUpdateDesc}
              reducedMotion={reducedMotion}
            />
            <ToggleSquash
              checked={settings.notify_on_failure}
              onChange={(v) => void onUpdateSetting("notify_on_failure", v)}
              label={t.notifyFailure}
              reducedMotion={reducedMotion}
            />

            <div className="grid grid-cols-1 md:grid-cols-2 gap-4 border-t border-[var(--haven-border)] pt-4">
              <div>
                <div className="flex items-center justify-between mb-1.5">
                  <label className="text-xs text-[var(--haven-muted)]">{t.webhookLabel}</label>
                  <button
                    type="button"
                    onClick={() => void onTestNotif("webhook")}
                    className="text-[11px] font-medium text-[var(--haven-accent)] hover:underline cursor-pointer"
                  >
                    {t.sendTest}
                  </button>
                </div>
                <input
                  value={settings.webhook_url ?? ""}
                  onChange={(e) => void onUpdateSetting("webhook_url", e.target.value)}
                  placeholder="https://discord.com/api/webhooks/..."
                  className={inputCls}
                />
              </div>
              <div>
                <div className="flex items-center justify-between mb-1.5">
                  <label className="text-xs text-[var(--haven-muted)]">{t.ntfyTopicLabel}</label>
                  <button
                    type="button"
                    onClick={() => void onTestNotif("ntfy")}
                    className="text-[11px] font-medium text-[var(--haven-accent)] hover:underline cursor-pointer"
                  >
                    {t.sendTest}
                  </button>
                </div>
                <input
                  value={settings.ntfy_topic ?? ""}
                  onChange={(e) => void onUpdateSetting("ntfy_topic", e.target.value)}
                  placeholder="haven-alerts"
                  className={inputCls}
                />
              </div>
            </div>
          </section>

          <section className="glass-card rounded-2xl p-5 space-y-4">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <Mail className="h-4 w-4 text-[var(--haven-accent)]" />
                <h2 className="text-sm font-semibold">{t.smtpTitle}</h2>
              </div>
              <button
                type="button"
                onClick={() => void onTestNotif("smtp")}
                className="rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3 py-1.5 text-xs font-medium text-[var(--haven-accent)] hover:border-[var(--haven-accent-border)] cursor-pointer"
              >
                {t.sendTest}
              </button>
            </div>

            <ToggleSquash
              checked={settings.smtp?.enabled ?? false}
              onChange={(v) => void onUpdateSetting("smtp", { ...settings.smtp, enabled: v })}
              label={t.smtpEnable}
              reducedMotion={reducedMotion}
            />

            {settings.smtp?.enabled && (
              <div className="grid grid-cols-1 md:grid-cols-3 gap-3 pt-2 border-t border-[var(--haven-border)]">
                <input
                  value={settings.smtp.host}
                  onChange={(e) =>
                    void onUpdateSetting("smtp", { ...settings.smtp, host: e.target.value })
                  }
                  placeholder={t.smtpHost}
                  className={inputCls}
                />
                <input
                  type="number"
                  value={settings.smtp.port}
                  onChange={(e) =>
                    void onUpdateSetting("smtp", {
                      ...settings.smtp,
                      port: Number(e.target.value) || 587,
                    })
                  }
                  placeholder={t.smtpPort}
                  className={inputCls}
                />
                <div className="flex items-center px-1">
                  <ToggleSquash
                    checked={settings.smtp.starttls}
                    onChange={(v) =>
                      void onUpdateSetting("smtp", { ...settings.smtp, starttls: v })
                    }
                    label={t.smtpStarttls}
                    reducedMotion={reducedMotion}
                  />
                </div>
                <input
                  value={settings.smtp.username}
                  onChange={(e) =>
                    void onUpdateSetting("smtp", { ...settings.smtp, username: e.target.value })
                  }
                  placeholder={t.smtpUser}
                  className={inputCls}
                />
                <input
                  type="password"
                  value={settings.smtp.password ?? ""}
                  onChange={(e) =>
                    void onUpdateSetting("smtp", { ...settings.smtp, password: e.target.value })
                  }
                  placeholder={t.smtpPass}
                  className={inputCls}
                />
                <div className="hidden md:block" />
                <input
                  value={settings.smtp.from}
                  onChange={(e) =>
                    void onUpdateSetting("smtp", { ...settings.smtp, from: e.target.value })
                  }
                  placeholder={t.smtpFrom}
                  className={inputCls}
                />
                <input
                  value={settings.smtp.to}
                  onChange={(e) =>
                    void onUpdateSetting("smtp", { ...settings.smtp, to: e.target.value })
                  }
                  placeholder={t.smtpTo}
                  className={`${inputCls} md:col-span-2`}
                />
              </div>
            )}
          </section>
        </div>
      )}

      {/* CATEGORY 3: BACKUP & IMPORT */}
      {category === "backup" && (
        <section className="glass-card rounded-2xl p-5 space-y-4">
          <div>
            <h2 className="text-sm font-semibold">{t.exportImportTitle}</h2>
            <p className="text-xs text-[var(--haven-muted)] mt-1">{t.exportImportDesc}</p>
          </div>

          <div className="space-y-3">
            <input
              type="password"
              value={exportPassphrase}
              onChange={(e) => onExportPassphraseChange(e.target.value)}
              placeholder={t.exportPassPlaceholder}
              className={inputCls}
            />
            <ToggleSquash
              checked={exportIncludeSecrets}
              onChange={onExportIncludeSecretsChange}
              label={t.includeSecrets}
              reducedMotion={reducedMotion}
            />
          </div>

          <div className="flex flex-wrap gap-3 pt-2 border-t border-[var(--haven-border)]">
            <button
              type="button"
              onClick={() => void onExportSettings()}
              className="inline-flex items-center gap-2 rounded-lg bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] px-4 py-2 text-xs font-semibold text-[var(--haven-accent-ink)] transition cursor-pointer"
            >
              <Download className="h-3.5 w-3.5" />
              {t.exportSettings}
            </button>
            <label className="inline-flex items-center gap-2 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-4 py-2 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer">
              <Upload className="h-3.5 w-3.5" />
              {t.importSettings}
              <input
                type="file"
                accept=".json,.havenbak"
                onChange={(e) => void onImportSettings(e)}
                className="hidden"
              />
            </label>
          </div>
        </section>
      )}

      {/* CATEGORY 4: DIAGNOSTICS */}
      {category === "diagnostics" && (
        <section className="glass-card rounded-2xl p-5 space-y-4">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-semibold">{t.daemonStatusTitle}</h2>
              <p className="text-xs text-[var(--haven-muted)] mt-0.5">{t.diagnosticsDesc}</p>
            </div>
            <button
              type="button"
              onClick={() => void onExportDiagnostics()}
              className="inline-flex items-center gap-2 rounded-lg border border-[var(--haven-border)] bg-[var(--haven-bg)] px-3.5 py-2 text-xs font-medium hover:border-[var(--haven-accent-border)] cursor-pointer"
            >
              <FileDown className="h-3.5 w-3.5 text-[var(--haven-accent)]" />
              {t.exportDiagnostics}
            </button>
          </div>

          <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 pt-2 border-t border-[var(--haven-border)]">
            <div className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/50 p-3">
              <div className="text-[11px] text-[var(--haven-muted)]">{t.installedVersion}</div>
              <div className="mt-1 text-sm font-semibold">v{daemonStatus?.version ?? "0.3.1"}</div>
            </div>
            <div className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/50 p-3">
              <div className="text-[11px] text-[var(--haven-muted)]">{t.platform}</div>
              <div className="mt-1 text-sm font-semibold">{daemonStatus?.platform ?? "—"}</div>
            </div>
            <div className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/50 p-3">
              <div className="text-[11px] text-[var(--haven-muted)]">{t.daemonRam}</div>
              <div className="mt-1 text-sm font-semibold">
                {daemonStatus ? formatBytes(daemonStatus.memory_bytes) : "—"}
              </div>
            </div>
            <div className="rounded-xl border border-[var(--haven-border)] bg-[var(--haven-bg)]/50 p-3">
              <div className="text-[11px] text-[var(--haven-muted)]">{t.kpiDaemonUptime}</div>
              <div className="mt-1 text-sm font-semibold">
                {daemonStatus ? formatUptime(daemonStatus.uptime_seconds) : "—"}
              </div>
            </div>
          </div>
        </section>
      )}
    </div>
  );
}
