// Shows a project file of another program: runs, diagrams, table, CSV.

import { COLORS, el, saveText } from "./dom.ts";
import { drawXY } from "./plot.ts";
import { gruppen, passendeSpalten, type Projekt, spaltenTitel, startAuswahl, tabelleCsv } from "./projekt.ts";

export const DATEITYPEN = ".messbar,.cmbl,.gmbl,.qmbl,.ambl,.gambl,.labx";
const ZEILEN = 200;

export class ProjektAnsicht {
  readonly root = el("div");
  private name = "";
  private projekt: Projekt | null = null;
  private lauf = 0;
  private x = 0;
  private y: number[] = [];

  constructor(private zurueck: () => void, private station: () => boolean) {}

  /** Set while the shown file is not in the library yet. */
  private speichern: (() => HTMLElement) | null = null;

  zeige(name: string, p: Projekt, speichern: (() => HTMLElement) | null) {
    this.speichern = speichern;
    this.name = name.replace(/\.[a-z]+$/i, "");
    this.projekt = p;
    this.waehleLauf(p.active);
  }

  private waehleLauf(i: number) {
    this.lauf = i;
    const d = this.projekt!.datasets[i];
    this.x = d?.plots[0]?.x ?? 0;
    this.y = d ? startAuswahl(d, this.x) : [];
    this.render();
  }

  private render() {
    const p = this.projekt!;
    const d = p.datasets[this.lauf];
    const kopf = [
      el("button", { className: "zurueck", textContent: "← Zurück", onclick: () => this.zurueck() }),
      el("h1", { textContent: this.name }),
      ...p.notes.map((n) => el("p", { className: "hint", textContent: n })),
    ];
    if (!d) {
      this.root.replaceChildren(...kopf);
      return;
    }
    const auswahl = <T,>(label: string, werte: [T, string][], wert: T, f: (i: number) => void) =>
      el("label", {}, label,
        el("select", { onchange: (e: Event) => f((e.target as HTMLSelectElement).selectedIndex) },
          ...werte.map(([w, t]) => el("option", { textContent: t, selected: w === wert })),
        ),
      );
    const passend = passendeSpalten(d, this.x);
    const g = gruppen(d, this.y);
    const farbe = (i: number) => COLORS[this.y.indexOf(i) % COLORS.length];
    this.root.replaceChildren(
      ...kopf,
      el("div", { className: "achsen" },
        p.datasets.length > 1 && auswahl("Messreihe", p.datasets.map((s, i) => [i, s.name || `Messreihe ${i + 1}`]), this.lauf, (i) => this.waehleLauf(i)),
        auswahl("Waagrechte Achse", d.columns.map((c, i) => [i, spaltenTitel(c)]), this.x, (i) => {
          this.x = i;
          this.y = startAuswahl(d, i);
          this.render();
        }),
      ),
      el("div", { className: "achsen" },
        ...passend.map((i) =>
          el("label", {},
            el("input", {
              type: "checkbox", checked: this.y.includes(i),
              onchange: (e: Event) => {
                this.y = (e.target as HTMLInputElement).checked ? [...this.y, i].sort((a, b) => a - b) : this.y.filter((k) => k !== i);
                this.render();
              },
            }),
            spaltenTitel(d.columns[i]),
          ),
        ),
      ),
      ...g.map((spalten, k) =>
        el("figure", {},
          el("figcaption", { className: "legende" },
            ...spalten.map((i) => el("span", {}, el("i", { style: `background:${farbe(i)}` } as never), spaltenTitel(d.columns[i]))),
          ),
          el("canvas", { id: `projekt-${k}` }),
        ),
      ),
      g.length ? "" : el("p", { className: "empty", textContent: "Oben eine Größe für das Diagramm ankreuzen." }),
      el("div", { className: "knoepfe" },
        this.speichern?.() ?? "",
        el("button", { textContent: "CSV (Excel/LibreOffice)", onclick: () => this.csv(true) }),
        el("button", { textContent: "CSV (international)", onclick: () => this.csv(false) }),
      ),
      this.tabelle(),
    );
    this.draw();
  }

  private csv(german: boolean) {
    const d = this.projekt!.datasets[this.lauf];
    const name = this.name.replace(/[^\wäöüÄÖÜß.-]+/g, "_") || "messung";
    saveText("\ufeff" + tabelleCsv(d.columns, german), "text/csv;charset=utf-8", name, "csv", this.station());
  }

  private tabelle(): HTMLElement {
    const c = this.projekt!.datasets[this.lauf].columns;
    const n = Math.max(...c.map((s) => s.values.length));
    const zeilen = Array.from({ length: Math.min(n, ZEILEN) }, (_, r) =>
      el("tr", {}, ...c.map((s) => el("td", { textContent: s.values[r] == null ? "" : String(Number(s.values[r]!.toPrecision(6))).replace(".", ",") }))),
    );
    return el("details", {},
      el("summary", { textContent: n > ZEILEN ? `Tabelle (erste ${ZEILEN} von ${n} Zeilen, alle in der CSV-Datei)` : `Tabelle (${n} Zeilen)` }),
      el("div", { className: "tabelle" }, el("table", {}, el("thead", {}, el("tr", {}, ...c.map((s) => el("th", { textContent: spaltenTitel(s) })))), el("tbody", {}, ...zeilen))),
    );
  }

  draw() {
    const d = this.projekt?.datasets[this.lauf];
    if (!d) return;
    const x = d.columns[this.x];
    gruppen(d, this.y).forEach((spalten, k) => {
      const canvas = this.root.querySelector<HTMLCanvasElement>(`#projekt-${k}`);
      if (canvas)
        drawXY(canvas, spalten.map((i) => ({ color: COLORS[this.y.indexOf(i) % COLORS.length], x: x.values, y: d.columns[i].values })), { xUnit: x.unit });
    });
  }
}
