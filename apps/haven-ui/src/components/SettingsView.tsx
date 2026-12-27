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
    "glass-surface h-10 w-full rounded-xl px-3.5 text-sm text-slate-900 dark:text-slate-100 placeholder:text-slate-500 dark:placeholder:text-slate-400 focus:border-sky-600 focus:outline-none focus:ring-2 focus:ring-sky-600/20 transition";

  const secondaryBtnCls =
    "glass-surface inline-flex h-10 items-center justify-center gap-2 rounded-xl px-4 text-sm font-medium text-slate-900 dark:text-slate-100 hover:border-sky-600/40 transition cursor-pointer";

  return (
    <div className="space-y-5">
      {/* Category Bar (h-10 rounded-xl TabPillGlide) */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-slate-500 dark:text-slate-400">{t.settingsSubtitle}</p>
        <TabPillGlide
          layoutId="settings-category-tabs"
          size="md"
          activeId={category}
          onChange={setCategory}
          reducedMotion={reducedMotion}
          items={[
            { id: "general", label: t.settingsTabGeneral, icon: <Sliders className="h-4 w-4" /> },
            {
              id: "notifications",
              label: t.settingsTabNotifications,
              icon: <Bell className="h-4 w-4" />,
            },
            {
              id: "backup",
              label: t.settingsTabBackupImport,
              icon: <Download className="h-4 w-4" />,
            },
            {
              id: "diagnostics",
              label: t.settingsTabDiagnostics,
              icon: <Activity className="h-4 w-4" />,
            },
          ]}
        />
      </div>

      {/* CATEGORY 1: GENERAL */}
      {category === "general" && (
        <div className="space-y-4">
          <section className="glass-card rounded-2xl p-5 space-y-4">
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              {t.settingsDaemonTitle}
            </h2>

            <div className="flex flex-wrap items-center justify-between gap-3 py-1">
              <span className="text-sm font-medium text-slate-900 dark:text-slate-100">
                {t.languageLabel}
              </span>
              <TabPillGlide
                layoutId="settings-language-pill"
                size="md"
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
              <span className="text-sm font-medium text-slate-900 dark:text-slate-100">
                {t.themeLabel}
              </span>
              <TabPillGlide
                layoutId="settings-theme-pill"
                size="md"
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
              <button type="button" onClick={onOpenOnboarding} className={secondaryBtnCls}>
                <Wand2 className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                {t.openSetupAssistant}
              </button>
            </div>
          </section>

          <section className="glass-card rounded-2xl p-5 space-y-4">
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              {t.updatesSectionTitle}
            </h2>
            <ToggleSquash
              checked={settings.check_updates_automatically}
              onChange={(v) => void onUpdateSetting("check_updates_automatically", v)}
              label={t.autoCheckUpdates}
              description={t.autoCheckUpdatesDesc}
              reducedMotion={reducedMotion}
            />
            <div className="flex items-center justify-between border-t border-[var(--haven-border)] pt-4">
              <span className="text-sm text-slate-600 dark:text-slate-300">
                {t.installedVersion}:{" "}
                <strong className="text-slate-900 dark:text-slate-100">
                  v{daemonStatus?.version ?? "0.3.2"}
                </strong>
              </span>
              <ButtonToProgress
                state={updateBtnState}
                idleLabel={t.checkUpdates}
                runningLabel={t.checkingGithub}
                doneLabel={t.checked}
                icon={<RefreshCw className="h-4 w-4" />}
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
              <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                {t.settingsTabNotifications}
              </h2>
              <button
                type="button"
                onClick={() => void onTestNotif("desktop")}
                className={secondaryBtnCls}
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
                  <label className="text-xs font-medium text-slate-600 dark:text-slate-300">
                    {t.webhookLabel}
                  </label>
                  <button
                    type="button"
                    onClick={() => void onTestNotif("webhook")}
                    className="text-xs font-medium text-sky-600 dark:text-sky-400 hover:underline cursor-pointer"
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
                  <label className="text-xs font-medium text-slate-600 dark:text-slate-300">
                    {t.ntfyTopicLabel}
                  </label>
                  <button
                    type="button"
                    onClick={() => void onTestNotif("ntfy")}
                    className="text-xs font-medium text-sky-600 dark:text-sky-400 hover:underline cursor-pointer"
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
                <Mail className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                  {t.smtpTitle}
                </h2>
              </div>
              <button
                type="button"
                onClick={() => void onTestNotif("smtp")}
                className={secondaryBtnCls}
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
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              {t.exportImportTitle}
            </h2>
            <p className="text-sm text-slate-500 dark:text-slate-400 mt-1">{t.exportImportDesc}</p>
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
              className="inline-flex h-10 items-center gap-2 rounded-xl bg-sky-600 hover:bg-sky-500 px-4 text-sm font-medium text-white shadow-xs transition cursor-pointer"
            >
              <Download className="h-4 w-4" />
              {t.exportSettings}
            </button>
            <label className={secondaryBtnCls}>
              <Upload className="h-4 w-4" />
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
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                {t.daemonStatusTitle}
              </h2>
              <p className="text-sm text-slate-500 dark:text-slate-400 mt-0.5">
                {t.diagnosticsDesc}
              </p>
            </div>
            <button
              type="button"
              onClick={() => void onExportDiagnostics()}
              className={secondaryBtnCls}
            >
              <FileDown className="h-4 w-4 text-sky-600 dark:text-sky-400" />
              {t.exportDiagnostics}
            </button>
          </div>

          <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 pt-2 border-t border-[var(--haven-border)]">
            <div className="glass-surface rounded-xl p-3.5">
              <div className="text-xs text-slate-500 dark:text-slate-400">{t.installedVersion}</div>
              <div className="mt-1 text-sm font-semibold text-slate-900 dark:text-slate-100">
                v{daemonStatus?.version ?? "0.3.2"}
              </div>
            </div>
            <div className="glass-surface rounded-xl p-3.5">
              <div className="text-xs text-slate-500 dark:text-slate-400">{t.platform}</div>
              <div className="mt-1 text-sm font-semibold text-slate-900 dark:text-slate-100">
                {daemonStatus?.platform ?? "—"}
              </div>
            </div>
            <div className="glass-surface rounded-xl p-3.5">
              <div className="text-xs text-slate-500 dark:text-slate-400">{t.daemonRam}</div>
              <div className="mt-1 text-sm font-semibold text-slate-900 dark:text-slate-100">
                {daemonStatus ? formatBytes(daemonStatus.memory_bytes) : "—"}
              </div>
            </div>
            <div className="glass-surface rounded-xl p-3.5">
              <div className="text-xs text-slate-500 dark:text-slate-400">{t.kpiDaemonUptime}</div>
              <div className="mt-1 text-sm font-semibold text-slate-900 dark:text-slate-100">
                {daemonStatus ? formatUptime(daemonStatus.uptime_seconds) : "—"}
              </div>
            </div>
          </div>
        </section>
      )}
    </div>
  );
}
