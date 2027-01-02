import { useEffect, useMemo, useState } from "react";
import {
  CheckCircle2,
  Copy,
  Disc,
  FolderOpen,
  HardDrive,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Usb,
} from "lucide-react";
import type {
  DiskCloneReport,
  DiskImageReport,
  DiskInventory,
  RescueMediaReport,
} from "../types";
import { havenApi } from "../lib/ipc";
import { formatBytes, formatDuration } from "../lib/format";
import { pickDirectory } from "../lib/picker";
import type { Lang } from "../lib/i18n";
import { HoldToConfirm, TabPillGlide, ToggleSquash } from "./interactions";

type DisksSubTab = "imaging" | "restore" | "cloning" | "rescue";

export function DisksView({
  lang,
  reducedMotion,
  onToast,
}: {
  lang: Lang;
  reducedMotion: boolean;
  onToast: (level: "success" | "error" | "info", msg: string) => void;
}) {
  const isDe = lang === "de";
  const [subTab, setSubTab] = useState<DisksSubTab>("imaging");
  const [inventory, setInventory] = useState<DiskInventory | null>(null);
  const [loading, setLoading] = useState(true);

  // Bare-metal Disk Image state
  const [imgSource, setImgSource] = useState("");
  const [imgDest, setImgDest] = useState("");
  const [imgPassphrase, setImgPassphrase] = useState("");
  const [imgSkipZero, setImgSkipZero] = useState(true);
  const [imgUseVss, setImgUseVss] = useState(true);
  const [imgBusy, setImgBusy] = useState(false);
  const [imgReport, setImgReport] = useState<DiskImageReport | null>(null);

  // Restore Image state (H39)
  const [rstRepoDir, setRstRepoDir] = useState("");
  const [rstImageId, setRstImageId] = useState("");
  const [rstTarget, setRstTarget] = useState("");
  const [rstPassphrase, setRstPassphrase] = useState("");
  const [rstConfirmSerial, setRstConfirmSerial] = useState("");
  const [rstBusy, setRstBusy] = useState(false);
  const [rstReport, setRstReport] = useState<DiskCloneReport | null>(null);

  // Disk Cloning state
  const [cloneSource, setCloneSource] = useState("");
  const [cloneTarget, setCloneTarget] = useState("");
  const [cloneConfirmSerial, setCloneConfirmSerial] = useState("");
  const [cloneVerify, setCloneVerify] = useState(true);
  const [cloneBusy, setCloneBusy] = useState(false);
  const [cloneReport, setCloneReport] = useState<DiskCloneReport | null>(null);

  // Rescue Media state
  const [rescueOutput, setRescueOutput] = useState("");
  const [rescueMode, setRescueMode] = useState<"usb_kit" | "winpe_script" | "linux_iso">("usb_kit");
  const [rescueIncludeJobs, setRescueIncludeJobs] = useState(true);
  const [rescueBusy, setRescueBusy] = useState(false);
  const [rescueReport, setRescueReport] = useState<RescueMediaReport | null>(null);

  const loadDisks = async () => {
    setLoading(true);
    try {
      const inv = await havenApi.listDisks();
      setInventory(inv);
      if (!imgSource && inv.disks.length > 0) {
        const firstPart = inv.disks[0].partitions.find((p) => p.mount_point) ?? inv.disks[0].partitions[0];
        setImgSource(firstPart?.id ?? inv.disks[0].id);
      }
      if (!cloneSource && inv.disks.length > 0) {
        setCloneSource(inv.disks[0].id);
      }
      if (!cloneTarget && inv.disks.length > 1) {
        const nonSystem = inv.disks.find((d) => !d.is_system_disk);
        if (nonSystem) setCloneTarget(nonSystem.id);
      }
    } catch (e) {
      onToast("error", String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void loadDisks();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const selectedCloneTargetDisk = useMemo(
    () => inventory?.disks.find((d) => d.id === cloneTarget) ?? null,
    [inventory, cloneTarget]
  );

  const selectedRestoreTargetDisk = useMemo(
    () =>
      inventory?.disks.find(
        (d) =>
          d.id.toLowerCase() === rstTarget.trim().toLowerCase() ||
          d.partitions.some((p) => p.id.toLowerCase() === rstTarget.trim().toLowerCase())
      ) ?? null,
    [inventory, rstTarget]
  );

  const canRestoreImage =
    rstRepoDir.trim().length > 0 &&
    rstImageId.trim().length > 0 &&
    rstTarget.trim().length > 0 &&
    !selectedRestoreTargetDisk?.is_system_disk &&
    (!selectedRestoreTargetDisk ||
      rstConfirmSerial.trim().toLowerCase() === selectedRestoreTargetDisk.serial.trim().toLowerCase() ||
      rstConfirmSerial.trim().toLowerCase() === selectedRestoreTargetDisk.id.trim().toLowerCase());

  const canClone =
    cloneSource.trim().length > 0 &&
    cloneTarget.trim().length > 0 &&
    cloneSource !== cloneTarget &&
    !selectedCloneTargetDisk?.is_system_disk &&
    (!selectedCloneTargetDisk ||
      cloneConfirmSerial.trim().toLowerCase() === selectedCloneTargetDisk.serial.trim().toLowerCase() ||
      cloneConfirmSerial.trim().toLowerCase() === selectedCloneTargetDisk.id.trim().toLowerCase());

  const handleRestoreImage = async () => {
    if (!canRestoreImage) return;
    setRstBusy(true);
    setRstReport(null);
    try {
      const rep = await havenApi.restoreDiskImage({
        repository_dir: rstRepoDir.trim(),
        image_id: rstImageId.trim(),
        target_device: rstTarget.trim(),
        passphrase: rstPassphrase,
        confirm_target_serial: rstConfirmSerial.trim(),
      });
      setRstReport(rep);
      onToast(
        "success",
        isDe
          ? `Image erfolgreich wiederhergestellt (${formatBytes(rep.bytes_copied)}, BLAKE3 geprüft).`
          : `Image restored (${formatBytes(rep.bytes_copied)}, BLAKE3 read-back verified).`
      );
    } catch (e) {
      onToast("error", String(e));
    } finally {
      setRstBusy(false);
    }
  };

  const handleCreateImage = async () => {
    if (!imgSource.trim() || !imgDest.trim()) {
      onToast(
        "error",
        isDe
          ? "Bitte Quell-Laufwerk/-Partition und Zielordner angeben."
          : "Please select a source disk/partition and destination folder."
      );
      return;
    }
    setImgBusy(true);
    setImgReport(null);
    try {
      const rep = await havenApi.createDiskImage({
        source_device: imgSource.trim(),
        destination_dir: imgDest.trim(),
        passphrase: imgPassphrase,
        compression_level: 3,
        skip_zero_blocks: imgSkipZero,
        use_vss: imgUseVss,
      });
      setImgReport(rep);
      onToast(
        "success",
        isDe
          ? `Bare-Metal-Image ${rep.image_id} erfolgreich erstellt (${formatBytes(rep.stored_bytes)} gespeichert).`
          : `Bare-metal image ${rep.image_id} created (${formatBytes(rep.stored_bytes)} stored).`
      );
    } catch (e) {
      onToast("error", String(e));
    } finally {
      setImgBusy(false);
    }
  };

  const handleCloneDisk = async () => {
    if (!canClone) return;
    setCloneBusy(true);
    setCloneReport(null);
    try {
      const rep = await havenApi.cloneDisk({
        source_device: cloneSource.trim(),
        target_device: cloneTarget.trim(),
        confirm_target_serial: cloneConfirmSerial.trim(),
        verify_after_clone: cloneVerify,
        skip_zero_blocks: true,
      });
      setCloneReport(rep);
      onToast(
        "success",
        isDe
          ? rep.verified
            ? `Laufwerk geklont (${formatBytes(rep.bytes_copied)}, BLAKE3 verifiziert).`
            : `Laufwerk geklont (${formatBytes(rep.bytes_copied)}, nicht verifiziert).`
          : rep.verified
            ? `Disk cloned (${formatBytes(rep.bytes_copied)}, BLAKE3 verified).`
            : `Disk cloned (${formatBytes(rep.bytes_copied)}, unverified).`
      );
    } catch (e) {
      onToast("error", String(e));
    } finally {
      setCloneBusy(false);
    }
  };

  const handleBuildRescue = async () => {
    if (!rescueOutput.trim()) {
      onToast(
        "error",
        isDe ? "Bitte einen Zielordner oder USB-Pfad wählen." : "Please choose an output folder or USB path."
      );
      return;
    }
    setRescueBusy(true);
    setRescueReport(null);
    try {
      const rep = await havenApi.buildRescueMedia({
        output_dir: rescueOutput.trim(),
        mode: rescueMode,
        include_current_config: rescueIncludeJobs,
      });
      setRescueReport(rep);
      onToast(
        rep.cli_embedded === false ? "info" : "success",
        isDe
          ? `Rettungs-Paket erstellt: ${rep.output_path}`
          : `Rescue package created: ${rep.output_path}`
      );
    } catch (e) {
      onToast("error", String(e));
    } finally {
      setRescueBusy(false);
    }
  };

  const inputCls =
    "h-10 w-full rounded-xl border border-slate-200/90 bg-white/85 px-3 text-sm text-slate-900 outline-none transition focus:border-sky-500 focus:ring-2 focus:ring-sky-500/20 dark:border-white/10 dark:bg-slate-900/70 dark:text-slate-100";

  return (
    <div className="space-y-5">
      {/* Unified Header (min-h-10 prevents vertical jump across tabs) */}
      <div className="flex min-h-10 flex-wrap items-center justify-between gap-3">
        <h1 className="text-2xl font-semibold tracking-tight">
          {isDe ? "Laufwerke & Rettung" : "Disks & Rescue"}
        </h1>
        <div className="flex flex-wrap items-center gap-2.5">
          <TabPillGlide
            layoutId="disks-sub-tab"
            size="md"
            activeId={subTab}
            onChange={(id) => setSubTab(id as DisksSubTab)}
            reducedMotion={reducedMotion}
            items={[
              { id: "imaging", label: isDe ? "Image-Backup" : "Disk Imaging" },
              { id: "restore", label: isDe ? "Image wiederherstellen" : "Restore Image" },
              { id: "cloning", label: isDe ? "Klonen" : "Disk Cloning" },
              { id: "rescue", label: isDe ? "Rettungs-USB" : "Rescue Media" },
            ]}
          />
          <button
            type="button"
            onClick={() => void loadDisks()}
            disabled={loading}
            className="glass-surface inline-flex h-10 items-center gap-2 rounded-xl px-3.5 text-sm font-medium text-slate-700 hover:border-sky-500/40 dark:text-slate-200 transition cursor-pointer disabled:opacity-50"
          >
            <RefreshCw className={`h-4 w-4 text-sky-600 dark:text-sky-400 ${loading ? "animate-spin" : ""}`} />
            {isDe ? "Aktualisieren" : "Refresh"}
          </button>
        </div>
      </div>

      {/* Elevation Info Banner */}
      {inventory && (
        <div
          className={`flex flex-wrap items-center justify-between gap-3 rounded-2xl border px-4 py-3 text-xs ${
            inventory.is_elevated
              ? "border-emerald-200/80 bg-emerald-50/75 text-emerald-900 dark:border-emerald-500/25 dark:bg-emerald-500/10 dark:text-emerald-200"
              : "border-amber-200/80 bg-amber-50/80 text-amber-900 dark:border-amber-500/25 dark:bg-amber-500/10 dark:text-amber-200"
          }`}
        >
          <span className="inline-flex items-center gap-2 font-medium">
            {inventory.is_elevated ? (
              <ShieldCheck className="h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
            ) : (
              <ShieldAlert className="h-4 w-4 shrink-0 text-amber-600 dark:text-amber-400" />
            )}
            {inventory.is_elevated
              ? isDe
                ? "Erhöhte Rechte aktiv — direkter Raw-Disk-Zugriff, VSS-Imaging & Klonen bereit."
                : "Elevated privileges active — raw disk imaging, VSS capture & disk cloning ready."
              : isDe
                ? "Standardbenutzer — Laufwerksübersicht & Rescue-USB funktionieren direkt; für Raw-Disk-Zugriff & Klonen bitte als Administrator/root starten."
                : "Standard user — disk inventory & rescue media work directly; run as Administrator/root for raw disk imaging & cloning."}
          </span>
          <span className="rounded-lg bg-black/5 px-2 py-0.5 font-mono text-[11px] dark:bg-white/10">
            {inventory.disks.length} {isDe ? "Datenträger" : "Disks"} · {inventory.platform}
          </span>
        </div>
      )}

      {/* SUB-TAB 1: BARE-METAL DISK & PARTITION IMAGING */}
      {subTab === "imaging" && (
        <div className="space-y-3">
          <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500 dark:text-slate-400">
            {isDe ? "Erkannte Laufwerke & Partitionen" : "Detected Disks & Partitions"}
          </h2>
          <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-12">
            {/* Left: Physical Disks & Partitions Explorer */}
            <div className="space-y-3 lg:col-span-7">
            {!inventory || inventory.disks.length === 0 ? (
              <div className="glass-card rounded-2xl p-6 text-center text-sm text-slate-500 dark:text-slate-400">
                {loading
                  ? isDe
                    ? "Laufwerke werden abgefragt…"
                    : "Scanning physical disks…"
                  : isDe
                    ? "Keine physischen Laufwerke erkannt."
                    : "No physical disks detected."}
              </div>
            ) : (
              inventory.disks.map((disk) => (
                <div key={disk.id} className="glass-card rounded-2xl p-4 space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-sky-500/12 text-sky-600 dark:text-sky-400">
                        {disk.is_removable ? <Usb className="h-4 w-4" /> : <HardDrive className="h-4 w-4" />}
                      </div>
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="truncate text-sm font-semibold text-slate-900 dark:text-slate-100">
                            {disk.model}
                          </span>
                          {disk.is_system_disk && (
                            <span className="rounded-md bg-sky-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-sky-700 dark:text-sky-300">
                              OS
                            </span>
                          )}
                        </div>
                        <div className="truncate text-[11px] text-slate-500 dark:text-slate-400 font-mono">
                          {disk.id} · {disk.bus_type} · {disk.partition_style} · {formatBytes(disk.size_bytes)}
                        </div>
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => setImgSource(disk.id)}
                      className={`h-8 rounded-lg px-2.5 text-xs font-medium transition cursor-pointer ${
                        imgSource === disk.id
                          ? "bg-sky-600 text-white"
                          : "glass-surface text-slate-700 hover:border-sky-500/40 dark:text-slate-200"
                      }`}
                    >
                      {imgSource === disk.id
                        ? isDe
                          ? "Ausgewählt"
                          : "Selected"
                        : isDe
                          ? "Ganze Platte wählen"
                          : "Select Disk"}
                    </button>
                  </div>

                  {/* Partition list */}
                  {disk.partitions.length > 0 && (
                    <div className="space-y-1.5 border-t border-slate-200/70 pt-2.5 dark:border-white/[0.07]">
                      {disk.partitions.map((p) => {
                        const usedPct =
                          p.used_bytes != null && p.size_bytes > 0
                            ? Math.min(100, Math.round((p.used_bytes / p.size_bytes) * 100))
                            : null;
                        const active = imgSource === p.id;
                        return (
                          <div
                            key={p.id}
                            className={`flex items-center justify-between gap-3 rounded-xl border px-3 py-2 text-xs transition ${
                              active
                                ? "border-sky-500/60 bg-sky-50/70 dark:bg-sky-500/10"
                                : "border-slate-200/60 bg-white/50 dark:border-white/[0.06] dark:bg-white/[0.02]"
                            }`}
                          >
                            <div className="min-w-0 flex-1 space-y-1">
                              <div className="flex items-center gap-2">
                                <span className="font-semibold text-slate-800 dark:text-slate-100">
                                  {p.mount_point ?? p.id}
                                </span>
                                {p.label && (
                                  <span className="truncate text-slate-500 dark:text-slate-400">
                                    ({p.label})
                                  </span>
                                )}
                                <span className="rounded bg-slate-200/70 px-1.5 py-0.5 text-[10px] font-medium text-slate-600 dark:bg-white/10 dark:text-slate-300">
                                  {p.filesystem}
                                </span>
                                {p.is_boot && (
                                  <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-amber-700 dark:text-amber-300">
                                    Boot
                                  </span>
                                )}
                              </div>
                              {usedPct !== null && (
                                <div className="flex items-center gap-2">
                                  <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-slate-200/80 dark:bg-white/10">
                                    <div
                                      className="h-full rounded-full bg-sky-600 dark:bg-sky-400"
                                      style={{ width: `${usedPct}%` }}
                                    />
                                  </div>
                                  <span className="text-[10px] text-slate-500 dark:text-slate-400">
                                    {formatBytes(p.used_bytes ?? 0)} / {formatBytes(p.size_bytes)}
                                  </span>
                                </div>
                              )}
                            </div>
                            <button
                              type="button"
                              onClick={() => setImgSource(p.id)}
                              className={`h-7 shrink-0 rounded-lg px-2.5 text-[11px] font-medium transition cursor-pointer ${
                                active
                                  ? "bg-sky-600 text-white"
                                  : "glass-surface text-slate-700 hover:border-sky-500/40 dark:text-slate-200"
                              }`}
                            >
                              {isDe ? "Image" : "Image"}
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              ))
            )}
          </div>

          {/* Right: Bare-Metal Image Creator */}
          <div className="space-y-4 lg:col-span-5">
            <div className="glass-card rounded-2xl p-5 space-y-4">
              <div className="flex items-center gap-2.5">
                <Disc className="h-5 w-5 text-sky-600 dark:text-sky-400" />
                <div>
                  <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                    {isDe ? "Bare-Metal-Image erstellen" : "Create Bare-Metal Image"}
                  </h2>
                  <p className="text-xs text-slate-500 dark:text-slate-400">
                    {isDe
                      ? "Deduplizierte, komprimierte & verschlüsselte 4-MiB-Blöcke inkl. Sparse-Skip."
                      : "Deduplicated, compressed & encrypted 4 MiB blocks with sparse zero-skip."}
                  </p>
                </div>
              </div>

              <div className="space-y-3">
                <div>
                  <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                    {isDe ? "Quell-Gerät / Partition" : "Source Device / Partition"}
                  </label>
                  <input
                    value={imgSource}
                    onChange={(e) => setImgSource(e.target.value)}
                    placeholder={isDe ? "z. B. \\\\.\\C: oder /dev/nvme0n1p2" : "e.g. \\\\.\\C: or /dev/nvme0n1p2"}
                    className={inputCls}
                  />
                </div>

                <div>
                  <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                    {isDe ? "Ziel-Repository-Ordner" : "Destination Repository Folder"}
                  </label>
                  <div className="flex gap-2">
                    <input
                      value={imgDest}
                      onChange={(e) => setImgDest(e.target.value)}
                      placeholder={isDe ? "z. B. D:\\Haven-Images" : "e.g. D:\\Haven-Images"}
                      className={inputCls}
                    />
                    <button
                      type="button"
                      onClick={async () => {
                        const p = await pickDirectory(isDe ? "Zielordner wählen" : "Choose destination folder");
                        if (p) setImgDest(p);
                      }}
                      className="glass-surface inline-flex h-10 shrink-0 items-center gap-1.5 rounded-xl px-3 text-xs font-medium hover:border-sky-500/40 transition cursor-pointer"
                    >
                      <FolderOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                    </button>
                  </div>
                </div>

                <div>
                  <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                    {isDe ? "Verschlüsselungs-Passphrase (optional)" : "Encryption Passphrase (optional)"}
                  </label>
                  <input
                    type="password"
                    value={imgPassphrase}
                    onChange={(e) => setImgPassphrase(e.target.value)}
                    placeholder={isDe ? "AES-256-GCM + Argon2id" : "AES-256-GCM + Argon2id"}
                    className={inputCls}
                  />
                </div>

                <div className="space-y-2.5 border-t border-slate-200/70 pt-3 dark:border-white/[0.07]">
                  <div className="flex items-center justify-between gap-3">
                    <span className="text-xs text-slate-700 dark:text-slate-200">
                      {isDe ? "Leere Null-Blöcke überspringen (Sparse)" : "Skip all-zero blocks (Sparse)"}
                    </span>
                    <ToggleSquash
                      checked={imgSkipZero}
                      onChange={setImgSkipZero}
                      reducedMotion={reducedMotion}
                    />
                  </div>
                  <div className="flex items-center justify-between gap-3">
                    <span className="text-xs text-slate-700 dark:text-slate-200">
                      {isDe ? "Windows VSS Shadow Copy nutzen (Live-OS)" : "Use Windows VSS Shadow Copy (Live OS)"}
                    </span>
                    <ToggleSquash
                      checked={imgUseVss}
                      onChange={setImgUseVss}
                      reducedMotion={reducedMotion}
                    />
                  </div>
                </div>

                <button
                  type="button"
                  disabled={imgBusy}
                  onClick={() => void handleCreateImage()}
                  className="inline-flex h-10 w-full items-center justify-center gap-2 rounded-xl bg-sky-600 px-4 text-sm font-semibold text-white transition hover:bg-sky-500 disabled:opacity-50 cursor-pointer"
                >
                  <Disc className={`h-4 w-4 ${imgBusy ? "animate-spin" : ""}`} />
                  {imgBusy
                    ? isDe
                      ? "Image wird erstellt…"
                      : "Creating image…"
                    : isDe
                      ? "Bare-Metal-Image starten"
                      : "Start Bare-Metal Image"}
                </button>
              </div>

              {imgReport && (
                <div className="rounded-xl border border-emerald-200/80 bg-emerald-50/75 p-3.5 text-xs text-emerald-900 dark:border-emerald-500/25 dark:bg-emerald-500/10 dark:text-emerald-200 space-y-1">
                  <div className="flex items-center gap-1.5 font-semibold">
                    <CheckCircle2 className="h-4 w-4 text-emerald-600 dark:text-emerald-400" />
                    {imgReport.image_id}
                  </div>
                  <div>
                    {isDe ? "Gesamt" : "Total"}: {formatBytes(imgReport.total_bytes)} ·{" "}
                    {isDe ? "Gespeichert" : "Stored"}: {formatBytes(imgReport.stored_bytes)} ·{" "}
                    {isDe ? "Dauer" : "Duration"}: {formatDuration(imgReport.duration_ms)}
                  </div>
                  <div className="font-mono text-[11px] opacity-80 truncate">
                    BLAKE3: {imgReport.blake3_digest}
                  </div>
                </div>
              )}
            </div>
          </div>
          </div>
        </div>
      )}

      {/* SUB-TAB 2: RESTORE BARE-METAL IMAGE (H39) */}
      {subTab === "restore" && (
        <div className="glass-card rounded-2xl p-6 space-y-5">
          <div className="flex items-center gap-3">
            <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-sky-500/12 text-sky-600 dark:text-sky-400">
              <Disc className="h-5 w-5" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-slate-900 dark:text-slate-100">
                {isDe ? "Bare-Metal-Image wiederherstellen" : "Restore Bare-Metal Image"}
              </h2>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                {isDe
                  ? "Prüft alle Extents & Hashes vor dem ersten Schreibzugriff und führt danach eine BLAKE3-Rückleseprüfung durch."
                  : "Pre-verifies all extents & hashes before modifying the target, then runs a full BLAKE3 read-back check."}
              </p>
            </div>
          </div>

          <div className="space-y-4">
            <div>
              <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                {isDe ? "Image-Repository-Ordner" : "Image Repository Folder"}
              </label>
              <div className="flex gap-2">
                <input
                  value={rstRepoDir}
                  onChange={(e) => setRstRepoDir(e.target.value)}
                  placeholder={isDe ? "z. B. D:\\Haven-Images" : "e.g. D:\\Haven-Images"}
                  className={inputCls}
                />
                <button
                  type="button"
                  onClick={async () => {
                    const p = await pickDirectory(isDe ? "Repository-Ordner wählen" : "Choose repository folder");
                    if (p) setRstRepoDir(p);
                  }}
                  className="glass-surface inline-flex h-10 shrink-0 items-center gap-1.5 rounded-xl px-3 text-xs font-medium hover:border-sky-500/40 transition cursor-pointer"
                >
                  <FolderOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {isDe ? "Durchsuchen" : "Browse"}
                </button>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div>
                <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  {isDe ? "Image-ID (aus images/*.manifest.json)" : "Image ID (from images/*.manifest.json)"}
                </label>
                <input
                  value={rstImageId}
                  onChange={(e) => setRstImageId(e.target.value)}
                  placeholder="img-a1b2c3d4e5f6"
                  className={`${inputCls} font-mono text-xs`}
                />
              </div>
              <div>
                <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  {isDe ? "Passphrase (leer wenn unverschlüsselt)" : "Passphrase (empty if unencrypted)"}
                </label>
                <input
                  type="password"
                  value={rstPassphrase}
                  onChange={(e) => setRstPassphrase(e.target.value)}
                  placeholder="AES-256-GCM + Argon2id"
                  className={inputCls}
                />
              </div>
            </div>

            <div>
              <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                {isDe ? "Ziel-Datei oder physisches Laufwerk" : "Target File or Physical Disk"}
              </label>
              <input
                value={rstTarget}
                onChange={(e) => {
                  setRstTarget(e.target.value);
                  setRstConfirmSerial("");
                }}
                placeholder={isDe ? "z. B. D:\\restored.img oder \\\\.\\PhysicalDrive1" : "e.g. /tmp/restored.img or /dev/sdb"}
                className={inputCls}
              />
            </div>

            {selectedRestoreTargetDisk && (
              <div className="rounded-xl border border-rose-200/80 bg-rose-50/75 p-4 space-y-2.5 dark:border-rose-500/30 dark:bg-rose-950/30">
                <p className="text-xs font-medium text-rose-900 dark:text-rose-200">
                  {selectedRestoreTargetDisk.is_system_disk
                    ? isDe
                      ? `Systemlaufwerk ${selectedRestoreTargetDisk.id} ist als Wiederherstellungsziel gesperrt.`
                      : `System disk ${selectedRestoreTargetDisk.id} is locked from being a restore target.`
                    : isDe
                      ? `Sicherheitsbestätigung: Gib die Seriennummer "${selectedRestoreTargetDisk.serial}" ein, um ${selectedRestoreTargetDisk.model} zu überschreiben.`
                      : `Safety lock: Enter serial "${selectedRestoreTargetDisk.serial}" to unlock overwriting ${selectedRestoreTargetDisk.model}.`}
                </p>
                {!selectedRestoreTargetDisk.is_system_disk && (
                  <input
                    value={rstConfirmSerial}
                    onChange={(e) => setRstConfirmSerial(e.target.value)}
                    placeholder={selectedRestoreTargetDisk.serial}
                    className={inputCls}
                  />
                )}
              </div>
            )}

            <div className="flex items-center justify-end">
              {!canRestoreImage || rstBusy ? (
                <button
                  type="button"
                  disabled
                  className="inline-flex h-10 items-center gap-2 rounded-xl bg-rose-600/50 px-4 text-sm font-semibold text-white opacity-50 cursor-not-allowed"
                >
                  {rstBusy
                    ? isDe
                      ? "Wiederherstellung läuft…"
                      : "Restoring…"
                    : isDe
                      ? "Gedrückt halten zum Wiederherstellen"
                      : "Hold to Restore Image"}
                </button>
              ) : (
                <HoldToConfirm
                  label={isDe ? "Gedrückt halten zum Wiederherstellen" : "Hold to Restore Image"}
                  holdingLabel={isDe ? "Weiter halten…" : "Keep holding…"}
                  reducedMotion={reducedMotion}
                  onConfirm={() => void handleRestoreImage()}
                />
              )}
            </div>

            {rstReport && (
              <div className="rounded-xl border border-emerald-200/80 bg-emerald-50/75 p-3.5 text-xs text-emerald-900 dark:border-emerald-500/25 dark:bg-emerald-500/10 dark:text-emerald-200 space-y-1">
                <div className="flex items-center gap-1.5 font-semibold">
                  <CheckCircle2 className="h-4 w-4 text-emerald-600 dark:text-emerald-400" />
                  {isDe ? "Wiederherstellung abgeschlossen" : "Restore completed"} ({formatBytes(rstReport.bytes_copied)} ·{" "}
                  {formatDuration(rstReport.duration_ms)})
                </div>
                <div className="font-mono text-[11px] opacity-80 truncate">
                  BLAKE3 ({rstReport.verified ? "VERIFIED" : "UNVERIFIED"}): {rstReport.blake3_hash}
                </div>
              </div>
            )}
          </div>
        </div>
      )}

      {/* SUB-TAB 3: SAFE DISK CLONING */}
      {subTab === "cloning" && (
        <div className="glass-card rounded-2xl p-6 space-y-5">
          <div className="flex items-center gap-3">
            <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-sky-500/12 text-sky-600 dark:text-sky-400">
              <Copy className="h-5 w-5" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-slate-900 dark:text-slate-100">
                {isDe ? "Sicheres Laufwerk-Klonen (1:1)" : "Safe Direct Disk Cloning (1:1)"}
              </h2>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                {isDe
                  ? "Systemlaufwerk ist als Ziel gesperrt. Erfordert Seriennummer-Bestätigung & Hold-to-Confirm."
                  : "Running OS disk is locked from being a target. Requires serial confirmation & Hold-to-Confirm."}
              </p>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                {isDe ? "Quell-Laufwerk" : "Source Disk"}
              </label>
              <select
                value={cloneSource}
                onChange={(e) => setCloneSource(e.target.value)}
                className={inputCls}
              >
                <option value="">{isDe ? "— Quelle wählen —" : "— Select Source —"}</option>
                {inventory?.disks.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.model} ({formatBytes(d.size_bytes)}) — {d.id}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                {isDe ? "Ziel-Laufwerk (wird überschrieben!)" : "Target Disk (WILL BE OVERWRITTEN!)"}
              </label>
              <select
                value={cloneTarget}
                onChange={(e) => {
                  setCloneTarget(e.target.value);
                  setCloneConfirmSerial("");
                }}
                className={inputCls}
              >
                <option value="">{isDe ? "— Ziel wählen —" : "— Select Target —"}</option>
                {inventory?.disks.map((d) => (
                  <option key={d.id} value={d.id} disabled={d.is_system_disk || d.id === cloneSource}>
                    {d.model} ({formatBytes(d.size_bytes)}) {d.is_system_disk ? "[OS LOCKED]" : `— S/N: ${d.serial}`}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {selectedCloneTargetDisk && (
            <div className="rounded-xl border border-rose-200/80 bg-rose-50/75 p-4 space-y-2.5 dark:border-rose-500/30 dark:bg-rose-950/30">
              <p className="text-xs font-medium text-rose-900 dark:text-rose-200">
                {isDe
                  ? `Sicherheitsbestätigung: Gib die Seriennummer "${selectedCloneTargetDisk.serial}" ein, um das Überschreiben von ${selectedCloneTargetDisk.model} freizuschalten.`
                  : `Safety lock: Enter serial "${selectedCloneTargetDisk.serial}" to unlock overwriting ${selectedCloneTargetDisk.model}.`}
              </p>
              <input
                value={cloneConfirmSerial}
                onChange={(e) => setCloneConfirmSerial(e.target.value)}
                placeholder={selectedCloneTargetDisk.serial}
                className={inputCls}
              />
            </div>
          )}

          <div className="flex items-center justify-between border-t border-slate-200/70 pt-3 dark:border-white/[0.07]">
            <span className="text-xs text-slate-700 dark:text-slate-200">
              {isDe
                ? "Nach dem Klonen bitgenaue BLAKE3-Prüfung durchführen"
                : "Verify bit-exact BLAKE3 checksum after cloning"}
            </span>
            <ToggleSquash
              checked={cloneVerify}
              onChange={setCloneVerify}
              reducedMotion={reducedMotion}
            />
          </div>

          <div className="flex items-center justify-end">
            {!canClone || cloneBusy ? (
              <button
                type="button"
                disabled
                className="inline-flex h-10 items-center gap-2 rounded-xl bg-rose-600/50 px-4 text-sm font-semibold text-white opacity-50 cursor-not-allowed"
              >
                {cloneBusy
                  ? isDe
                    ? "Klonen läuft…"
                    : "Cloning…"
                  : isDe
                    ? "Gedrückt halten zum Klonen"
                    : "Hold to Clone Disk"}
              </button>
            ) : (
              <HoldToConfirm
                label={isDe ? "Gedrückt halten zum Klonen" : "Hold to Clone Disk"}
                holdingLabel={isDe ? "Weiter halten…" : "Keep holding…"}
                reducedMotion={reducedMotion}
                onConfirm={() => void handleCloneDisk()}
              />
            )}
          </div>

          {cloneReport && (
            <div className="rounded-xl border border-emerald-200/80 bg-emerald-50/75 p-3.5 text-xs text-emerald-900 dark:border-emerald-500/25 dark:bg-emerald-500/10 dark:text-emerald-200 space-y-1">
              <div className="flex items-center gap-1.5 font-semibold">
                <CheckCircle2 className="h-4 w-4 text-emerald-600 dark:text-emerald-400" />
                {isDe ? "Klonen abgeschlossen" : "Clone completed"} ({formatBytes(cloneReport.bytes_copied)} ·{" "}
                {formatDuration(cloneReport.duration_ms)})
              </div>
              <div className="font-mono text-[11px] opacity-80 truncate">
                BLAKE3 ({cloneReport.verified ? "VERIFIED" : "UNVERIFIED"}): {cloneReport.blake3_hash}
              </div>
            </div>
          )}
        </div>
      )}

      {/* SUB-TAB 4: OFFLINE RESCUE MEDIA BUILDER */}
      {subTab === "rescue" && (
        <div className="glass-card rounded-2xl p-6 space-y-5">
          <div className="flex items-center gap-3">
            <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-sky-500/12 text-sky-600 dark:text-sky-400">
              <Usb className="h-5 w-5" />
            </div>
            <div>
              <h2 className="text-base font-semibold text-slate-900 dark:text-slate-100">
                {isDe ? "Offline-Rettungs-Paket & WinPE-Builder" : "Offline Rescue Package & WinPE Builder"}
              </h2>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                {isDe
                  ? "Erstellt ein Dateipaket mit haven-CLI, WinPE-ADK-Skript & Linux-Skripten. Nur WinPE (Windows ADK) baut ein bootfähiges ISO."
                  : "Creates a recovery file package with haven CLI, WinPE ADK builder & Linux scripts. Only WinPE (Windows ADK) builds a bootable ISO."}
              </p>
            </div>
          </div>

          <div className="space-y-4">
            <div>
              <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                {isDe ? "Format / Modus" : "Output Mode"}
              </label>
              <TabPillGlide
                layoutId="rescue-mode-pill"
                size="sm"
                variant="subtle"
                fullWidth
                activeId={rescueMode}
                onChange={(id) => setRescueMode(id as "usb_kit" | "winpe_script" | "linux_iso")}
                reducedMotion={reducedMotion}
                items={[
                  { id: "usb_kit", label: isDe ? "Offline-Dateipaket" : "Offline File Kit" },
                  { id: "winpe_script", label: "WinPE (Windows ADK)" },
                  { id: "linux_iso", label: isDe ? "Linux-Daten-ISO (nicht bootfähig)" : "Linux Data ISO (Non-Bootable)" },
                ]}
              />
            </div>

            <div>
              <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                {isDe ? "Zielordner oder USB-Laufwerk" : "Target Folder or USB Drive"}
              </label>
              <div className="flex gap-2">
                <input
                  value={rescueOutput}
                  onChange={(e) => setRescueOutput(e.target.value)}
                  placeholder={isDe ? "z. B. E:\\ oder C:\\Users\\...\\Rescue" : "e.g. E:\\ or /media/usb"}
                  className={inputCls}
                />
                <button
                  type="button"
                  onClick={async () => {
                    const p = await pickDirectory(isDe ? "Zielordner / USB wählen" : "Choose output folder / USB");
                    if (p) setRescueOutput(p);
                  }}
                  className="glass-surface inline-flex h-10 shrink-0 items-center gap-1.5 rounded-xl px-3 text-xs font-medium hover:border-sky-500/40 transition cursor-pointer"
                >
                  <FolderOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {isDe ? "Durchsuchen" : "Browse"}
                </button>
              </div>
            </div>

            <div className="flex items-center justify-between border-t border-slate-200/70 pt-3 dark:border-white/[0.07]">
              <span className="text-xs text-slate-700 dark:text-slate-200">
                {isDe
                  ? "Job-Übersicht (ohne Passwörter) als Referenz beilegen"
                  : "Include sanitized job list (no secrets) for recovery reference"}
              </span>
              <ToggleSquash
                checked={rescueIncludeJobs}
                onChange={setRescueIncludeJobs}
                reducedMotion={reducedMotion}
              />
            </div>

            <button
              type="button"
              disabled={rescueBusy}
              onClick={() => void handleBuildRescue()}
              className="inline-flex h-10 items-center gap-2 rounded-xl bg-sky-600 px-5 text-sm font-semibold text-white transition hover:bg-sky-500 disabled:opacity-50 cursor-pointer"
            >
              <Usb className="h-4 w-4" />
              {rescueBusy
                ? isDe
                  ? "Erstelle Rettungs-Paket…"
                  : "Building Rescue Package…"
                : isDe
                  ? "Rettungs-Paket erstellen"
                  : "Build Rescue Package"}
            </button>

            {rescueReport && (
              <div
                className={`rounded-xl border p-4 text-xs space-y-2 ${
                  rescueReport.cli_embedded === false
                    ? "border-amber-200/80 bg-amber-50/75 text-amber-900 dark:border-amber-500/25 dark:bg-amber-500/10 dark:text-amber-200"
                    : "border-emerald-200/80 bg-emerald-50/75 text-emerald-900 dark:border-emerald-500/25 dark:bg-emerald-500/10 dark:text-emerald-200"
                }`}
              >
                <div className="flex items-center gap-1.5 font-semibold">
                  {rescueReport.cli_embedded === false ? (
                    <ShieldAlert className="h-4 w-4 text-amber-600 dark:text-amber-400" />
                  ) : (
                    <CheckCircle2 className="h-4 w-4 text-emerald-600 dark:text-emerald-400" />
                  )}
                  {rescueReport.output_path}
                </div>
                <p>{rescueReport.notes}</p>
                <ul className="list-disc pl-5 space-y-0.5 font-mono text-[11px] opacity-85">
                  {rescueReport.files_created.map((f) => (
                    <li key={f} className="truncate">
                      {f}
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
