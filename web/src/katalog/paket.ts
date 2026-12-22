// Catalogue packages: sample files the user loads once into the library, for
// use without internet.
//
// Messbar ships no package. Layout: "MESSBARKATALOG1\n", length of the index
// (uint32, little-endian), index as JSON, then the files.

export interface PaketEintrag {
  id: string;
  von: "LD" | "Vernier" | "Eigene";
  titel: string;
  reihe: string;
  /** Description and file at the vendor, if known. */
  seite?: string;
  url?: string;
  /** Catalogue entries this file belongs to. */
  versuche: string[];
  /** Position after the index, and length in bytes. */
  ab: number;
  laenge: number;
}

export interface Paket {
  name: string;
  eintraege: PaketEintrag[];
  /** The files, without header and index. */
  dateien: Blob;
}

const KENNUNG = "MESSBARKATALOG1\n";
const FALSCH = "Das ist kein Messbar-Katalog. Gesucht ist eine Datei mit der Endung .mbkatalog.";

export async function lesePaket(name: string, datei: Blob): Promise<Paket> {
  const kopf = KENNUNG.length + 4;
  const start = await datei.slice(0, kopf).arrayBuffer();
  if (start.byteLength < kopf || new TextDecoder().decode(start.slice(0, KENNUNG.length)) !== KENNUNG) throw new Error(FALSCH);
  const laenge = new DataView(start).getUint32(KENNUNG.length, true);
  if (kopf + laenge > datei.size) throw new Error("Der Katalog ist unvollständig. Bitte noch einmal herunterladen.");
  const eintraege = JSON.parse(await datei.slice(kopf, kopf + laenge).text()) as PaketEintrag[];
  const dateien = datei.slice(kopf + laenge);
  const ok = (e: PaketEintrag) =>
    typeof e.id === "string" && typeof e.titel === "string" && Array.isArray(e.versuche) &&
    ["LD", "Vernier", "Eigene"].includes(e.von) && e.ab >= 0 && e.laenge > 0;
  if (!Array.isArray(eintraege) || !eintraege.every(ok)) throw new Error(FALSCH);
  if (eintraege.some((e) => e.ab + e.laenge > dateien.size)) throw new Error("Der Katalog ist unvollständig. Bitte noch einmal herunterladen.");
  // A link goes into the page: accept web addresses only.
  for (const e of eintraege) {
    if (e.seite && !/^https:\/\//.test(e.seite)) delete e.seite;
    if (e.url && !/^https:\/\//.test(e.url)) delete e.url;
  }
  return { name, eintraege, dateien };
}

export const dateiAus = (p: Paket, e: PaketEintrag) => p.dateien.slice(e.ab, e.ab + e.laenge).arrayBuffer();
