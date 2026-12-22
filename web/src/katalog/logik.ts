// Matching of experiments, devices and original files. No DOM, tested in
// test/katalog.test.ts.

import type { ChannelInfo } from "../types.ts";
import type { PaketEintrag } from "./paket.ts";
import type { Groesse, Versuch } from "./versuche.ts";

/** Sample file of a loaded package. */
export type Original = Omit<PaketEintrag, "ab" | "laenge"> & { paket: string };

const GLEICH: Record<string, string> = {
  c: "°c", "deg c": "°c", degc: "°c", lux: "lx", klux: "klx", "m/s^2": "m/s²", "m/s/s": "m/s²", "mw/m^2": "mw/m²", "w/m^2": "w/m²",
  "mm hg": "mmhg", mm_hg: "mmhg", volts: "v", amps: "a", newton: "n", bpm: "1/min", "ct/min": "1/min", "l/s": "l/s",
};

/** Same unit, same text: `lux` = `lx`, `µ` (two code points), `(C)` = `°C`. */
export function normEinheit(u: string): string {
  const raw = u.trim().replace(/^\((.*)\)$/, "$1").replaceAll("μ", "µ");
  // mT/MT, mW/MW: the case of the prefix matters, that of the rest does not.
  const s = raw.replace(/^M(?=[A-Z])/, "mega").toLowerCase();
  return GLEICH[s] ?? s;
}

export function passt(g: Groesse, c: ChannelInfo): boolean {
  if (g.kanal && !g.kanal.test(c.name)) return false;
  return g.einheiten.some((e) => normEinheit(e) === normEinheit(c.unit));
}

/**
 * One channel per quantity, in order; `null` where nothing fits. Channels
 * that exclude each other are not combined.
 */
export function waehleKanaele(v: Versuch, channels: ChannelInfo[]): (ChannelInfo | null)[] {
  let best: (ChannelInfo | null)[] = v.groessen.map(() => null);
  let bestScore = -1;
  const versuch = (i: number, chosen: (ChannelInfo | null)[]) => {
    if (i === v.groessen.length) {
      // As many as possible, then those the device suggests itself.
      const score = chosen.reduce((s, c) => s + (c ? 100 + (c.default_enabled ? 1 : 0) : 0), 0);
      if (score > bestScore) {
        bestScore = score;
        best = [...chosen];
      }
      return;
    }
    for (const c of channels) {
      if (!passt(v.groessen[i], c)) continue;
      if (chosen.some((o) => o && (o.number === c.number || o.exclusive_with.includes(c.number) || c.exclusive_with.includes(o.number)))) continue;
      versuch(i + 1, [...chosen, c]);
    }
    versuch(i + 1, [...chosen, null]);
  };
  versuch(0, []);
  return best;
}

export function originaleZu(v: Versuch, alle: Original[]): Original[] {
  return alle
    .filter((o) => o.versuche.includes(v.id))
    .sort((a, b) => a.von.localeCompare(b.von) || a.titel.localeCompare(b.titel, "de"));
}

const falten = (s: string) => s.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replaceAll("ß", "ss");

/** Every word of the query occurs somewhere. */
export function sucheTrifft(query: string, ...texte: string[]): boolean {
  const t = falten(texte.join(" "));
  return falten(query).split(/\s+/).filter(Boolean).every((w) => t.includes(w));
}

/** German or English decimal number; `null` if it is none. */
export function zahl(s: string): number | null {
  const t = s.trim().replace(",", ".");
  if (!/^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i.test(t)) return null;
  return Number(t);
}

/** Mean of the readings within the last `fenster` seconds. */
export function mittelwert(t: number[], v: number[], fenster: number): number | null {
  if (!t.length) return null;
  const ab = t[t.length - 1] - fenster;
  let n = 0, sum = 0;
  for (let i = t.length - 1; i >= 0 && t[i] >= ab; i--) {
    sum += v[i];
    n++;
  }
  return sum / n;
}

export function dauerText(s: number): string {
  if (s >= 7200) return `${Math.round(s / 3600)} Stunden`;
  if (s >= 120) return `${Math.round(s / 60)} Minuten`;
  return `${Math.round(s)} Sekunden`;
}
