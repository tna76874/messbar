// Guided measurement: connect, measure, done. Channels, interval and
// duration come from the catalogue; nobody has to set anything.

import { type Bauart, erkenne, GERAETE, plane, type Umgebung as Ort } from "../anschluss/plan.ts";
import { bild, zeichne } from "../anschluss/zeichnung.ts";
import type { DataSet } from "../data.ts";
import { COLORS, el, saveText } from "../dom.ts";
import { drawXY } from "../plot.ts";
import { type Datensatz, type Spalte, tabelleCsv } from "../projekt.ts";
import type { ChannelInfo, Connected, StartConfig } from "../types.ts";
import { originalListe } from "./katalog-ui.ts";
import { dauerText, mittelwert, type Original, originaleZu, waehleKanaele, zahl } from "./logik.ts";
import type { Versuch } from "./versuche.ts";

interface Umgebung {
  data: DataSet;
  station(): boolean;
  device(): Connected | null;
  running(): boolean;
  busy(): boolean;
  start(cfg: StartConfig): Promise<void>;
  stop(): Promise<void>;
  disconnect(): Promise<void>;
  /** Connect buttons, the same as in the device panel. */
  verbinden(): (Node | string)[];
  exportieren(german: boolean): void;
  zurueck(): void;
  original(o: Original): void;
  beispiele(): Promise<Original[]>;
  /** Save button for a table, or for the current recording. */
  speichern(titel: string, versuch: string, tabelle?: Datensatz): HTMLElement;
}

/** Reading taken over in point mode is the mean of this many seconds. */
const MITTEL = 1;
const de = (x: number) => String(x).replace(".", ",");

const MERKER = "messbar-geraet";
/** Device chosen last time; most schools have one kind. */
function gemerkt(): Bauart | null {
  try {
    const a = localStorage.getItem(MERKER);
    return GERAETE.find((g) => g.art === a)?.art ?? null;
  } catch {
    return null;
  }
}
function merke(a: Bauart) {
  try {
    localStorage.setItem(MERKER, a);
  } catch {
    // Private window: choose again next time.
  }
}

export class Fuehrung {
  versuch: Versuch | null = null;
  private punkte: { x: number; y: number }[] = [];
  private kanaele: (ChannelInfo | null)[] = [];
  /** Measured with this experiment, not left over from before. */
  private gemessen = false;
  private stoppt = false;
  private ort: HTMLElement | null = null;
  /** Below the diagrams: the vendors' examples. */
  private unten: HTMLElement | null = null;

  constructor(private u: Umgebung) {}

  waehle(v: Versuch | null) {
    if (this.versuch && this.u.running()) void this.u.stop();
    this.versuch = v;
    this.punkte = [];
    this.gemessen = false;
    this.stoppt = false;
  }

  get zeigtWerte() {
    return this.gemessen;
  }

  /** The guide draws the result itself instead of the time diagrams. */
  get eigenesDiagramm() {
    const art = this.versuch?.messung.art;
    return art === "xy" || art === "punkte";
  }

  /** Called for every batch of samples: ends the measurement in time. */
  neueWerte() {
    const m = this.versuch?.messung;
    if (!m || !("dauer" in m) || !this.u.running() || !this.gemessen || this.stoppt) return;
    if (this.zeit() >= m.dauer) {
      this.stoppt = true;
      void this.u.stop();
    }
  }

  private zeit(): number {
    let t = 0;
    for (const s of this.u.data.series.values()) if (s.t.length) t = Math.max(t, s.t[s.t.length - 1]);
    return t;
  }

  private reihe(i: number) {
    const c = this.kanaele[i];
    return c ? this.u.data.series.get(c.number) : undefined;
  }

  render(ort = this.ort!, unten = this.unten!) {
    this.ort = ort;
    this.unten = unten;
    const v = this.versuch;
    if (!v) {
      ort.replaceChildren();
      unten.replaceChildren();
      return;
    }
    const device = this.u.device();
    this.kanaele = device ? waehleKanaele(v, device.channels) : v.groessen.map(() => null);
    // Rendering replaces the input field: keep what is being typed.
    const alt = ort.querySelector<HTMLInputElement>("#punkt-x");
    const eingabe = alt ? { text: alt.value, fokus: document.activeElement === alt } : null;
    const offen = unten.querySelector("details")?.open ?? false;

    const m = v.messung;
    ort.replaceChildren(
      el("button", { className: "zurueck", textContent: "← Alle Versuche", onclick: () => this.u.zurueck() }),
      el("h1", { textContent: v.titel }),
      el("p", { textContent: v.ziel }),
      v.vorsicht ? el("p", { className: "vorsicht" }, el("strong", { textContent: "Achtung: " }), v.vorsicht) : "",
      ...(m.art === "ansehen"
        ? [el("p", { className: "vorsicht", textContent: `Diesen Versuch kann Messbar noch nicht messen. ${m.fehlt} Beispielmessungen aus einem geladenen Katalog lassen sich unten ansehen.` }), el("p", { textContent: v.auswertung })]
        : this.schritte(v)),
    );
    unten.replaceChildren(this.beispiele(v, offen || m.art === "ansehen"));
    const neu = ort.querySelector<HTMLInputElement>("#punkt-x");
    if (neu && eingabe) {
      neu.value = eingabe.text;
      if (eingabe.fokus) neu.focus();
    }
    this.draw();
  }

  private schritte(v: Versuch): HTMLElement[] {
    const device = this.u.device();
    const bereit = device !== null && this.kanaele.every((c) => c !== null);
    const laeuft = this.u.running();
    const punkte = v.messung.art === "punkte";
    const fertig = punkte ? this.punkte.length >= 2 && !laeuft : this.gemessen && !laeuft && this.u.data.rows > 1;
    const schritt = (nr: number, titel: string, stand: "jetzt" | "fertig" | "", ...inhalt: (Node | string | false)[]) =>
      el("section", { className: `schritt ${stand}` }, el("div", { className: "nr", textContent: stand === "fertig" ? "✓" : String(nr) }), el("h2", { textContent: titel }), ...inhalt);

    return [
      schritt(1, "Gerät anschließen", bereit ? "fertig" : "jetzt", ...this.anschliessen(v, device, bereit)),
      schritt(2, "Messen", !bereit ? "" : fertig ? "fertig" : "jetzt", ...this.messen(v, bereit, laeuft, fertig)),
      schritt(3, "Fertig", fertig ? "jetzt" : "", ...(fertig ? this.ergebnis(v) : [el("p", { className: "hint", textContent: "Hier erscheint das Ergebnis." })])),
    ];
  }

  private anschliessen(v: Versuch, device: Connected | null, bereit: boolean): (Node | string)[] {
    const liste = el("ul", { className: "bedarf" },
      ...v.groessen.map((g, i) => {
        const c = this.kanaele[i];
        return el("li", { textContent: c ? `✓ ${g.name}: ${c.name}` : device ? `✗ ${g.name}: nicht gefunden. Nötig: ${g.sensor}` : `• ${g.sensor}` });
      }),
    );
    if (device) {
      const art = erkenne(device);
      if (bereit) return [liste, ...(art ? [el("details", {}, el("summary", { textContent: "Anschlussbild" }), ...this.anschlussbild(art, v))] : [])];
      return [
        liste,
        el("p", { textContent: `„${device.info.name}“ ist verbunden, aber es fehlt ein passender Sensor. Sensor einstecken, dann neu verbinden.` }),
        el("button", { className: "primary", textContent: "Neu verbinden", disabled: this.u.busy(), onclick: () => void this.u.disconnect() }),
        ...(art ? this.anschlussbild(art, v) : []),
      ];
    }
    const gewaehlt = gemerkt();
    return [
      el("p", { textContent: "Du brauchst:" }),
      liste,
      el("p", { textContent: "Welches Messgerät hast du?" }),
      el("div", { className: "geraete", role: "group", ariaLabel: "Messgerät wählen" },
        ...GERAETE.map((g) => {
          const b = el("button", {
            className: g.art === gewaehlt ? "active" : "", ariaPressed: String(g.art === gewaehlt), title: g.merkmal,
            onclick: () => {
              merke(g.art);
              this.render();
            },
          });
          // Our own fixed drawings, no foreign text.
          b.innerHTML = bild(g.art);
          b.append(el("span", { textContent: g.name }));
          return b;
        }),
      ),
      ...(gewaehlt ? this.anschlussbild(gewaehlt, v) : []),
      el("p", {}, el("strong", { textContent: "Alles angeschlossen? Dann hier verbinden:" })),
      ...this.u.verbinden(),
    ];
  }

  /** Numbered picture and the same steps as text. */
  private anschlussbild(art: Bauart, v: Versuch): HTMLElement[] {
    const p = plane(art, v, this.ortDerStation(), this.kanaele);
    if (!p.geht) return [el("p", { className: "vorsicht", id: "geht-nicht", textContent: `Mit diesem Gerät geht der Versuch nicht: ${p.grund}` })];
    const zeichnung = el("div", { className: "anschlussbild" });
    zeichnung.innerHTML = zeichne(p);
    return [
      zeichnung,
      el("ol", { className: "nummern" }, ...p.schritte.map((s) => el("li", { textContent: s }))),
      ...(p.hinweis ? [el("p", { className: "vorsicht", textContent: p.hinweis })] : []),
    ];
  }

  private ortDerStation(): Ort {
    if (!this.u.station()) return "browser";
    // The Android app is a station on the tablet itself.
    return /Android/.test(navigator.userAgent) && location.hostname === "127.0.0.1" ? "android" : "station";
  }

  private messen(v: Versuch, bereit: boolean, laeuft: boolean, fertig: boolean): (Node | string | false)[] {
    const m = v.messung;
    const anleitung = el("ol", {}, ...v.aufbau.map((s) => el("li", { textContent: s })));
    if (m.art === "ansehen") return [];
    const start = (period: number) => {
      const channels = this.kanaele.filter((c) => c !== null);
      this.gemessen = true;
      this.stoppt = false;
      void this.u.start({ period: Math.max(period, ...channels.map((c) => c.min_period)), channels: channels.map((c) => c.number) });
    };
    if (m.art === "punkte") {
      if (!laeuft) {
        return [anleitung, el("button", {
          className: "start", disabled: !bereit || this.u.busy(),
          textContent: this.punkte.length ? "▶ Weitere Punkte messen" : "▶ Messung starten",
          onclick: () => start(0.2),
        })];
      }
      const einheit = m.einheit ? ` in ${m.einheit}` : "";
      return [
        anleitung,
        el("form", { className: "eingabe", onsubmit: (e: Event) => { e.preventDefault(); this.uebernehmen(); } },
          el("label", {}, `${m.x}${einheit}`, el("input", { id: "punkt-x", type: "text", inputMode: "decimal", autocomplete: "off", placeholder: m.beispiel })),
          el("button", { type: "submit", className: "primary", textContent: "Wert übernehmen" }),
          el("button", { type: "button", className: "stop", textContent: "■ Fertig", disabled: this.u.busy(), onclick: () => void this.u.stop() }),
        ),
        el("p", { id: "punkt-fehler", className: "hint", role: "alert" }),
        ...this.punktTabelle(v),
      ];
    }
    if (laeuft) {
      return [
        el("p", { id: "restzeit", textContent: "Messung läuft …" }),
        el("div", { className: "balken" }, el("div", { id: "balken" })),
        el("button", { className: "stop", textContent: "■ Vorzeitig beenden", disabled: this.u.busy(), onclick: () => void this.u.stop() }),
        m.art === "xy" && el("canvas", { id: "xy" }),
      ];
    }
    return [
      anleitung,
      el("p", { className: "hint", textContent: `Die Messung endet nach ${dauerText(m.dauer)} von selbst.` }),
      el("button", { className: "start", disabled: !bereit || this.u.busy(), textContent: fertig ? "▶ Noch einmal messen" : "▶ Messung starten", onclick: () => start(m.intervall) }),
    ];
  }

  private uebernehmen() {
    const feld = this.ort!.querySelector<HTMLInputElement>("#punkt-x")!;
    const fehler = this.ort!.querySelector("#punkt-fehler")!;
    const x = zahl(feld.value);
    const s = this.reihe(0);
    const y = s ? mittelwert(s.t, s.v, MITTEL) : null;
    if (x === null) fehler.textContent = "Bitte eine Zahl eintippen, zum Beispiel " + feld.placeholder + ".";
    else if (y === null) fehler.textContent = "Noch kein Messwert da. Kurz warten.";
    else {
      this.punkte.push({ x, y });
      feld.value = "";
      this.render();
      this.ort!.querySelector<HTMLInputElement>("#punkt-x")?.focus();
      return;
    }
    feld.focus();
  }

  private punktSpalten(v: Versuch): Spalte[] {
    const m = v.messung;
    if (m.art !== "punkte") return [];
    return [
      { name: m.x, symbol: "", unit: m.einheit, values: this.punkte.map((p) => p.x) },
      { name: v.groessen[0].name, symbol: "", unit: this.kanaele[0]?.unit ?? v.groessen[0].einheiten[0], values: this.punkte.map((p) => Number(p.y.toPrecision(5))) },
    ];
  }

  private punktTabelle(v: Versuch): HTMLElement[] {
    if (!this.punkte.length) return [];
    const [x, y] = this.punktSpalten(v);
    const kopf = (c: Spalte) => el("th", { textContent: c.unit ? `${c.name} (${c.unit})` : c.name });
    return [
      el("canvas", { id: "xy" }),
      el("div", { className: "tabelle" },
        el("table", {},
          el("thead", {}, el("tr", {}, kopf(x), kopf(y), el("th"))),
          el("tbody", {},
            ...this.punkte.map((p, i) =>
              el("tr", {},
                el("td", { textContent: de(p.x) }),
                el("td", { textContent: de(y.values[i]!) }),
                el("td", {}, el("button", { textContent: "löschen", onclick: () => { this.punkte.splice(i, 1); this.render(); } })),
              ),
            ),
          ),
        ),
      ),
    ];
  }

  private ergebnis(v: Versuch): (Node | string)[] {
    const punkte = v.messung.art === "punkte";
    const csv = (german: boolean) =>
      punkte
        ? saveText("\ufeff" + tabelleCsv(this.punktSpalten(v), german), "text/csv;charset=utf-8", v.id, "csv", this.u.station())
        : this.u.exportieren(german);
    return [
      ...(punkte ? this.punktTabelle(v) : v.messung.art === "xy" ? [el("canvas", { id: "xy" })] : []),
      el("p", {}, el("strong", { textContent: "Das solltest du sehen: " }), v.auswertung),
      el("div", { className: "knoepfe" },
        this.u.speichern(v.titel, v.id, punkte ? { name: v.titel, columns: this.punktSpalten(v), plots: [{ x: 0, y: [1] }] } : undefined),
        el("button", { textContent: "CSV (Excel/LibreOffice)", onclick: () => csv(true) }),
        el("button", { textContent: "CSV (international)", onclick: () => csv(false) }),
      ),
    ];
  }

  private beispiele(v: Versuch, offen: boolean): HTMLElement {
    const inhalt = el("div");
    const d = el("details", { open: offen, hidden: !v.unterschied },
      el("summary", { textContent: "Beispielmessungen zum Vergleich" }),
      v.unterschied ? el("p", { textContent: v.unterschied }) : "",
      inhalt,
    );
    void this.u.beispiele().then((alle) => {
      const liste = originaleZu(v, alle);
      if (!liste.length) return;
      d.hidden = false;
      inhalt.replaceChildren(originalListe(liste, (o) => this.u.original(o)));
    });
    return d;
  }

  /** Moving parts between renders: remaining time and diagram. */
  draw() {
    const v = this.versuch;
    if (!v || !this.ort) return;
    const m = v.messung;
    if ("dauer" in m && this.u.running()) {
      const t = Math.min(this.zeit(), m.dauer);
      const rest = this.ort.querySelector("#restzeit");
      if (rest) rest.textContent = `Messung läuft, noch ${dauerText(m.dauer - t)}`;
      const balken = this.ort.querySelector<HTMLElement>("#balken");
      if (balken) balken.style.width = `${(100 * t) / m.dauer}%`;
    }
    const canvas = this.ort.querySelector<HTMLCanvasElement>("#xy");
    if (!canvas) return;
    if (m.art === "punkte") {
      drawXY(canvas, [{ color: COLORS[0], x: this.punkte.map((p) => p.x), y: this.punkte.map((p) => p.y) }], { xUnit: m.einheit, points: true });
    } else {
      const [x, y] = [this.reihe(0), this.reihe(1)];
      if (x && y) drawXY(canvas, [{ color: COLORS[0], x: x.v, y: y.v }], { xUnit: this.kanaele[0]?.unit ?? "" });
    }
  }
}
