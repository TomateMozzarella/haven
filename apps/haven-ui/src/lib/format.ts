export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / Math.pow(1024, idx);
  return `${val >= 100 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

export function formatSpeed(bps: number): string {
  if (!bps || bps <= 0) return "—";
  return `${formatBytes(bps)}/s`;
}

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  const secs = Math.floor(ms / 1000);
  if (secs < 60) return `${secs} s`;
  const mins = Math.floor(secs / 60);
  const rem = secs % 60;
  if (mins < 60) return `${mins}m ${rem}s`;
  const hrs = Math.floor(mins / 60);
  return `${hrs}h ${mins % 60}m`;
}

export function formatUptime(secs: number): string {
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins} Min`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs} Std ${mins % 60}m`;
  const days = Math.floor(hrs / 24);
  return `${days}d ${hrs % 24}h`;
}

export function formatDateTime(iso?: string | null, lang: "de" | "en" = "de"): string {
  if (!iso) return lang === "en" ? "Never" : "Noch nie";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(lang === "en" ? "en-US" : "de-DE", {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function targetLabel(kind: string, lang: "de" | "en" = "de"): string {
  switch (kind) {
    case "local":
      return lang === "en" ? "Local / USB" : "Lokal / USB";
    case "smb":
      return "SMB / NAS";
    case "sftp":
      return "SFTP / SSH";
    case "s3":
      return "S3 Cloud";
    case "web_dav":
      return "WebDAV";
    case "rclone":
      return "Rclone (70+ Clouds)";
    case "azure_blob":
      return "Azure Blob";
    default:
      return kind;
  }
}

export function backupModeLabel(mode?: string): string {
  switch (mode) {
    case "full":
      return "Full";
    case "incremental":
      return "Incremental";
    case "differential":
      return "Differential";
    case "cdp":
      return "CDP (Real-Time)";
    default:
      return "Incremental-Forever";
  }
}
