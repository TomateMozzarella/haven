import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useMotionValue, useSpring } from "motion/react";
import { AlertCircle, Info, Loader2, Search, X } from "lucide-react";

export const EASE_CALM: [number, number, number, number] = [0.22, 1, 0.36, 1];
const SPRING_SNAPPY = { type: "spring" as const, stiffness: 520, damping: 32, mass: 0.7 };
const TRANSITION_PILL = { duration: 0.25, ease: EASE_CALM };
const TRANSITION_MENU = { duration: 0.16, ease: EASE_CALM };

export function useReducedMotionPref(override?: boolean): boolean {
  const [sysReduced, setSysReduced] = useState(false);
  useEffect(() => {
    const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
    setSysReduced(mq.matches);
    const handler = (e: MediaQueryListEvent) => setSysReduced(e.matches);
    mq.addEventListener("change", handler);
    return () => mq.removeEventListener("change", handler);
  }, []);
  return Boolean(override || sysReduced);
}

/* 1. TOGGLE SQUASH — springy squash-and-stretch switch thumb */
export function ToggleSquash({
  checked,
  onChange,
  label,
  description,
  disabled,
  reducedMotion,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label?: string;
  description?: string;
  disabled?: boolean;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const [pressed, setPressed] = useState(false);

  const hasText = Boolean(label || description);
  return (
    <label
      className={`${
        hasText ? "flex w-full items-center justify-between gap-4" : "inline-flex items-center"
      } cursor-pointer select-none`}
    >
      {hasText && (
        <span className="flex flex-col min-w-0">
          {label && (
            <span className="text-sm font-medium text-slate-900 dark:text-slate-100 leading-snug">
              {label}
            </span>
          )}
          {description && (
            <span className="text-xs text-slate-500 dark:text-slate-400 leading-snug mt-0.5">
              {description}
            </span>
          )}
        </span>
      )}
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        disabled={disabled}
        onPointerDown={() => setPressed(true)}
        onPointerUp={() => setPressed(false)}
        onPointerLeave={() => setPressed(false)}
        onClick={() => !disabled && onChange(!checked)}
        className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-colors duration-200 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-sky-600 ${
          checked
            ? "bg-sky-600 border-sky-600"
            : "bg-slate-300/80 dark:bg-slate-600/50 border-slate-400/30 dark:border-white/10"
        } ${disabled ? "opacity-50 cursor-not-allowed" : ""}`}
      >
        <motion.span
          layout={!reduced}
          transition={reduced ? { duration: 0.05 } : SPRING_SNAPPY}
          animate={
            reduced
              ? { x: checked ? 22 : 2 }
              : {
                  x: checked ? 22 : 2,
                  scaleX: pressed ? 1.28 : 1,
                  scaleY: pressed ? 0.84 : 1,
                }
          }
          className="block h-4.5 w-4.5 rounded-full bg-white shadow-sm"
        />
      </button>
    </label>
  );
}

/* 2. HOLD TO CONFIRM — press-and-hold destructive action with fill */
export function HoldToConfirm({
  onConfirm,
  label,
  holdingLabel = "Gedrückt halten…",
  durationMs = 1100,
  className = "",
  reducedMotion,
}: {
  onConfirm: () => void;
  label: string;
  holdingLabel?: string;
  durationMs?: number;
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const [holding, setHolding] = useState(false);
  const [progress, setProgress] = useState(0);
  const [shook, setShook] = useState(false);
  const rafRef = useRef<number | null>(null);
  const startRef = useRef<number>(0);
  const confirmedRef = useRef(false);

  const stopHold = (aborted: boolean) => {
    if (rafRef.current) cancelAnimationFrame(rafRef.current);
    rafRef.current = null;
    if (aborted && holding && !confirmedRef.current && progress > 0.08) {
      setShook(true);
      setTimeout(() => setShook(false), 320);
    }
    setHolding(false);
    setProgress(0);
  };

  const startHold = () => {
    confirmedRef.current = false;
    setHolding(true);
    startRef.current = performance.now();
    const tick = (now: number) => {
      const pct = Math.min(1, (now - startRef.current) / durationMs);
      setProgress(pct);
      if (pct >= 1) {
        confirmedRef.current = true;
        setHolding(false);
        setProgress(0);
        onConfirm();
      } else {
        rafRef.current = requestAnimationFrame(tick);
      }
    };
    rafRef.current = requestAnimationFrame(tick);
  };

  return (
    <motion.button
      type="button"
      onPointerDown={startHold}
      onPointerUp={() => stopHold(true)}
      onPointerLeave={() => stopHold(true)}
      onKeyDown={(e) => {
        if ((e.key === "Enter" || e.key === " ") && !holding) startHold();
      }}
      onKeyUp={() => stopHold(true)}
      animate={shook && !reduced ? { x: [0, -4, 4, -3, 2, 0] } : { x: 0 }}
      transition={{ duration: 0.25, ease: EASE_CALM }}
      className={`relative overflow-hidden inline-flex h-10 items-center justify-center gap-2 rounded-xl border border-rose-600/35 bg-rose-600/10 px-4 text-sm font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-600/15 select-none cursor-pointer ${className}`}
    >
      <span
        aria-hidden="true"
        className="pointer-events-none absolute inset-y-0 left-0 bg-rose-600/25 transition-none"
        style={{ width: `${progress * 100}%` }}
      />
      <span className="relative z-10">{holding ? holdingLabel : label}</span>
    </motion.button>
  );
}

/* 3. MAGNETIC BUTTON (kept exported for backwards compatibility) */
export function MagneticButton({
  children,
  onClick,
  className = "",
  disabled,
  type = "button",
  reducedMotion,
}: {
  children: React.ReactNode;
  onClick?: (e: React.MouseEvent<HTMLButtonElement>) => void;
  className?: string;
  disabled?: boolean;
  type?: "button" | "submit";
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  return (
    <motion.button
      type={type}
      disabled={disabled}
      onClick={onClick}
      whileTap={reduced ? undefined : { scale: 0.98 }}
      className={className}
    >
      {children}
    </motion.button>
  );
}

/* 4. TAB PILL GLIDE — Sky-Blue #0284c7 primary pill or calm subtle gray pill */
export function TabPillGlide<T extends string>({
  items,
  activeId,
  onChange,
  layoutId = "haven-tab-pill",
  size = "md",
  variant = "primary",
  fullWidth = false,
  className = "",
  reducedMotion,
}: {
  items: { id: T; label: string; icon?: React.ReactNode; badge?: number }[];
  activeId: T;
  onChange: (id: T, e?: React.MouseEvent<HTMLButtonElement>) => void;
  layoutId?: string;
  size?: "sm" | "md" | "lg";
  variant?: "primary" | "subtle";
  fullWidth?: boolean;
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const containerHeight = size === "lg" ? "h-11" : size === "sm" ? "h-9" : "h-10";
  const btnHeight = size === "lg" ? "h-9" : "h-full";
  const btnCls = size === "lg" ? "px-3.5 text-sm" : size === "sm" ? "px-3 text-xs" : "px-3.5 text-sm";
  const containerSurface =
    variant === "subtle"
      ? "bg-slate-200/70 dark:bg-white/[0.06]"
      : "glass-surface";
  const activePillCls =
    variant === "subtle"
      ? "bg-white shadow-2xs dark:bg-white/[0.12]"
      : "bg-sky-600 shadow-xs";
  const activeTextCls =
    variant === "subtle"
      ? "text-slate-900 dark:text-white"
      : "text-white";

  return (
    <div
      role="tablist"
      className={`${containerSurface} relative ${containerHeight} ${
        fullWidth ? "flex w-full" : "inline-flex"
      } items-center gap-1 rounded-xl p-1 ${className}`}
    >
      {items.map((item) => {
        const active = item.id === activeId;
        return (
          <button
            key={item.id}
            role="tab"
            type="button"
            aria-selected={active}
            onClick={(e) => onChange(item.id, e)}
            className={`relative inline-flex ${btnHeight} ${
              fullWidth ? "flex-1 justify-center" : ""
            } items-center gap-1.5 rounded-lg ${btnCls} font-medium transition-colors cursor-pointer ${
              active
                ? activeTextCls
                : "text-slate-600 dark:text-slate-300 hover:text-slate-900 dark:hover:text-slate-100"
            }`}
          >
            {active && (
              <motion.span
                layoutId={reduced ? undefined : layoutId}
                transition={TRANSITION_PILL}
                className={`absolute inset-0 rounded-lg ${activePillCls}`}
              />
            )}
            <span className="relative z-10 inline-flex items-center gap-1.5 whitespace-nowrap">
              {item.icon}
              {item.label}
              {item.badge !== undefined && item.badge > 0 && (
                <BadgePop
                  value={item.badge}
                  active={active}
                  reducedMotion={reducedMotion}
                />
              )}
            </span>
          </button>
        );
      })}
    </div>
  );
}

/* 5. SKELETON HANDOFF — seamless crossfade from skeleton to content */
export function SkeletonHandoff({
  loading,
  skeleton,
  children,
  reducedMotion,
}: {
  loading: boolean;
  skeleton: React.ReactNode;
  children: React.ReactNode;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  return (
    <AnimatePresence mode="wait">
      {loading ? (
        <motion.div
          key="skeleton"
          initial={{ opacity: 0.7 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.16, ease: EASE_CALM }}
        >
          {skeleton}
        </motion.div>
      ) : (
        <motion.div
          key="content"
          initial={reduced ? { opacity: 0 } : { opacity: 0, y: 4 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.25, ease: EASE_CALM }}
        >
          {children}
        </motion.div>
      )}
    </AnimatePresence>
  );
}

/* 6. CHECKMARK DRAW — calm SVG stroke draw on completion */
export function CheckmarkDraw({
  className = "h-4 w-4",
  reducedMotion,
}: {
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden="true"
    >
      <motion.path
        d="M5 13l4 4L19 7"
        initial={reduced ? { pathLength: 1 } : { pathLength: 0 }}
        animate={{ pathLength: 1 }}
        transition={{ duration: 0.25, ease: EASE_CALM }}
      />
    </svg>
  );
}

/* 7. BADGE POP — gentle pop when a counter badge updates */
export function BadgePop({
  value,
  active = false,
  reducedMotion,
}: {
  value: number;
  active?: boolean;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  return (
    <motion.span
      key={value}
      initial={reduced ? false : { scale: 0.78, opacity: 0.6 }}
      animate={{ scale: 1, opacity: 1 }}
      transition={{ duration: 0.22, ease: EASE_CALM }}
      className={`rounded-full px-2 py-0.5 text-[11px] font-semibold ${
        active
          ? "bg-white/20 text-white"
          : "bg-sky-600/12 text-sky-600 dark:bg-sky-400/15 dark:text-sky-400"
      }`}
    >
      {value}
    </motion.span>
  );
}

/* 8. NUMBER ODOMETER — calm vertical transition when KPI numbers change */
export function NumberOdometer({
  value,
  className = "",
  reducedMotion,
}: {
  value: string;
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  return (
    <span className={`inline-block overflow-hidden align-bottom ${className}`}>
      <AnimatePresence mode="popLayout" initial={false}>
        <motion.span
          key={value}
          initial={reduced ? false : { y: 10, opacity: 0 }}
          animate={{ y: 0, opacity: 1 }}
          exit={reduced ? { opacity: 0 } : { y: -10, opacity: 0 }}
          transition={{ duration: 0.25, ease: EASE_CALM }}
          className="inline-block tabular-nums"
        >
          {value}
        </motion.span>
      </AnimatePresence>
    </span>
  );
}

/* 9. TOAST STACK — stacked card deck bottom-right with measured hover fan-out (exact 8px gap) */
export interface ToastItem {
  id: string;
  kind: "ok" | "info" | "warn" | "err";
  text: string;
}

export function ToastStack({
  toasts,
  onDismiss,
  reducedMotion,
}: {
  toasts: ToastItem[];
  onDismiss: (id: string) => void;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const [hovered, setHovered] = useState(false);
  const cardRefs = useRef<Map<string, HTMLDivElement>>(new Map());
  const [heights, setHeights] = useState<Record<string, number>>({});

  // Newest toast is always first (depth = 0)
  const ordered = [...toasts].reverse().slice(0, 4);

  useLayoutEffect(() => {
    const next: Record<string, number> = {};
    let changed = false;
    for (const item of ordered) {
      const el = cardRefs.current.get(item.id);
      if (el) {
        const h = el.offsetHeight;
        next[item.id] = h;
        if (heights[item.id] !== h) changed = true;
      }
    }
    if (changed || Object.keys(heights).length !== ordered.length) {
      setHeights(next);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [toasts]);

  if (ordered.length === 0) return null;

  const GAP = 8;
  const expandedOffsets: number[] = [];
  let acc = 0;
  for (let i = 0; i < ordered.length; i++) {
    expandedOffsets.push(acc);
    acc += (heights[ordered[i].id] ?? 48) + GAP;
  }
  const frontHeight = heights[ordered[0].id] ?? 48;
  const collapsedHeight = frontHeight + Math.min(ordered.length - 1, 2) * 12;
  const expandedHeight = Math.max(frontHeight, acc - GAP);
  const containerHeight = hovered ? expandedHeight : collapsedHeight;

  return (
    <div
      aria-live="polite"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      className="fixed right-5 bottom-5 z-50 w-84 max-w-[calc(100vw-2.5rem)]"
    >
      <div
        className={`relative w-full ${
          reduced ? "" : "transition-[height] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]"
        }`}
        style={{ height: containerHeight }}
      >
        {ordered.map((toast, depth) => {
          const collapsedY = -depth * 12;
          const collapsedScale = Math.max(0.88, 1 - depth * 0.045);
          const collapsedOpacity =
            depth === 0 ? 1 : depth === 1 ? 0.9 : depth === 2 ? 0.72 : 0;

          const y = hovered ? -expandedOffsets[depth] : collapsedY;
          const scale = hovered ? 1 : collapsedScale;
          const opacity = hovered ? 1 : collapsedOpacity;

          const toneCls =
            toast.kind === "err"
              ? "border-rose-300/80 bg-rose-50/96 text-rose-900 dark:border-rose-500/40 dark:bg-rose-950/95 dark:text-rose-100"
              : toast.kind === "info" || toast.kind === "warn"
                ? "border-sky-300/70 bg-slate-50/96 text-slate-800 dark:border-sky-500/35 dark:bg-slate-900/96 dark:text-slate-100"
                : "border-slate-300/80 bg-slate-50/96 text-slate-800 dark:border-slate-700/85 dark:bg-slate-900/96 dark:text-slate-100";

          return (
            <div
              key={toast.id}
              ref={(el) => {
                if (el) cardRefs.current.set(toast.id, el);
                else cardRefs.current.delete(toast.id);
              }}
              className={`absolute right-0 bottom-0 left-0 ${
                reduced
                  ? ""
                  : "transition-[transform,opacity] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]"
              }`}
              style={{
                zIndex: 40 - depth * 10,
                transformOrigin: "bottom center",
                transform: `translateY(${y}px) scale(${scale})`,
                opacity,
                pointerEvents: opacity === 0 ? "none" : "auto",
              }}
            >
              <div
                className={`animate-toast-in flex w-full items-center gap-2.5 rounded-2xl border px-3.5 py-2.5 text-[13px] font-medium backdrop-blur-xl shadow-[0_8px_24px_rgba(15,23,42,0.12)] dark:shadow-[0_10px_28px_rgba(0,0,0,0.45)] ${toneCls}`}
              >
                {toast.kind === "ok" && (
                  <CheckmarkDraw
                    className="h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400"
                    reducedMotion={reducedMotion}
                  />
                )}
                {(toast.kind === "info" || toast.kind === "warn") && (
                  <Info className="h-4 w-4 shrink-0 text-sky-600 dark:text-sky-400" />
                )}
                {toast.kind === "err" && (
                  <AlertCircle className="h-4 w-4 shrink-0 text-rose-600 dark:text-rose-400" />
                )}
                <span className="flex-1 leading-snug">{toast.text}</span>
                <button
                  type="button"
                  onClick={() => onDismiss(toast.id)}
                  aria-label="Dismiss"
                  className="flex h-6 w-6 shrink-0 items-center justify-center rounded-lg text-slate-400 hover:bg-slate-200/70 dark:hover:bg-white/10 hover:text-slate-800 dark:hover:text-slate-100 transition-colors cursor-pointer"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}

/* 10. BUTTON TO PROGRESS — morphs button -> live progress bar -> emerald checkmark draw */
export type ProgressButtonState = "idle" | "running" | "done";

export function ButtonToProgress({
  state,
  progress = 0,
  idleLabel,
  runningLabel,
  doneLabel = "Done",
  onClick,
  icon,
  variant = "primary",
  className = "",
  reducedMotion,
}: {
  state: ProgressButtonState;
  progress?: number;
  idleLabel: string;
  runningLabel?: string;
  doneLabel?: string;
  onClick: () => void;
  icon?: React.ReactNode;
  variant?: "primary" | "secondary";
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const idleCls =
    variant === "secondary"
      ? "glass-surface text-slate-900 dark:text-slate-100 hover:border-sky-600/40"
      : "bg-sky-600 hover:bg-sky-500 text-white border border-transparent shadow-xs";
  return (
    <motion.button
      type="button"
      layout={!reduced}
      disabled={state === "running"}
      onClick={onClick}
      transition={{ duration: 0.25, ease: EASE_CALM }}
      className={`relative overflow-hidden inline-flex h-10 shrink-0 whitespace-nowrap items-center justify-center gap-2 rounded-xl px-4 text-sm font-medium transition-colors cursor-pointer ${
        state === "done"
          ? "bg-emerald-600/12 text-emerald-600 dark:text-emerald-400 border border-emerald-600/30"
          : state === "running"
            ? "glass-surface text-slate-900 dark:text-slate-100 border-sky-600/35 min-w-[148px]"
            : idleCls
      } ${className}`}
    >
      {state === "running" && (
        <motion.span
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 left-0 bg-sky-600/18 dark:bg-sky-400/20"
          initial={{ width: "0%" }}
          animate={{ width: `${Math.max(8, Math.min(100, progress))}%` }}
          transition={{ duration: 0.25, ease: EASE_CALM }}
        />
      )}
      <span className="relative z-10 inline-flex items-center gap-1.5">
        {state === "idle" && (
          <>
            {icon}
            {idleLabel}
          </>
        )}
        {state === "running" && (
          <>
            <Loader2 className="h-4 w-4 animate-spin text-sky-600 dark:text-sky-400" />
            {runningLabel ?? `${Math.round(progress)}%`}
          </>
        )}
        {state === "done" && (
          <>
            <CheckmarkDraw className="h-4 w-4" reducedMotion={reducedMotion} />
            {doneLabel}
          </>
        )}
      </span>
    </motion.button>
  );
}

/* 11. ORIGIN-AWARE MENU — opens directly from trigger click coordinates (160ms ease) */
export function OriginAwareMenu({
  trigger,
  items,
  reducedMotion,
}: {
  trigger: (props: { onClick: (e: React.MouseEvent<HTMLButtonElement>) => void; open: boolean }) => React.ReactNode;
  items: {
    label: string;
    icon?: React.ReactNode;
    danger?: boolean;
    onClick: () => void;
  }[];
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const [open, setOpen] = useState(false);
  const [origin, setOrigin] = useState("top right");
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDocClick = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDocClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDocClick);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const handleToggle = (e: React.MouseEvent<HTMLButtonElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const nearBottom = window.innerHeight - rect.bottom < 180;
    const nearLeft = rect.left < 180;
    setOrigin(`${nearBottom ? "bottom" : "top"} ${nearLeft ? "left" : "right"}`);
    setOpen((v) => !v);
  };

  return (
    <div ref={containerRef} className="relative inline-block">
      {trigger({ onClick: handleToggle, open })}
      <AnimatePresence>
        {open && (
          <motion.div
            role="menu"
            initial={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.92, y: -4 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.94, y: -4 }}
            transition={TRANSITION_MENU}
            style={{ transformOrigin: origin }}
            className="glass-surface absolute right-0 z-40 mt-1.5 min-w-[200px] rounded-xl p-1.5 shadow-xl shadow-slate-950/15 dark:shadow-black/40"
          >
            {items.map((item, idx) => (
              <button
                key={idx}
                role="menuitem"
                type="button"
                onClick={() => {
                  setOpen(false);
                  item.onClick();
                }}
                className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm font-medium transition-colors cursor-pointer ${
                  item.danger
                    ? "text-rose-600 dark:text-rose-400 hover:bg-rose-600/10"
                    : "text-slate-900 dark:text-slate-100 hover:bg-slate-900/5 dark:hover:bg-white/6"
                }`}
              >
                {item.icon}
                {item.label}
              </button>
            ))}
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/* 12. SEARCH EXPAND — uniform h-10 rounded-xl glass search field with smooth width glide */
export function SearchExpand({
  value,
  onChange,
  placeholder = "Suchen…",
  reducedMotion,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const [expanded, setExpanded] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  const isOpen = expanded || value.length > 0;

  return (
    <div
      className={`glass-surface inline-flex h-10 shrink-0 items-center overflow-hidden rounded-xl ${
        reduced ? "" : "transition-[width,border-color,padding] duration-250 ease-[cubic-bezier(0.22,1,0.36,1)]"
      } ${
        isOpen
          ? "w-64 px-3 border-sky-600/45 ring-2 ring-sky-600/15"
          : "w-10 px-0 justify-center hover:border-sky-600/40"
      }`}
    >
      <button
        type="button"
        aria-label="Suche öffnen"
        onClick={() => {
          setExpanded(true);
          setTimeout(() => inputRef.current?.focus(), 40);
        }}
        className="flex h-10 w-10 shrink-0 items-center justify-center text-slate-500 dark:text-slate-400 hover:text-slate-900 dark:hover:text-slate-100 transition-colors cursor-pointer"
      >
        <Search className="h-4 w-4" />
      </button>
      <input
        ref={inputRef}
        type="search"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onBlur={() => {
          if (!value) setExpanded(false);
        }}
        placeholder={placeholder}
        tabIndex={isOpen ? 0 : -1}
        className={`bg-transparent text-sm text-slate-900 dark:text-slate-100 placeholder:text-slate-500 dark:placeholder:text-slate-400 focus:outline-none ${
          isOpen ? "w-full pr-1 opacity-100" : "w-0 p-0 opacity-0 pointer-events-none"
        }`}
      />
      {value && (
        <button
          type="button"
          aria-label="Suche leeren"
          onClick={() => {
            onChange("");
            setExpanded(false);
          }}
          className="ml-1 flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-slate-500 dark:text-slate-400 hover:bg-slate-200/70 dark:hover:bg-white/10 hover:text-slate-900 dark:hover:text-slate-100 transition-colors cursor-pointer"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      )}
    </div>
  );
}

/* 13. VELOCITY TILT — subtle pointer-velocity 3D card tilt */
export function VelocityTilt({
  children,
  className = "",
  reducedMotion,
}: {
  children: React.ReactNode;
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const ref = useRef<HTMLDivElement>(null);
  const rx = useMotionValue(0);
  const ry = useMotionValue(0);
  const srx = useSpring(rx, { stiffness: 260, damping: 24 });
  const sry = useSpring(ry, { stiffness: 260, damping: 24 });

  const onMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (reduced || !ref.current) return;
    const rect = ref.current.getBoundingClientRect();
    const px = (e.clientX - rect.left) / rect.width - 0.5;
    const py = (e.clientY - rect.top) / rect.height - 0.5;
    rx.set(-py * 4.5);
    ry.set(px * 4.5);
  };

  const onLeave = () => {
    rx.set(0);
    ry.set(0);
  };

  return (
    <div style={{ perspective: 900 }}>
      <motion.div
        ref={ref}
        onMouseMove={onMove}
        onMouseLeave={onLeave}
        style={reduced ? undefined : { rotateX: srx, rotateY: sry, transformStyle: "preserve-3d" }}
        className={className}
      >
        {children}
      </motion.div>
    </div>
  );
}
