import React, { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useMotionValue, useSpring } from "motion/react";
import { Check, Loader2, Search, X } from "lucide-react";

const SPRING_SNAPPY = { type: "spring" as const, stiffness: 520, damping: 32, mass: 0.7 };
const SPRING_GENTLE = { type: "spring" as const, stiffness: 320, damping: 28, mass: 0.8 };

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
          {label && <span className="text-sm font-medium text-[var(--haven-text)] leading-snug">{label}</span>}
          {description && <span className="text-xs text-[var(--haven-muted)] leading-snug mt-0.5">{description}</span>}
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
        className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-colors duration-200 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--haven-accent)] ${
          checked
            ? "bg-[var(--haven-accent)] border-[var(--haven-accent-border)]"
            : "bg-slate-600/45 border-[var(--haven-border)]"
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
      transition={{ duration: 0.28 }}
      className={`relative overflow-hidden inline-flex items-center justify-center gap-2 rounded-lg border border-rose-500/40 bg-rose-500/10 px-3.5 py-2 text-xs font-semibold text-rose-400 hover:bg-rose-500/15 select-none cursor-pointer ${className}`}
    >
      <span
        aria-hidden="true"
        className="pointer-events-none absolute inset-y-0 left-0 bg-rose-500/30 transition-none"
        style={{ width: `${progress * 100}%` }}
      />
      <span className="relative z-10">{holding ? holdingLabel : label}</span>
    </motion.button>
  );
}

/* 3. MAGNETIC BUTTON — subtle cursor-attracted primary CTA */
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
  const ref = useRef<HTMLButtonElement>(null);
  const mx = useMotionValue(0);
  const my = useMotionValue(0);
  const sx = useSpring(mx, { stiffness: 360, damping: 24 });
  const sy = useSpring(my, { stiffness: 360, damping: 24 });

  const handleMove = (e: React.MouseEvent<HTMLButtonElement>) => {
    if (reduced || disabled || !ref.current) return;
    const rect = ref.current.getBoundingClientRect();
    const dx = e.clientX - (rect.left + rect.width / 2);
    const dy = e.clientY - (rect.top + rect.height / 2);
    mx.set(Math.max(-6, Math.min(6, dx * 0.16)));
    my.set(Math.max(-4, Math.min(4, dy * 0.16)));
  };

  const reset = () => {
    mx.set(0);
    my.set(0);
  };

  return (
    <motion.button
      ref={ref}
      type={type}
      disabled={disabled}
      onClick={onClick}
      onMouseMove={handleMove}
      onMouseLeave={reset}
      whileTap={reduced ? undefined : { scale: 0.97 }}
      style={reduced ? undefined : { x: sx, y: sy }}
      className={className}
    >
      {children}
    </motion.button>
  );
}

/* 4. TAB PILL GLIDE — shared-layout gliding pill indicator */
export function TabPillGlide<T extends string>({
  items,
  activeId,
  onChange,
  layoutId = "haven-tab-pill",
  size = "md",
  fullWidth = false,
  className = "",
  reducedMotion,
}: {
  items: { id: T; label: string; icon?: React.ReactNode; badge?: number }[];
  activeId: T;
  onChange: (id: T) => void;
  layoutId?: string;
  size?: "sm" | "md";
  fullWidth?: boolean;
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  const padCls = size === "sm" ? "px-2.5 py-1 text-xs" : "px-3 py-1.5 text-sm";
  return (
    <div
      role="tablist"
      className={`${fullWidth ? "flex w-full" : "inline-flex"} items-center gap-1 rounded-xl border border-[var(--haven-border)] bg-[var(--haven-surface)] p-1 ${className}`}
    >
      {items.map((item) => {
        const active = item.id === activeId;
        return (
          <button
            key={item.id}
            role="tab"
            type="button"
            aria-selected={active}
            onClick={() => onChange(item.id)}
            className={`relative inline-flex ${fullWidth ? "flex-1 justify-center" : ""} items-center gap-1.5 rounded-lg ${padCls} font-medium transition-colors cursor-pointer ${
              active
                ? "text-[var(--haven-accent)]"
                : "text-[var(--haven-muted)] hover:text-[var(--haven-text)]"
            }`}
          >
            {active && (
              <motion.span
                layoutId={reduced ? undefined : layoutId}
                transition={SPRING_SNAPPY}
                className="absolute inset-0 rounded-lg bg-[var(--haven-accent-soft)] border border-[var(--haven-accent-border)]"
              />
            )}
            <span className="relative z-10 inline-flex items-center gap-1.5 whitespace-nowrap">
              {item.icon}
              {item.label}
              {item.badge !== undefined && item.badge > 0 && (
                <span className="ml-0.5 rounded-full bg-[var(--haven-accent-soft)] px-1.5 py-0.2 text-[10px] font-semibold text-[var(--haven-accent)]">
                  {item.badge}
                </span>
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
          exit={reduced ? { opacity: 0 } : { opacity: 0 }}
          transition={{ duration: 0.16 }}
        >
          {skeleton}
        </motion.div>
      ) : (
        <motion.div
          key="content"
          initial={reduced ? { opacity: 0 } : { opacity: 0, y: 4 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.22, ease: "easeOut" }}
        >
          {children}
        </motion.div>
      )}
    </AnimatePresence>
  );
}

/* 6. BUTTON TO PROGRESS — morphs button -> live progress bar -> success checkmark */
export type ProgressButtonState = "idle" | "running" | "done";

export function ButtonToProgress({
  state,
  progress = 0,
  idleLabel,
  runningLabel,
  doneLabel = "Done",
  onClick,
  icon,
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
  className?: string;
  reducedMotion?: boolean;
}) {
  const reduced = useReducedMotionPref(reducedMotion);
  return (
    <motion.button
      type="button"
      layout={!reduced}
      disabled={state === "running"}
      onClick={onClick}
      transition={SPRING_GENTLE}
      className={`relative overflow-hidden inline-flex items-center justify-center gap-2 rounded-lg px-3.5 py-2 text-xs font-semibold transition-colors cursor-pointer ${
        state === "done"
          ? "bg-[var(--haven-accent-soft)] text-[var(--haven-accent)] border border-[var(--haven-accent-border)]"
          : state === "running"
          ? "bg-[var(--haven-surface-elevated)] text-[var(--haven-text)] border border-[var(--haven-accent-border)] min-w-[140px]"
          : "bg-[var(--haven-accent)] hover:bg-[var(--haven-accent-strong)] text-[var(--haven-accent-ink)] border border-transparent"
      } ${className}`}
    >
      {state === "running" && (
        <motion.span
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 left-0 bg-[var(--haven-accent-soft)]"
          initial={{ width: "0%" }}
          animate={{ width: `${Math.max(8, Math.min(100, progress))}%` }}
          transition={{ duration: 0.25 }}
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
            <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--haven-accent)]" />
            {runningLabel ?? `${Math.round(progress)}%`}
          </>
        )}
        {state === "done" && (
          <>
            <Check className="h-3.5 w-3.5 text-[var(--haven-accent)]" />
            {doneLabel}
          </>
        )}
      </span>
    </motion.button>
  );
}

/* 7. ORIGIN-AWARE MENU — opens directly from trigger click coordinates */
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
            initial={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.86, y: -4 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.9, y: -4 }}
            transition={{ duration: 0.16, ease: "easeOut" }}
            style={{ transformOrigin: origin }}
            className="absolute right-0 z-40 mt-1.5 min-w-[190px] rounded-xl border border-[var(--haven-border)] bg-[var(--haven-surface-elevated)] p-1.5 shadow-xl shadow-black/40"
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
                className={`flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs font-medium transition-colors cursor-pointer ${
                  item.danger
                    ? "text-rose-400 hover:bg-rose-500/15"
                    : "text-[var(--haven-text)] hover:bg-white/5"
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

/* 8. SEARCH EXPAND — compact icon button gliding open into a focused search bar */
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
    <motion.div
      layout={!reduced}
      transition={SPRING_SNAPPY}
      className={`inline-flex items-center overflow-hidden rounded-xl border border-[var(--haven-border)] bg-[var(--haven-surface)] transition-colors ${
        isOpen ? "w-64 px-2.5 py-1.5 border-[var(--haven-accent-border)]" : "w-9 h-9 justify-center hover:border-[var(--haven-accent-border)]"
      }`}
    >
      <button
        type="button"
        aria-label="Suche öffnen"
        onClick={() => {
          setExpanded(true);
          setTimeout(() => inputRef.current?.focus(), 60);
        }}
        className="text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer shrink-0"
      >
        <Search className="h-4 w-4" />
      </button>
      {isOpen && (
        <input
          ref={inputRef}
          type="search"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onBlur={() => {
            if (!value) setExpanded(false);
          }}
          placeholder={placeholder}
          className="ml-2 w-full bg-transparent text-xs text-[var(--haven-text)] placeholder:text-[var(--haven-muted)] focus:outline-none"
        />
      )}
      {value && (
        <button
          type="button"
          aria-label="Suche leeren"
          onClick={() => {
            onChange("");
            setExpanded(false);
          }}
          className="ml-1 text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      )}
    </motion.div>
  );
}

/* 9. VELOCITY TILT — subtle pointer-velocity 3D card tilt */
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
    rx.set(-py * 5.5);
    ry.set(px * 5.5);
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
