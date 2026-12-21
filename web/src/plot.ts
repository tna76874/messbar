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
