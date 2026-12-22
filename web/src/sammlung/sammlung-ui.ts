// "Gespeichert": everything in the library, newest first.

import { el, toast } from "../dom.ts";
import type { Ablage, Art, Eintrag } from "./ablage.ts";
import { dateiName, groesseText, zeitText } from "./messung.ts";

const TITEL: Record<Art, string> = { messung: "Messungen", projekt: "Dateien anderer Programme", katalog: "Kataloge" };

export class SammlungAnsicht {
  readonly root = el("div");
  private liste = el("div");
  /** Entry being renamed or about to be deleted. */
  private umbenennen: string | null = null;
  private loeschen: string | null = null;

  constructor(private ablage: Ablage, private oeffne: (e: Eintrag) => void, private wo: string, private oeffneDialog: () => void) {
    this.root.append(
      el("h1", { textContent: "Gespeichert" }),
      el("p", { className: "hint", textContent: this.wo }),
      el("div", { className: "knoepfe" }, el("button", { textContent: "Datei von diesem Gerät öffnen", onclick: () => this.oeffneDialog() })),
      this.liste,
    );
  }

  async lade() {
    try {
      this.zeichne(await this.ablage.liste());
    } catch (e) {
      this.liste.replaceChildren(el("p", { className: "vorsicht", textContent: String((e as Error).message ?? e) }));
    }
  }

  private zeichne(alle: Eintrag[]) {
    if (!alle.length) {
      this.liste.replaceChildren(el("p", { className: "empty", textContent: "Noch nichts gespeichert. Nach einer Messung auf „Speichern“ drücken." }));
      return;
    }
    // Someone else may change the list while a name is being typed.
    const feld = this.liste.querySelector<HTMLInputElement>("#neuer-name");
    const getippt = feld?.value;
    this.liste.replaceChildren(
      ...(Object.keys(TITEL) as Art[]).flatMap((art) => {
        const es = alle.filter((e) => e.kind === art);
        return es.length ? [el("h2", { textContent: TITEL[art] }), el("ul", { className: "gespeichert" }, ...es.map((e) => this.zeile(e, getippt)))] : [];
      }),
    );
    this.liste.querySelector<HTMLInputElement>("#neuer-name")?.focus();
  }

  private async tue(f: () => Promise<unknown>) {
    try {
      await f();
    } catch (e) {
      toast(String((e as Error).message ?? e));
    }
    this.umbenennen = this.loeschen = null;
    await this.lade();
  }

  private zeile(e: Eintrag, getippt?: string): HTMLElement {
    const info = el("small", { textContent: [zeitText(e.created), e.info, groesseText(e.size)].filter(Boolean).join(" · ") });
    if (this.umbenennen === e.id) {
      const feld = el("input", { id: "neuer-name", type: "text", value: getippt ?? e.name, maxLength: 200, ariaLabel: "Neuer Name" });
      return el("li", {},
        el("form", {
          className: "umbenennen",
          onsubmit: (ev: Event) => {
            ev.preventDefault();
            void this.tue(() => this.ablage.benenne(e.id, feld.value));
          },
        },
          feld,
          el("button", { type: "submit", className: "primary", textContent: "Fertig" }),
          el("button", { type: "button", textContent: "Abbrechen", onclick: () => this.setze(null, null) }),
        ),
      );
    }
    const knoepfe = this.loeschen === e.id
      ? [
          el("strong", { textContent: "Endgültig löschen?" }),
          el("button", { className: "stop", textContent: "Ja, löschen", onclick: () => void this.tue(() => this.ablage.loesche(e.id)) }),
          el("button", { textContent: "Nein", onclick: () => this.setze(null, null) }),
        ]
      : [
          e.kind !== "katalog" && el("button", { className: "primary", textContent: "Öffnen", onclick: () => this.oeffne(e) }),
          el("button", { textContent: "Umbenennen", onclick: () => this.setze(e.id, null) }),
          el("button", { textContent: "Als Datei", title: "Zum Weitergeben oder Sichern", onclick: () => void this.tue(() => this.sichere(e)) }),
          el("button", { textContent: "Löschen", onclick: () => this.setze(null, e.id) }),
        ];
    return el("li", {}, el("div", {}, el("strong", { textContent: e.name }), info), el("div", { className: "knoepfe" }, ...knoepfe));
  }

  private setze(umbenennen: string | null, loeschen: string | null) {
    this.umbenennen = umbenennen;
    this.loeschen = loeschen;
    void this.lade();
  }

  private async sichere(e: Eintrag) {
    const blob = await this.ablage.lade(e.id);
    // Project files keep their own ending, it is part of the name.
    const name = e.kind === "messung" ? `${dateiName(e.name)}.messbar` : e.kind === "katalog" ? `${dateiName(e.name.replace(/\.mbkatalog$/, ""))}.mbkatalog` : dateiName(e.name);
    const android = /Android/.test(navigator.userAgent) && location.hostname === "127.0.0.1";
    const a = el("a", { href: android ? await alsDataUrl(blob) : URL.createObjectURL(blob), download: name });
    a.click();
    if (!android) setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }
}

/** The Android app can pass on data URLs only. */
function alsDataUrl(b: Blob): Promise<string> {
  return new Promise((ok, fehler) => {
    const r = new FileReader();
    r.onload = () => ok(r.result as string);
    r.onerror = () => fehler(new Error("Datei nicht lesbar."));
    r.readAsDataURL(b);
  });
}
