import { useState } from "react";
import type { DailyMetricPoint } from "../types";
import { formatBytes, formatDuration, formatSpeed } from "../lib/format";

export function AnalyticsCharts({
  series,
  lang,
}: {
  series: DailyMetricPoint[];
  lang: "de" | "en";
}) {
  const isDe = lang === "de";
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  if (!series || series.length === 0) {
    return null;
  }

  const W = 560;
  const H = 160;
  const PAD_X = 12;
  const PAD_Y = 14;
  const plotW = W - PAD_X * 2;
  const plotH = H - PAD_Y * 2;

  const maxStorage = Math.max(
    1,
    ...series.map((p) => Math.max(p.original_bytes, p.stored_bytes))
  );
  const maxThroughput = Math.max(1, ...series.map((p) => p.avg_throughput_bps));
  const maxDuration = Math.max(1, ...series.map((p) => p.avg_duration_ms));

  const xAt = (i: number) =>
    PAD_X + (series.length <= 1 ? plotW / 2 : (i / (series.length - 1)) * plotW);

  const buildPath = (vals: number[], maxVal: number) =>
    vals
      .map((v, i) => {
        const x = xAt(i);
        const y = PAD_Y + plotH - (v / maxVal) * plotH;
        return `${i === 0 ? "M" : "L"} ${x.toFixed(1)} ${y.toFixed(1)}`;
      })
      .join(" ");

  const buildArea = (vals: number[], maxVal: number) => {
    const line = buildPath(vals, maxVal);
    const lastX = xAt(vals.length - 1).toFixed(1);
    const firstX = xAt(0).toFixed(1);
    const baseY = (PAD_Y + plotH).toFixed(1);
    return `${line} L ${lastX} ${baseY} L ${firstX} ${baseY} Z`;
  };

  const origVals = series.map((p) => p.original_bytes);
  const storedVals = series.map((p) => p.stored_bytes);
  const tpVals = series.map((p) => p.avg_throughput_bps);

  const activePoint = hoverIdx !== null ? series[hoverIdx] : series[series.length - 1];

  return (
    <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
      {/* Chart 1: 30-Day Storage Growth (Original vs Stored) */}
      <section className="glass-card rounded-2xl p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              {isDe ? "Speicherverlauf (30 Tage)" : "Storage Growth (30 Days)"}
            </h2>
            <p className="text-xs text-slate-500 dark:text-slate-400 tabular-nums">
              {activePoint.date} · {isDe ? "Original" : "Original"}{" "}
              <strong className="text-slate-900 dark:text-slate-100">
                {formatBytes(activePoint.original_bytes)}
              </strong>{" "}
              · {isDe ? "Gespeichert" : "Stored"}{" "}
              <strong className="text-sky-600 dark:text-sky-400">
                {formatBytes(activePoint.stored_bytes)}
              </strong>
            </p>
          </div>
          <div className="flex items-center gap-3 text-[11px] text-slate-500 dark:text-slate-400">
            <span className="inline-flex items-center gap-1.5">
              <span className="h-2 w-2 rounded-full bg-slate-400 dark:bg-slate-500" />
              Original
            </span>
            <span className="inline-flex items-center gap-1.5">
              <span className="h-2 w-2 rounded-full bg-sky-600 dark:bg-sky-400" />
              {isDe ? "Gespeichert" : "Stored"}
            </span>
          </div>
        </div>

        <svg
          viewBox={`0 0 ${W} ${H}`}
          className="w-full h-40 overflow-visible"
          onMouseLeave={() => setHoverIdx(null)}
        >
          <defs>
            <linearGradient id="haven-stored-fill" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="#0284c7" stopOpacity="0.32" />
              <stop offset="100%" stopColor="#0284c7" stopOpacity="0.02" />
            </linearGradient>
          </defs>
          {[0.25, 0.5, 0.75, 1].map((frac) => (
            <line
              key={frac}
              x1={PAD_X}
              x2={W - PAD_X}
              y1={PAD_Y + plotH * frac}
              y2={PAD_Y + plotH * frac}
              className="stroke-slate-200/70 dark:stroke-white/[0.06]"
              strokeWidth="1"
            />
          ))}
          <path
            d={buildPath(origVals, maxStorage)}
            fill="none"
            className="stroke-slate-400 dark:stroke-slate-500"
            strokeWidth="1.75"
            strokeDasharray="4 3"
          />
          <path d={buildArea(storedVals, maxStorage)} fill="url(#haven-stored-fill)" />
          <path
            d={buildPath(storedVals, maxStorage)}
            fill="none"
            stroke="#0284c7"
            strokeWidth="2.25"
            strokeLinejoin="round"
            strokeLinecap="round"
          />
          {series.map((p, i) => {
            const x = xAt(i);
            const y = PAD_Y + plotH - (p.stored_bytes / maxStorage) * plotH;
            return (
              <g key={p.date} onMouseEnter={() => setHoverIdx(i)} className="cursor-crosshair">
                <rect
                  x={x - plotW / series.length / 2}
                  y={PAD_Y}
                  width={plotW / series.length}
                  height={plotH}
                  fill="transparent"
                />
                {hoverIdx === i && (
                  <>
                    <line
                      x1={x}
                      x2={x}
                      y1={PAD_Y}
                      y2={PAD_Y + plotH}
                      stroke="#0284c7"
                      strokeOpacity="0.35"
                      strokeDasharray="3 3"
                    />
                    <circle cx={x} cy={y} r="4" fill="#0284c7" stroke="#ffffff" strokeWidth="1.5" />
                  </>
                )}
              </g>
            );
          })}
        </svg>
        <div className="flex justify-between text-[11px] text-slate-500 dark:text-slate-400 tabular-nums">
          <span>{series[0]?.date}</span>
          <span>{series[Math.floor(series.length / 2)]?.date}</span>
          <span>{series[series.length - 1]?.date}</span>
        </div>
      </section>

      {/* Chart 2: 30-Day Throughput Trend & Run Health */}
      <section className="glass-card rounded-2xl p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              {isDe ? "Durchsatz & Dauer (30 Tage)" : "Throughput & Duration (30 Days)"}
            </h2>
            <p className="text-xs text-slate-500 dark:text-slate-400 tabular-nums">
              {activePoint.date} ·{" "}
              <strong className="text-emerald-600 dark:text-emerald-400">
                {formatSpeed(activePoint.avg_throughput_bps)}
              </strong>{" "}
              · {formatDuration(activePoint.avg_duration_ms)} · {activePoint.runs_ok} OK
              {activePoint.runs_failed > 0 ? ` / ${activePoint.runs_failed} Err` : ""}
            </p>
          </div>
          <div className="flex items-center gap-3 text-[11px] text-slate-500 dark:text-slate-400">
            <span className="inline-flex items-center gap-1.5">
              <span className="h-2 w-2 rounded-full bg-emerald-600 dark:bg-emerald-400" />
              {isDe ? "Durchsatz" : "Throughput"}
            </span>
            <span className="inline-flex items-center gap-1.5">
              <span className="h-2 w-2 rounded-full bg-sky-600/50" />
              {isDe ? "Dauer" : "Duration"}
            </span>
          </div>
        </div>

        <svg
          viewBox={`0 0 ${W} ${H}`}
          className="w-full h-40 overflow-visible"
          onMouseLeave={() => setHoverIdx(null)}
        >
          <defs>
            <linearGradient id="haven-tp-fill" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="#059669" stopOpacity="0.28" />
              <stop offset="100%" stopColor="#059669" stopOpacity="0.02" />
            </linearGradient>
          </defs>
          {[0.25, 0.5, 0.75, 1].map((frac) => (
            <line
              key={frac}
              x1={PAD_X}
              x2={W - PAD_X}
              y1={PAD_Y + plotH * frac}
              y2={PAD_Y + plotH * frac}
              className="stroke-slate-200/70 dark:stroke-white/[0.06]"
              strokeWidth="1"
            />
          ))}
          {/* Duration bars in calm Sky / Rose on failure */}
          {series.map((p, i) => {
            const x = xAt(i);
            const barW = Math.max(4, plotW / series.length - 5);
            const barH = (p.avg_duration_ms / maxDuration) * (plotH * 0.55);
            const y = PAD_Y + plotH - barH;
            return (
              <rect
                key={`bar-${p.date}`}
                x={x - barW / 2}
                y={y}
                width={barW}
                height={Math.max(0, barH)}
                rx="2"
                className={
                  p.runs_failed > 0
                    ? "fill-rose-500/45"
                    : "fill-sky-600/25 dark:fill-sky-400/25"
                }
              />
            );
          })}
          <path d={buildArea(tpVals, maxThroughput)} fill="url(#haven-tp-fill)" />
          <path
            d={buildPath(tpVals, maxThroughput)}
            fill="none"
            stroke="#059669"
            strokeWidth="2.25"
            strokeLinejoin="round"
            strokeLinecap="round"
          />
          {series.map((p, i) => {
            const x = xAt(i);
            const y = PAD_Y + plotH - (p.avg_throughput_bps / maxThroughput) * plotH;
            return (
              <g key={`tp-${p.date}`} onMouseEnter={() => setHoverIdx(i)} className="cursor-crosshair">
                <rect
                  x={x - plotW / series.length / 2}
                  y={PAD_Y}
                  width={plotW / series.length}
                  height={plotH}
                  fill="transparent"
                />
                {hoverIdx === i && (
                  <circle cx={x} cy={y} r="4" fill="#059669" stroke="#ffffff" strokeWidth="1.5" />
                )}
              </g>
            );
          })}
        </svg>
        <div className="flex justify-between text-[11px] text-slate-500 dark:text-slate-400 tabular-nums">
          <span>{series[0]?.date}</span>
          <span>{series[Math.floor(series.length / 2)]?.date}</span>
          <span>{series[series.length - 1]?.date}</span>
        </div>
      </section>
    </div>
  );
}
