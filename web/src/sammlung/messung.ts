// Messbar's own file format (`.messbar`): JSON with the tables of a recording.
// Version 1. Unknown fields are ignored; a higher version is refused. No DOM.

import type { DataSet } from "../data.ts";
import type { Datensatz, Projekt, Spalte } from "../projekt.ts";

const FORMAT = "messbar-messung";
const VERSION = 1;

export interface MessungDatei {
  format: typeof FORMAT;
  version: number;
  titel: string;
  /** Catalogue id of the experiment, if it was a guided one. */
  versuch?: string;
  geraet?: string;
  /** ISO time of saving. */
  gespeichert: string;
  datensaetze: Datensatz[];
}

/** Table with one time column, as in the CSV export. */
export function tabelleAus(data: DataSet): Datensatz {
  const n = data.rows;
  const erste = data.channels.map((c) => data.series.get(c.number)!);
  const zeit = Array.from({ length: n }, (_, r) => {
    const t = erste.find((s) => r < s.t.length)?.t[r] ?? 0;
    return Math.round(t * 1e9) / 1e9;
  });
  const columns: Spalte[] = [
    { name: "Zeit", symbol: "t", unit: "s", values: zeit },
    ...data.channels.map((c, i) => ({ name: c.name, symbol: "", unit: c.unit, values: Array.from({ length: n }, (_, r) => endlich(erste[i].v[r])) })),
  ];
  return { name: "Messung", columns, plots: [{ x: 0, y: data.channels.map((_, i) => i + 1) }] };
}

const endlich = (x: number | undefined) => (x !== undefined && Number.isFinite(x) ? x : null);

export function schreibeMessung(titel: string, d: Datensatz, mehr: { versuch?: string; geraet?: string }, jetzt = new Date()): Blob {
  const m: MessungDatei = { format: FORMAT, version: VERSION, titel, ...mehr, gespeichert: jetzt.toISOString(), datensaetze: [d] };
  return new Blob([JSON.stringify(m)], { type: "application/json" });
}

export const istMessung = (b: Uint8Array) => b.find((c) => c > 32) === 0x7b; // "{"

/** Files are exchanged between people: check everything that gets used. */
export function leseMessung(text: string): Projekt {
  const falsch = () => new Error("Diese Datei ist keine Messbar-Messung oder beschädigt.");
  let m: Partial<MessungDatei>;
  try {
    m = JSON.parse(text);
  } catch {
    throw falsch();
  }
  if (m?.format !== FORMAT || typeof m.version !== "number") throw falsch();
  if (m.version > VERSION) throw new Error("Diese Datei stammt aus einer neueren Version von Messbar. Bitte Messbar aktualisieren.");
  if (!Array.isArray(m.datensaetze)) throw falsch();
  const str = (x: unknown) => (typeof x === "string" ? x : "");
  const datasets = m.datensaetze.map((d): Datensatz => {
    if (!Array.isArray(d?.columns)) throw falsch();
    const columns = d.columns.map((c): Spalte => {
      if (!Array.isArray(c?.values)) throw falsch();
      return { name: str(c.name), symbol: str(c.symbol), unit: str(c.unit), values: c.values.map((v) => (typeof v === "number" ? endlich(v) : null)) };
    });
    const ok = (i: unknown): i is number => Number.isInteger(i) && (i as number) >= 0 && (i as number) < columns.length;
    const plots = (Array.isArray(d.plots) ? d.plots : []).filter((p) => ok(p?.x) && Array.isArray(p.y)).map((p) => ({ x: p.x, y: p.y.filter(ok) }));
    return { name: str(d.name), columns, plots };
  });
  const wann = new Date(str(m.gespeichert));
  const notes = [str(m.geraet) && `Gerät: ${str(m.geraet)}`, Number.isNaN(wann.getTime()) ? "" : `Gespeichert: ${zeitText(wann.getTime())}`].filter(Boolean);
  return { format: "messbar", datasets, active: 0, notes };
}

export const zeitText = (ms: number) => new Date(ms).toLocaleString("de-DE", { day: "2-digit", month: "2-digit", year: "numeric", hour: "2-digit", minute: "2-digit" });

export function groesseText(b: number): string {
  if (b < 1000) return `${b} Byte`;
  if (b < 1e6) return `${Math.round(b / 1000)} kB`;
  return `${(b / 1e6).toFixed(1).replace(".", ",")} MB`;
}

/** Name for a downloaded file. */
export const dateiName = (s: string) => s.replace(/[^\wäöüÄÖÜß.()-]+/g, "_").replace(/^[._]+|_+$/g, "").slice(0, 100) || "messung";
