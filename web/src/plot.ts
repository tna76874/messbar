// Minimal, dependency-free line plot on a canvas. Large series are reduced
// to min/max per pixel column, so hours of data stay smooth.

import type { Series } from "./data.ts";

export interface PlotOptions {
  color: string;
  unit: string;
  /** show only the last `window` seconds (0 = all) */
  window: number;
}

function niceStep(span: number, target: number): number {
  const raw = span / Math.max(target, 1);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const n = raw / mag;
  return (n < 1.5 ? 1 : n < 3.5 ? 2 : n < 7.5 ? 5 : 10) * mag;
}

function fmt(x: number, step: number): string {
  const digits = Math.max(0, -Math.floor(Math.log10(step)));
  return x.toFixed(Math.min(digits, 6)).replace(".", ",");
}

export function drawPlot(canvas: HTMLCanvasElement, s: Series, opt: PlotOptions) {
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }
  const g = canvas.getContext("2d")!;
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);

  const css = getComputedStyle(canvas);
  const fg = css.getPropertyValue("--fg-muted") || "#666";
  const grid = css.getPropertyValue("--grid") || "#ddd";
  const left = 64, right = 12, top = 10, bottom = 26;
  const pw = w - left - right, ph = h - top - bottom;
  if (pw <= 10 || ph <= 10) return;

  const n = s.t.length;
  const tEnd = n ? s.t[n - 1] : 0;
  let tMin = opt.window > 0 ? Math.max(0, tEnd - opt.window) : 0;
  let tMax = Math.max(tEnd, tMin + (opt.window || 10));
  // first visible index (binary search)
  let lo = 0, hi = n;
  while (lo < hi) {
    const m = (lo + hi) >> 1;
    if (s.t[m] < tMin) lo = m + 1;
    else hi = m;
  }
  const first = lo;

  let vMin = Infinity, vMax = -Infinity;
  for (let i = first; i < n; i++) {
    const v = s.v[i];
    if (v < vMin) vMin = v;
    if (v > vMax) vMax = v;
  }
  if (!isFinite(vMin)) {
    vMin = 0;
    vMax = 1;
  }
  if (vMax - vMin < 1e-9) {
    const c = vMin;
    vMin = c - Math.max(Math.abs(c) * 0.01, 0.5);
    vMax = c + Math.max(Math.abs(c) * 0.01, 0.5);
  }
  const pad = (vMax - vMin) * 0.08;
  vMin -= pad;
  vMax += pad;

  const x = (t: number) => left + ((t - tMin) / (tMax - tMin)) * pw;
  const y = (v: number) => top + (1 - (v - vMin) / (vMax - vMin)) * ph;

  // grid + labels
  g.font = "12px system-ui, sans-serif";
  g.fillStyle = fg;
  g.strokeStyle = grid;
  g.lineWidth = 1;
  const vs = niceStep(vMax - vMin, ph / 40);
  g.textAlign = "right";
  g.textBaseline = "middle";
  for (let v = Math.ceil(vMin / vs) * vs; v <= vMax; v += vs) {
    const yy = Math.round(y(v)) + 0.5;
    g.beginPath();
    g.moveTo(left, yy);
    g.lineTo(left + pw, yy);
    g.stroke();
    g.fillText(fmt(v, vs), left - 6, yy);
  }
  const ts = niceStep(tMax - tMin, pw / 90);
  g.textAlign = "center";
  g.textBaseline = "top";
  for (let t = Math.ceil(tMin / ts) * ts; t <= tMax; t += ts) {
    const xx = Math.round(x(t)) + 0.5;
    g.beginPath();
    g.moveTo(xx, top);
    g.lineTo(xx, top + ph);
    g.stroke();
    g.fillText(fmt(t, ts) + " s", xx, top + ph + 6);
  }

  // data
  g.save();
  g.beginPath();
  g.rect(left, top, pw, ph);
  g.clip();
  g.strokeStyle = opt.color;
  g.lineWidth = 2;
  g.lineJoin = "round";
  g.beginPath();
  const visible = n - first;
  if (visible > pw * 2) {
    // min/max per pixel column
    let col = -1, cMin = 0, cMax = 0;
    const flush = () => {
      if (col < 0) return;
      g.lineTo(left + col, y(cMin));
      g.lineTo(left + col, y(cMax));
    };
    g.moveTo(x(s.t[first]), y(s.v[first]));
    for (let i = first; i < n; i++) {
      const c = Math.floor(x(s.t[i]) - left);
      if (c !== col) {
        flush();
        col = c;
        cMin = cMax = s.v[i];
      } else {
        if (s.v[i] < cMin) cMin = s.v[i];
        if (s.v[i] > cMax) cMax = s.v[i];
      }
    }
    flush();
  } else {
    for (let i = first; i < n; i++) {
      const xx = x(s.t[i]), yy = y(s.v[i]);
      if (i === first) g.moveTo(xx, yy);
      else g.lineTo(xx, yy);
    }
    if (visible === 1) g.arc(x(s.t[first]), y(s.v[first]), 2, 0, 2 * Math.PI);
  }
  g.stroke();
  g.restore();
}

export interface XYSeries {
  color: string;
  x: (number | null)[];
  y: (number | null)[];
}

/** Any quantity over any other. Few values are drawn as points, gaps stay gaps. */
export function drawXY(canvas: HTMLCanvasElement, series: XYSeries[], opt: { xUnit: string; points?: boolean }) {
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth, h = canvas.clientHeight;
  canvas.width = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  const g = canvas.getContext("2d")!;
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  const css = getComputedStyle(canvas);
  const fg = css.getPropertyValue("--fg-muted") || "#666";
  const grid = css.getPropertyValue("--grid") || "#ddd";
  const left = 64, right = 16, top = 10, bottom = 26;
  const pw = w - left - right, ph = h - top - bottom;
  if (pw <= 10 || ph <= 10) return;

  const span = (get: (s: XYSeries) => (number | null)[], other: (s: XYSeries) => (number | null)[]) => {
    let lo = Infinity, hi = -Infinity;
    for (const s of series) {
      const a = get(s), b = other(s);
      for (let i = 0; i < a.length; i++) {
        const v = a[i];
        if (v == null || b[i] == null) continue;
        if (v < lo) lo = v;
        if (v > hi) hi = v;
      }
    }
    if (!isFinite(lo)) return [0, 1];
    const pad = hi > lo ? (hi - lo) * 0.05 : Math.max(Math.abs(lo) * 0.01, 0.5);
    return [lo - pad, hi + pad];
  };
  const [x0, x1] = span((s) => s.x, (s) => s.y);
  const [y0, y1] = span((s) => s.y, (s) => s.x);
  const px = (v: number) => left + ((v - x0) / (x1 - x0)) * pw;
  const py = (v: number) => top + (1 - (v - y0) / (y1 - y0)) * ph;

  g.font = "12px system-ui, sans-serif";
  g.fillStyle = fg;
  g.strokeStyle = grid;
  g.lineWidth = 1;
  g.textAlign = "right";
  g.textBaseline = "middle";
  const ys = niceStep(y1 - y0, ph / 40);
  for (let k = Math.ceil(y0 / ys); k * ys <= y1; k++) {
    const yy = Math.round(py(k * ys)) + 0.5;
    g.beginPath();
    g.moveTo(left, yy);
    g.lineTo(left + pw, yy);
    g.stroke();
    g.fillText(fmtAxis(k * ys, ys), left - 6, yy);
  }
  g.textAlign = "center";
  g.textBaseline = "top";
  const xs = niceStep(x1 - x0, pw / 90);
  for (let k = Math.ceil(x0 / xs); k * xs <= x1; k++) {
    const xx = Math.round(px(k * xs)) + 0.5;
    g.beginPath();
    g.moveTo(xx, top);
    g.lineTo(xx, top + ph);
    g.stroke();
    g.fillText(fmtAxis(k * xs, xs) + (opt.xUnit ? ` ${opt.xUnit}` : ""), xx, top + ph + 6);
  }

  for (const s of series) {
    g.strokeStyle = g.fillStyle = s.color;
    g.lineWidth = 2;
    g.lineJoin = "round";
    const n = Math.min(s.x.length, s.y.length);
    if (!opt.points) {
      g.beginPath();
      let pen = false;
      for (let i = 0; i < n; i++) {
        const x = s.x[i], y = s.y[i];
        if (x == null || y == null) {
          pen = false;
          continue;
        }
        if (pen) g.lineTo(px(x), py(y));
        else g.moveTo(px(x), py(y));
        pen = true;
      }
      g.stroke();
    }
    if (opt.points || n <= 60) {
      for (let i = 0; i < n; i++) {
        const x = s.x[i], y = s.y[i];
        if (x == null || y == null) continue;
        g.beginPath();
        g.arc(px(x), py(y), opt.points ? 5 : 3, 0, 2 * Math.PI);
        g.fill();
      }
    }
  }
}

/** Large and tiny values as powers of ten. */
function fmtAxis(v: number, step: number): string {
  const a = Math.abs(v);
  if (a >= 1e6 || (a > 0 && step < 1e-4)) return v.toExponential(1).replace(".", ",");
  return fmt(v, step);
}
