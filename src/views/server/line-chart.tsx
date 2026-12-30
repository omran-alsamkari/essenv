import { useEffect, useRef, useState } from "react";

const HEIGHT = 160;
const PAD = { top: 8, right: 12, bottom: 20, left: 56 };

export type Point = { t: number; v: number };

/**
 * One measure over the last minutes: a 2px line over a light area, hairline grid, a dot on the newest
 * value, and a crosshair with the value under the mouse. Single series, so no legend (the card title
 * names it). Colors are theme tokens; text uses text tokens.
 */
export function LineChart({
  points,
  windowMs,
  now,
  format,
  minMax,
  label,
  live,
}: {
  points: Point[];
  /** Width of the time axis, e.g. five minutes. */
  windowMs: number;
  /** Right edge of the time axis. */
  now: number;
  format: (v: number) => string;
  /** The y axis goes at least this high (e.g. 5 % CPU), so a quiet server is not drawn as a wall. */
  minMax: number;
  /** For screen readers. */
  label: string;
  /** Mark the newest value with a dot (only while the server runs). */
  live: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [hover, setHover] = useState<number | null>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setWidth(Math.floor(e.contentRect.width)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const plotW = Math.max(0, width - PAD.left - PAD.right);
  const plotH = HEIGHT - PAD.top - PAD.bottom;
  const max = niceMax(Math.max(minMax, ...points.map((p) => p.v)));
  const start = now - windowMs;
  const x = (t: number) => PAD.left + ((t - start) / windowMs) * plotW;
  const y = (v: number) => PAD.top + plotH - (v / max) * plotH;
  const visible = points.filter((p) => p.t >= start);

  const line = visible.map((p, i) => `${i ? "L" : "M"}${x(p.t).toFixed(1)},${y(p.v).toFixed(1)}`).join("");
  const area = visible.length
    ? `${line}L${x(visible[visible.length - 1].t).toFixed(1)},${y(0)}L${x(visible[0].t).toFixed(1)},${y(0)}Z`
    : "";
  const last = visible[visible.length - 1];
  const ticks = [0, max / 2, max];
  const hovered = hover !== null ? visible[hover] : undefined;

  const onMove = (e: React.PointerEvent<SVGRectElement>) => {
    if (!visible.length) return;
    const box = e.currentTarget.getBoundingClientRect();
    const t = start + ((e.clientX - box.left) / box.width) * windowMs;
    let best = 0;
    visible.forEach((p, i) => {
      if (Math.abs(p.t - t) < Math.abs(visible[best].t - t)) best = i;
    });
    setHover(best);
  };

  return (
    <div ref={ref} className="relative h-40 w-full">
      {width > 0 && (
        <svg width={width} height={HEIGHT} role="img" aria-label={label} className="block">
          {ticks.map((v) => (
            <g key={v}>
              <line x1={PAD.left} x2={PAD.left + plotW} y1={y(v)} y2={y(v)} className="stroke-border" strokeWidth={1} />
              <text x={PAD.left - 8} y={y(v)} dy="0.32em" textAnchor="end" className="fill-muted-foreground text-[11px]">
                {format(v)}
              </text>
            </g>
          ))}
          {timeTicks(windowMs).map((m) => {
            const t = now - m * 60_000;
            if (t < start) return null;
            return (
              <text key={m} x={x(t)} y={HEIGHT - 4} textAnchor={m === 0 ? "end" : "middle"} className="fill-muted-foreground text-[11px]">
                {m === 0 ? "now" : m % 60 === 0 ? `-${m / 60}h` : `-${m}m`}
              </text>
            );
          })}
          {area && <path d={area} className="fill-primary/10" />}
          {line && <path d={line} fill="none" className="stroke-primary" strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />}
          {live && last && <circle cx={x(last.t)} cy={y(last.v)} r={4} className="fill-primary stroke-card" strokeWidth={2} />}
          {hovered && (
            <g>
              <line x1={x(hovered.t)} x2={x(hovered.t)} y1={PAD.top} y2={PAD.top + plotH} className="stroke-muted-foreground" strokeWidth={1} />
              <circle cx={x(hovered.t)} cy={y(hovered.v)} r={4} className="fill-primary stroke-card" strokeWidth={2} />
            </g>
          )}
          {/* Hit area: the whole plot, larger than the line. */}
          <rect
            x={PAD.left}
            y={PAD.top}
            width={plotW}
            height={plotH}
            fill="transparent"
            onPointerMove={onMove}
            onPointerLeave={() => setHover(null)}
          />
        </svg>
      )}
      {hovered && (
        <div
          className="pointer-events-none absolute top-0 w-30 rounded-md border bg-popover px-2 py-1 text-xs text-popover-foreground shadow-sm"
          style={{
            left: Math.min(Math.max(x(hovered.t) - 60, PAD.left), width - 120),
          }}
        >
          <div className="font-medium tabular-nums">{format(hovered.v)}</div>
          <div className="text-muted-foreground tabular-nums">{new Date(hovered.t).toLocaleTimeString()}</div>
        </div>
      )}
    </div>
  );
}

/** Minutes before now that get a label: every minute of five, every 15 of an hour. */
function timeTicks(windowMs: number) {
  const total = Math.round(windowMs / 60_000);
  const step = total <= 5 ? 1 : total <= 30 ? 5 : 15;
  const out: number[] = [];
  for (let m = total; m >= 0; m -= step) out.push(m);
  return out;
}

/** 1, 2, 2.5 or 5 times a power of ten, at or above `v`. */
function niceMax(v: number) {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  return ([1, 2, 2.5, 5, 10].find((m) => m * p >= v) ?? 10) * p;
}
