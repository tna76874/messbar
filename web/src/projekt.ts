// Tables read from project files or collected point by point: parsing
// (WebAssembly, crates/messbar-import), CSV and axis selection. No DOM.

import { istMessung, leseMessung } from "./sammlung/messung.ts";

export interface Spalte {
  name: string;
  symbol: string;
  unit: string;
  /** null: no value in this row */
  values: (number | null)[];
}

export interface Datensatz {
  name: string;
  columns: Spalte[];
  /** Graphs of the original file, column indices. */
  plots: { x: number; y: number[] }[];
}

export interface Projekt {
  format: "document" | "cassylab" | "messbar";
  datasets: Datensatz[];
  active: number;
  notes: string[];
}

let wasm: Promise<{ read_project(data: Uint8Array): string }> | undefined;

export async function leseProjekt(data: Uint8Array): Promise<Projekt> {
  if (istMessung(data)) return leseMessung(new TextDecoder().decode(data));
  wasm ??= import("./wasm/messbar_wasm.js").then(async (m) => {
    await m.default();
    return m as unknown as { read_project(data: Uint8Array): string };
  });
  return JSON.parse((await wasm).read_project(data)) as Projekt;
}

export const spaltenTitel = (c: Spalte) => (c.unit ? `${c.name} (${c.unit})` : c.name || c.symbol);

/** Columns that can be plotted over column `x`: same number of rows. */
export function passendeSpalten(d: Datensatz, x: number): number[] {
  const n = d.columns[x]?.values.length;
  return d.columns.flatMap((c, i) => (i !== x && c.values.length === n ? [i] : []));
}

/** Lines of the original for this x column, otherwise everything that fits. */
export function startAuswahl(d: Datensatz, x: number): number[] {
  const passend = passendeSpalten(d, x);
  const original = d.plots.filter((p) => p.x === x).flatMap((p) => p.y).filter((y) => passend.includes(y));
  return original.length ? original : passend;
}

/** Columns with the same unit share a diagram. */
export function gruppen(d: Datensatz, y: number[]): number[][] {
  const g = new Map<string, number[]>();
  for (const i of y) {
    // Without a unit the scales have nothing in common.
    const key = d.columns[i].unit || `#${i}`;
    g.set(key, [...(g.get(key) ?? []), i]);
  }
  return [...g.values()];
}

export function tabelleCsv(columns: Spalte[], german: boolean): string {
  const sep = german ? ";" : ",";
  const esc = (s: string) => (/["\n]/.test(s) || s.includes(sep) ? `"${s.replaceAll('"', '""')}"` : s);
  const num = (v: number | null | undefined) => (v == null ? "" : german ? String(v).replace(".", ",") : String(v));
  const rows = Math.max(0, ...columns.map((c) => c.values.length));
  const lines = [columns.map((c) => esc(spaltenTitel(c))).join(sep)];
  for (let r = 0; r < rows; r++) lines.push(columns.map((c) => num(c.values[r])).join(sep));
  return lines.join("\n") + "\n";
}
