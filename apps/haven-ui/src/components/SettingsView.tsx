import React, { useState } from "react";
import {
  Bell,
  Download,
  FileDown,
  FolderOpen,
  RefreshCw,
  Shield,
  Sliders,
  Upload,
  Wand2,
} from "lucide-react";
import type { AppSettings, DaemonStatusInfo, LogEntry } from "../types";
import type { Dict, Lang } from "../lib/i18n";
import { havenApi } from "../lib/ipc";
import { formatBytes, formatDateTime, formatUptime } from "../lib/format";
import {
  ButtonToProgress,
  type ProgressButtonState,
  TabPillGlide,
  ToggleSquash,
} from "./interactions";

type SettingsCategory = "general" | "notifications" | "backup" | "diagnostics";
type NotifChannelTab = "ntfy" | "gotify" | "webhook" | "smtp";

export function SettingsView({
  settings,
  lang,
  t,
  daemonStatus,
  logs,
  reducedMotion,
  checkBtnState,
  exportPassphrase,
  exportIncludeJobs,
  exportIncludeSettings,
  exportIncludeSecrets,
  onUpdateSetting,
  onChangeTheme,
  onOpenOnboarding,
  onCheckUpdates,
  onTestNotif,
  onRefreshLogs,
  onExportPassphraseChange,
  onExportIncludeJobsChange,
  onExportIncludeSettingsChange,
  onExportIncludeSecretsChange,
  onExportSettings,
  onImportSettings,
  onExportDiagnostics,
}: {
  settings: AppSettings;
  lang: Lang;
  t: Dict;
  daemonStatus: DaemonStatusInfo | null;
  logs: LogEntry[];
  reducedMotion: boolean;
  checkBtnState: ProgressButtonState;
  exportPassphrase: string;
  exportIncludeJobs: boolean;
  exportIncludeSettings: boolean;
  exportIncludeSecrets: boolean;
  onUpdateSetting: <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => Promise<void>;
  onChangeTheme: (mode: AppSettings["theme"], e?: React.MouseEvent<HTMLElement>) => void;
  onOpenOnboarding: () => void;
  onCheckUpdates: () => Promise<void>;
  onTestNotif: (channel: "desktop" | "webhook" | "ntfy" | "gotify" | "smtp") => Promise<void>;
  onRefreshLogs: () => Promise<void>;
  onExportPassphraseChange: (val: string) => void;
  onExportIncludeJobsChange: (val: boolean) => void;
  onExportIncludeSettingsChange: (val: boolean) => void;
  onExportIncludeSecretsChange: (val: boolean) => void;
  onExportSettings: () => Promise<void>;
  onImportSettings: (e: React.ChangeEvent<HTMLInputElement>) => Promise<void>;
  onExportDiagnostics: () => Promise<void>;
}) {
  const [category, setCategory] = useState<SettingsCategory>("general");
  const [notifTab, setNotifTab] = useState<NotifChannelTab>("ntfy");

  const isDe = lang === "de";

  const inputCls =
    "glass-surface h-10 w-full rounded-xl px-3.5 text-sm text-slate-900 dark:text-slate-100 placeholder:text-slate-500 dark:placeholder:text-slate-400 focus:border-sky-600 focus:outline-none focus:ring-2 focus:ring-sky-600/20 transition";

  const secondaryBtnCls =
    "glass-surface inline-flex h-10 shrink-0 items-center justify-center gap-2 rounded-xl px-4 text-sm font-medium text-slate-900 dark:text-slate-100 hover:border-sky-600/40 transition cursor-pointer";

  const primaryBtnCls =
    "inline-flex h-10 shrink-0 items-center justify-center gap-2 rounded-xl bg-sky-600 hover:bg-sky-500 px-4 text-sm font-medium text-white shadow-xs transition disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer";

  return (
    <div className="space-y-5">
      {/* Uniform Non-Jumping Header Row (min-h-10, text-2xl) */}
      <div className="flex min-h-10 flex-wrap items-center justify-between gap-3">
        <h1 className="text-2xl font-semibold tracking-tight text-slate-900 dark:text-slate-100">
          {t.navSettings}
        </h1>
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
              icon: <Shield className="h-4 w-4" />,
            },
          ]}
        />
      </div>

      {/* CATEGORY 1: GENERAL (Split into Appearance + Daemon & Autostart + Background Daemon + Updates) */}
      {category === "general" && (
        <div className="space-y-4">
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
            {/* Appearance Card */}
            <section className="glass-card rounded-2xl p-5 space-y-4">
              <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                {t.settingsAppearanceTitle}
              </h2>

              <div className="flex flex-wrap items-center justify-between gap-3">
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

              <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
                <span className="text-sm font-medium text-slate-900 dark:text-slate-100">
                  {t.themeLabel}
                </span>
                <TabPillGlide
                  layoutId="settings-theme-pill"
                  size="md"
                  activeId={settings.theme}
                  onChange={(mode, e) => onChangeTheme(mode, e)}
                  reducedMotion={reducedMotion}
                  items={[
                    { id: "system", label: t.themeSystem },
                    { id: "light", label: t.themeLight },
                    { id: "dark", label: t.themeDark },
                  ]}
                />
              </div>

              <div className="border-t border-[var(--haven-border)] pt-3.5">
                <ToggleSquash
                  checked={settings.reduced_motion}
                  onChange={(v) => void onUpdateSetting("reduced_motion", v)}
                  label={t.reducedMotion}
                  description={t.reducedMotionDesc}
                  reducedMotion={reducedMotion}
                />
              </div>
            </section>

            {/* Daemon & Autostart Card */}
            <section className="glass-card rounded-2xl p-5 flex flex-col justify-between space-y-4">
              <div className="space-y-4">
                <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                  {t.settingsDaemonAutostartTitle}
                </h2>
                <ToggleSquash
                  checked={settings.autostart_daemon}
                  onChange={(v) => void onUpdateSetting("autostart_daemon", v)}
                  label={t.autostartDaemon}
                  reducedMotion={reducedMotion}
                />
                <div className="glass-surface rounded-xl px-4 py-3 text-xs leading-relaxed text-slate-600 dark:text-slate-300">
                  {t.autostartDaemonDesc}
                </div>
              </div>
              <div className="pt-1">
                <button type="button" onClick={onOpenOnboarding} className={secondaryBtnCls}>
                  <Wand2 className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {t.openSetupAssistant}
                </button>
              </div>
            </section>
          </div>

          {/* Background Daemon Status Card */}
          <section className="glass-card rounded-2xl p-5 space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                {t.daemonStatusTitle}
              </h2>
              <span className="inline-flex items-center gap-1.5 rounded-full bg-emerald-600/12 px-3 py-1 text-xs font-medium text-emerald-600 dark:text-emerald-400">
                <span className="h-2 w-2 rounded-full bg-emerald-600 dark:bg-emerald-400" />
                {t.daemonRunning}
                {daemonStatus ? ` (${formatBytes(daemonStatus.memory_bytes)})` : ""}
              </span>
            </div>
            <p className="text-sm text-slate-600 dark:text-slate-300">
              {t.kpiDaemonUptime}:{" "}
              <strong className="text-slate-900 dark:text-slate-100">
                {daemonStatus ? formatUptime(daemonStatus.uptime_seconds) : "—"}
              </strong>{" "}
              · {t.platform}:{" "}
              <strong className="text-slate-900 dark:text-slate-100">
                {daemonStatus?.platform ?? "—"}
              </strong>
            </p>
          </section>

          {/* Updates Card */}
          <section className="glass-card rounded-2xl p-5 space-y-4">
            <div className="flex items-center justify-between gap-3">
              <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                {t.updatesSectionTitle}
              </h2>
              <ButtonToProgress
                state={checkBtnState}
                idleLabel={t.checkUpdates}
                runningLabel={t.checkingGithub}
                doneLabel={t.checked}
                icon={<RefreshCw className="h-4 w-4" />}
                onClick={() => void onCheckUpdates()}
                reducedMotion={reducedMotion}
              />
            </div>
            <ToggleSquash
              checked={settings.check_updates_automatically}
              onChange={(v) => void onUpdateSetting("check_updates_automatically", v)}
              label={t.autoCheckUpdates}
              description={t.autoCheckUpdatesDesc}
              reducedMotion={reducedMotion}
            />
            <div className="glass-surface rounded-xl px-4 py-2.5 text-sm text-slate-600 dark:text-slate-300">
              {t.installedVersion}:{" "}
              <strong className="text-slate-900 dark:text-slate-100">
                v{daemonStatus?.version ?? "0.3.3"}
              </strong>
            </div>
          </section>
        </div>
      )}

      {/* CATEGORY 2: NOTIFICATIONS (Synvero 2-column layout: Events left + Channels right incl. Gotify) */}
      {category === "notifications" && (
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-5 items-start">
          {/* Left Column: NOTIFY ME ON */}
          <section className="glass-card lg:col-span-5 rounded-2xl p-5 space-y-4">
            <div className="flex items-center justify-between gap-2">
              <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
                {t.notifyMeOn}
              </h2>
              <button
                type="button"
                onClick={() => void onTestNotif("desktop")}
                className={secondaryBtnCls}
              >
                {t.toastTest}
              </button>
            </div>

            <div className="pb-3 border-b border-[var(--haven-border)]">
              <ToggleSquash
                checked={settings.desktop_notifications ?? true}
                onChange={(v) => void onUpdateSetting("desktop_notifications", v)}
                label={t.desktopToastLabel}
                description={t.desktopToastDesc}
                reducedMotion={reducedMotion}
              />
            </div>

            <div className="space-y-3.5">
              <ToggleSquash
                checked={settings.notify_on_failure}
                onChange={(v) => void onUpdateSetting("notify_on_failure", v)}
                label={t.notifyFailure}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.notify_on_target_offline ?? true}
                onChange={(v) => void onUpdateSetting("notify_on_target_offline", v)}
                label={t.notifyTargetOffline}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.notify_on_verify_warning ?? true}
                onChange={(v) => void onUpdateSetting("notify_on_verify_warning", v)}
                label={t.notifyVerifyWarning}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.notify_on_success}
                onChange={(v) => void onUpdateSetting("notify_on_success", v)}
                label={t.notifyCompletedBackups}
                reducedMotion={reducedMotion}
              />
              <ToggleSquash
                checked={settings.notify_on_update}
                onChange={(v) => void onUpdateSetting("notify_on_update", v)}
                label={t.notifyUpdate}
                reducedMotion={reducedMotion}
              />
            </div>
          </section>

          {/* Right Column: External Channels (ntfy | Gotify | Webhook | Email) */}
          <section className="glass-card lg:col-span-7 rounded-2xl p-5 space-y-5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <TabPillGlide
                layoutId="notif-channel-tabs"
                size="md"
                activeId={notifTab}
                onChange={setNotifTab}
                reducedMotion={reducedMotion}
                items={[
                  { id: "ntfy", label: t.channelNtfy },
                  { id: "gotify", label: t.channelGotify },
                  { id: "webhook", label: t.channelWebhook },
                  { id: "smtp", label: t.channelEmail },
                ]}
              />
              <button
                type="button"
                onClick={() => void onTestNotif(notifTab)}
                className={primaryBtnCls}
              >
                {t.sendTest}
              </button>
            </div>

            {notifTab === "ntfy" && (
              <div className="space-y-4">
                <ToggleSquash
                  checked={settings.ntfy_enabled ?? false}
                  onChange={(v) => void onUpdateSetting("ntfy_enabled", v)}
                  label={t.channelNtfy}
                  reducedMotion={reducedMotion}
                />
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      {t.serverUrl}
                    </label>
                    <input
                      value={settings.ntfy_url ?? "https://ntfy.sh"}
                      onChange={(e) => void onUpdateSetting("ntfy_url", e.target.value)}
                      placeholder="https://ntfy.sh"
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      {t.ntfyTopicShort}
                    </label>
                    <input
                      value={settings.ntfy_topic ?? ""}
                      onChange={(e) => void onUpdateSetting("ntfy_topic", e.target.value)}
                      placeholder="haven-backup"
                      className={inputCls}
                    />
                  </div>
                </div>
              </div>
            )}

            {notifTab === "gotify" && (
              <div className="space-y-4">
                <ToggleSquash
                  checked={settings.gotify_enabled ?? false}
                  onChange={(v) => void onUpdateSetting("gotify_enabled", v)}
                  label={t.channelGotify}
                  reducedMotion={reducedMotion}
                />
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      {t.serverUrl}
                    </label>
                    <input
                      value={settings.gotify_url ?? ""}
                      onChange={(e) => void onUpdateSetting("gotify_url", e.target.value)}
                      placeholder="https://gotify.example.com"
                      className={inputCls}
                    />
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                      {t.gotifyToken}
                    </label>
                    <input
                      type="password"
                      value={settings.gotify_token ?? ""}
                      onChange={(e) => void onUpdateSetting("gotify_token", e.target.value)}
                      placeholder="Axxxxxxxxxxxxxx"
                      className={inputCls}
                    />
                  </div>
                </div>
              </div>
            )}

            {notifTab === "webhook" && (
              <div className="space-y-4">
                <ToggleSquash
                  checked={settings.webhook_enabled ?? false}
                  onChange={(v) => void onUpdateSetting("webhook_enabled", v)}
                  label={t.channelWebhook}
                  reducedMotion={reducedMotion}
                />
                <div>
                  <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 mb-1.5">
                    {t.webhookLabel}
                  </label>
                  <input
                    value={settings.webhook_url ?? ""}
                    onChange={(e) => void onUpdateSetting("webhook_url", e.target.value)}
                    placeholder="https://discord.com/api/webhooks/..."
                    className={inputCls}
                  />
                </div>
              </div>
            )}

            {notifTab === "smtp" && (
              <div className="space-y-4">
                <ToggleSquash
                  checked={settings.smtp?.enabled ?? false}
                  onChange={(v) => void onUpdateSetting("smtp", { ...settings.smtp, enabled: v })}
                  label={t.smtpEnable}
                  reducedMotion={reducedMotion}
                />
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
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
                  <div className="hidden sm:block" />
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
                    className={`${inputCls} sm:col-span-2`}
                  />
                </div>
              </div>
            )}
          </section>
        </div>
      )}

      {/* CATEGORY 3: BACKUP & IMPORT (Selective export scope!) */}
      {category === "backup" && (
        <section className="glass-card rounded-2xl p-5 space-y-5">
          <div>
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              {t.exportImportTitle}
            </h2>
            <p className="text-sm text-slate-500 dark:text-slate-400 mt-1">{t.exportImportDesc}</p>
          </div>

          <div className="glass-surface rounded-xl divide-y divide-[var(--haven-border)]">
            <div className="px-4 py-3">
              <ToggleSquash
                checked={exportIncludeJobs}
                onChange={onExportIncludeJobsChange}
                label={t.exportIncludeJobs}
                reducedMotion={reducedMotion}
              />
            </div>
            <div className="px-4 py-3">
              <ToggleSquash
                checked={exportIncludeSettings}
                onChange={onExportIncludeSettingsChange}
                label={t.exportIncludeSettings}
                reducedMotion={reducedMotion}
              />
            </div>
            <div className="px-4 py-3">
              <ToggleSquash
                checked={exportIncludeSecrets}
                onChange={onExportIncludeSecretsChange}
                label={t.includeSecrets}
                reducedMotion={reducedMotion}
              />
            </div>
          </div>

          <div>
            <input
              type="password"
              value={exportPassphrase}
              onChange={(e) => onExportPassphraseChange(e.target.value)}
              placeholder={t.exportPassPlaceholder}
              className={inputCls}
            />
          </div>

          <div className="flex flex-wrap gap-3 pt-2 border-t border-[var(--haven-border)]">
            <button
              type="button"
              disabled={!exportIncludeJobs && !exportIncludeSettings}
              onClick={() => void onExportSettings()}
              className={primaryBtnCls}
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

      {/* CATEGORY 4: DIAGNOSTICS (Runtime & Storage + Open Logs Folder + Live Daemon Logs like Synvero!) */}
      {category === "diagnostics" && (
        <div className="space-y-4">
          <section className="glass-card rounded-2xl p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0">
                <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                  {isDe ? "Laufzeit & Speicher" : "Runtime & Storage"}
                </h2>
                <p className="text-xs text-slate-600 dark:text-slate-300 mt-1">
                  {isDe ? "Modus" : "Mode"}:{" "}
                  <strong className="text-slate-900 dark:text-slate-100">
                    {daemonStatus?.mode || "Installed (AppData)"}
                  </strong>
                </p>
                {daemonStatus?.data_dir && (
                  <p className="truncate font-mono text-xs text-slate-500 dark:text-slate-400 mt-0.5">
                    {daemonStatus.data_dir}
                  </p>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => void havenApi.openFolder(daemonStatus?.logs_dir ?? "")}
                  className={secondaryBtnCls}
                >
                  <FolderOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {isDe ? "Log-Ordner öffnen" : "Open Logs Folder"}
                </button>
                <button
                  type="button"
                  onClick={() => void onExportDiagnostics()}
                  className={secondaryBtnCls}
                >
                  <FileDown className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {t.exportDiagnostics}
                </button>
              </div>
            </div>

            <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 pt-2 border-t border-[var(--haven-border)]">
              <div className="glass-surface rounded-xl p-3.5">
                <div className="text-xs text-slate-500 dark:text-slate-400">{t.installedVersion}</div>
                <div className="mt-1 text-sm font-semibold text-slate-900 dark:text-slate-100">
                  v{daemonStatus?.version ?? "0.3.4"}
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

          <section className="glass-card rounded-2xl p-5 space-y-3">
            <div className="flex items-center justify-between gap-3">
              <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                {t.recentDaemonLogs}
              </h2>
              <button
                type="button"
                onClick={() => void onRefreshLogs()}
                className={secondaryBtnCls}
              >
                <RefreshCw className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                {t.refresh}
              </button>
            </div>
            {logs.length === 0 ? (
              <p className="py-8 text-center text-sm text-slate-500 dark:text-slate-400">
                {t.emptyLogsTitle}
              </p>
            ) : (
              <div className="thin-scroll max-h-[340px] overflow-y-auto divide-y divide-[var(--haven-border)] font-mono text-xs">
                {logs.slice(0, 60).map((entry) => (
                  <div key={entry.id} className="flex items-start gap-3 py-2">
                    <span className="shrink-0 text-slate-500 dark:text-slate-400">
                      {formatDateTime(entry.timestamp)}
                    </span>
                    <span
                      className={`shrink-0 uppercase text-[10px] font-bold px-1.5 py-0.5 rounded ${
                        entry.level === "error"
                          ? "bg-rose-600/12 text-rose-600 dark:text-rose-400"
                          : entry.level === "warn"
                            ? "bg-amber-600/12 text-amber-600 dark:text-amber-400"
                            : "bg-sky-600/12 text-sky-600 dark:text-sky-400"
                      }`}
                    >
                      {entry.level}
                    </span>
                    <span className="text-slate-900 dark:text-slate-100 break-words">
                      {entry.message}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </section>
        </div>
      )}
    </div>
  );
}
