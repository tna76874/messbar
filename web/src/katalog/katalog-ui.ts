// The catalogue: search, filter by subject, one card per experiment.

import { el, toast } from "../dom.ts";
import type { Connected } from "../types.ts";
import { type Original, sucheTrifft, waehleKanaele } from "./logik.ts";
import type { Ablage } from "../sammlung/ablage.ts";
import { dateiAus, lesePaket, type Paket } from "./paket.ts";
import { type Fach, VERSUCHE, type Versuch } from "./versuche.ts";

/** Packages of the library, read once each. */
export class Beispiele {
  private gelesen = new Map<string, Promise<Paket | null>>();

  constructor(private ablage: Ablage) {}

  private async pakete(): Promise<[string, Paket][]> {
    const liste = await this.ablage.liste().catch(() => []);
    const out: [string, Paket][] = [];
    for (const { id, name } of liste.filter((e) => e.kind === "katalog")) {
      let p = this.gelesen.get(id);
      if (!p) {
        p = this.ablage.lade(id).then((b) => lesePaket(name, b)).catch((e) => {
          console.warn(name, e);
          this.gelesen.delete(id);
          return null;
        });
        this.gelesen.set(id, p);
      }
      const paket = await p;
      if (paket) out.push([id, paket]);
    }
    return out;
  }

  /** All sample files; the same file in two packages counts once. */
  async alle(): Promise<Original[]> {
    const alle = new Map<string, Original>();
    for (const [paket, p] of await this.pakete())
      for (const { ab: _ab, laenge: _laenge, ...e } of p.eintraege) if (!alle.has(e.id)) alle.set(e.id, { ...e, paket });
    return [...alle.values()];
  }

  async lade(o: Original): Promise<ArrayBuffer> {
    const p = await this.gelesen.get(o.paket);
    const e = p?.eintraege.find((e) => e.id === o.id);
    if (!p || !e) throw new Error("Der Katalog mit dieser Datei wurde entfernt.");
    return dateiAus(p, e);
  }
}

const HERSTELLER = { LD: "LD Didactic", Vernier: "Vernier", Eigene: "eigene Datei" };

export function originalListe(liste: Original[], oeffnen: (o: Original) => void): HTMLElement {
  return el("ul", { className: "originale" },
    ...liste.map((o) =>
      el("li", {},
        el("button", { textContent: "Ansehen", onclick: () => oeffnen(o) }),
        el("span", { textContent: o.titel }),
        el("small", { textContent: `${HERSTELLER[o.von]} · ${o.reihe}` }),
        o.seite && el("a", { href: o.seite, target: "_blank", rel: "noopener", textContent: "Beschreibung beim Hersteller" }),
        o.url && el("a", { href: o.url, target: "_blank", rel: "noopener", textContent: "Originaldatei" }),
      ),
    ),
  );
}

const messbar = (v: Versuch) => v.messung.art !== "ansehen";
const FAECHER: Fach[] = ["Physik", "Chemie", "Biologie", "Technik"];

export class Katalog {
  readonly root = el("div");
  private liste = el("div");
  private paketZeile = el("div", { className: "knoepfe paket" });
  private filter = el("div", { className: "filter" });
  private suche = el("input", { type: "search", placeholder: "Suchen, z. B. Pendel, Titration, Temperatur", ariaLabel: "Versuche suchen" });
  private fach: Fach | null = null;
  private nurMessbar = false;
  private device: Connected | null = null;
  private key = "";
  private alle: Original[] = [];

  constructor(
    private ablage: Ablage,
    private beispiele: Beispiele,
    private waehle: (v: Versuch) => void,
    private oeffne: (o: Original) => void,
  ) {
    this.suche.addEventListener("input", () => this.zeichne());
    this.root.append(
      el("h1", { textContent: "Versuche" }),
      el("p", { className: "hint", textContent: "Versuch auswählen, Gerät anschließen, messen. Alle Einstellungen macht Messbar." }),
      this.filter,
      this.liste,
      this.paketZeile,
    );
    this.zeichne();
    void this.geaendert();
  }

  /** The library changed. */
  async geaendert() {
    this.alle = await this.beispiele.alle();
    this.zeichne();
    this.zeichnePaket();
  }

  private zeichnePaket() {
    const eingabe = el("input", {
      id: "katalog-datei", type: "file", accept: ".mbkatalog", hidden: true,
      onchange: () => {
        const f = eingabe.files?.[0];
        if (f) void this.ladeKatalog(f);
        eingabe.value = "";
      },
    });
    this.paketZeile.replaceChildren(
      eingabe,
      el("button", { textContent: this.alle.length ? "Weiteren Katalog laden" : "Katalog laden", onclick: () => eingabe.click() }),
      el("span", {
        className: "hint",
        textContent: this.alle.length
          ? `${this.alle.length} Beispieldateien gespeichert, gehen ohne Internet. Entfernen unter „Gespeichert“.`
          : "Eine Katalogdatei (.mbkatalog) bringt Beispielmessungen zum Vergleichen mit.",
      }),
    );
  }

  async ladeKatalog(f: File) {
    try {
      const p = await lesePaket(f.name, f);
      const n = p.eintraege.length;
      await this.ablage.speichere("katalog", f.name, `${n} Beispieldateien`, f);
      toast(`${n} Beispieldateien gespeichert.`);
    } catch (e) {
      toast(String((e as Error).message ?? e));
    }
    await this.geaendert();
  }

  render(device: Connected | null) {
    const key = device?.channels.map((c) => c.number + c.name + c.unit).join() ?? "";
    if (key === this.key) return;
    this.key = key;
    this.device = device;
    this.zeichne();
  }

  private passtZumGeraet(v: Versuch): boolean {
    return this.device !== null && messbar(v) && waehleKanaele(v, this.device.channels).every((c) => c !== null);
  }

  private zeichne() {
    // Keep the search field in place so typing is not interrupted.
    const knopf = (text: string, aktiv: boolean, f: () => void) =>
      el("button", { textContent: text, className: aktiv ? "active" : "", ariaPressed: String(aktiv), onclick: () => { f(); this.zeichne(); } });
    const rest = [
      knopf("Alle", this.fach === null, () => (this.fach = null)),
      ...FAECHER.map((f) => knopf(f, this.fach === f, () => (this.fach = f))),
      el("label", {},
        el("input", { type: "checkbox", checked: this.nurMessbar, onchange: (e: Event) => { this.nurMessbar = (e.target as HTMLInputElement).checked; this.zeichne(); } }),
        "nur messbare",
      ),
    ];
    if (this.suche.parentNode !== this.filter) this.filter.append(this.suche);
    while (this.filter.lastChild !== this.suche) this.filter.lastChild!.remove();
    this.filter.append(...rest);

    const q = this.suche.value;
    const treffer = VERSUCHE.filter((v) =>
      (this.fach === null || v.fach === this.fach) &&
      (messbar(v) || (!this.nurMessbar && this.alle.some((o) => o.versuche.includes(v.id)))) &&
      sucheTrifft(q, v.titel, v.ziel, v.thema, v.fach, ...v.groessen.flatMap((g) => [g.name, g.sensor])),
    );
    const themen = [...new Set(treffer.map((v) => v.thema))];
    const passend = treffer.filter((v) => this.passtZumGeraet(v));
    const gruppe = (titel: string, vs: Versuch[]) => [
      el("h2", { textContent: titel }),
      el("div", { className: "cards" }, ...vs.map((v) => this.karte(v))),
    ];
    this.liste.replaceChildren(
      ...(passend.length ? gruppe("Passt zu deinem Gerät", passend) : []),
      ...themen.flatMap((t) => {
        const vs = treffer.filter((v) => v.thema === t && !passend.includes(v));
        return vs.length ? gruppe(t, vs) : [];
      }),
      treffer.length ? "" : el("p", { className: "empty", textContent: "Kein Versuch gefunden. Anderes Wort versuchen." }),
      this.verzeichnis(q),
    );
  }

  private karte(v: Versuch): HTMLElement {
    const bedarf = [...new Set(v.groessen.map((g) => g.sensor))].join(", ");
    return el("button", { className: "card", onclick: () => this.waehle(v) },
      el("strong", { textContent: v.titel }),
      el("span", { textContent: v.ziel }),
      bedarf && el("span", { textContent: `Du brauchst: ${bedarf}` }),
      this.passtZumGeraet(v)
        ? el("span", { className: "tag ok", textContent: "bereit zum Messen" })
        : !messbar(v) && el("span", { className: "tag", textContent: "noch nicht messbar, nur Beispiele" }),
    );
  }

  /** All sample files, also those outside the catalogue entries. */
  private verzeichnis(q: string): HTMLElement | string {
    if (!this.alle.length) return "";
    const treffer = this.alle.filter((o) => sucheTrifft(q, o.titel, o.reihe));
    const inhalt = el("div");
    const d = el("details", {}, el("summary", { textContent: "Alle Beispieldateien" }), inhalt);
    d.addEventListener("toggle", () => {
      if (!d.open || inhalt.childElementCount) return;
      inhalt.append(
        el("p", { textContent: q ? `${treffer.length} Dateien zu „${q}“` : `${treffer.length} Dateien. Mit der Suche oben eingrenzen.` }),
        originalListe(treffer.slice(0, 100), this.oeffne),
      );
    });
    return d;
  }
}
