import "./style.css";
import { ladeNetz, zeigeZugang } from "./zugang.ts";
import type { Backend } from "./backend/backend.ts";
import { BrowserBackend, browserSupport } from "./backend/browser.ts";
import { detectStation, StationBackend } from "./backend/station.ts";
import { DataSet } from "./data.ts";
import { $, COLORS, el, saveText, toast } from "./dom.ts";
import { Beispiele, Katalog } from "./katalog/katalog-ui.ts";
import type { Original } from "./katalog/logik.ts";
import type { Versuch } from "./katalog/versuche.ts";
import { Fuehrung } from "./katalog/fuehrung-ui.ts";
import { drawPlot } from "./plot.ts";
import { type Datensatz, leseProjekt } from "./projekt.ts";
import { DATEITYPEN, ProjektAnsicht } from "./projekt-ui.ts";
import { type Ablage, BrowserAblage, type Eintrag, StationAblage } from "./sammlung/ablage.ts";
import { schreibeMessung, tabelleAus, zeitText } from "./sammlung/messung.ts";
import { SammlungAnsicht } from "./sammlung/sammlung-ui.ts";
import { type ChannelInfo, type Connected, type DeviceDescriptor, label, type Verbund } from "./types.ts";
import { liesEinladung } from "./verbund/qr.ts";
import { VerbundAnsicht } from "./verbund/verbund-ui.ts";

const state = {
  device: null as Connected | null,
  running: false,
  active: [] as number[],
  period: null as number | null,
  selected: new Set<number>(),
  periodMs: 100,
  window: 0,
  devices: [] as DeviceDescriptor[],
  scanning: false,
  busy: false,
  /** Diagnostic recording running / recorded something this session. */
  trace: false,
  traceUsed: false,
  diagOpen: false,
  /** Counts recordings, to tell a saved one from the next. */
  lauf: 0,
  ansicht: "messen" as "messen" | "katalog" | "sammlung" | "projekt" | "verbund",
  verbund: null as Verbund | null,
};
const data = new DataSet();
let backend: Backend;
let dirty = true;

let ablage: Ablage;
let beispiele: Beispiele;
let katalog: Katalog;
let sammlung: SammlungAnsicht;
/** Only at a station. */
let verbund: VerbundAnsicht | null = null;
/** View to return to from an opened file. */
let vorher: typeof state.ansicht = "messen";
/** Content last saved: the button then says so instead of saving twice. */
let gesichert = "";
/** For other devices that want to join in; only at a reachable station. */
let netz: HTMLElement | null = null;

function baueSammlung() {
  const station = backend.kind === "station";
  if (station) verbund = new VerbundAnsicht();
  ablage = station ? new StationAblage() : new BrowserAblage(() => sammlungGeaendert());
  beispiele = new Beispiele(ablage);
  katalog = new Katalog(ablage, beispiele, zeigeVersuch, (o) => void oeffneOriginal(o));
  sammlung = new SammlungAnsicht(
    ablage,
    (e) => void oeffneEintrag(e),
    station ? "Liegt auf der Messstation. Alle verbundenen Geräte sehen dieselbe Liste." : "Liegt in diesem Browser auf diesem Gerät. Zum Weitergeben „Als Datei“ wählen.",
    () => $("#datei").click(),
  );
}

function sammlungGeaendert() {
  void katalog.geaendert();
  if (state.ansicht === "sammlung") void sammlung.lade();
}

/** One click: named after experiment and time, can be renamed later. */
function speicherKnopf(titel: string, versuch?: string, tabelle?: Datensatz): HTMLElement {
  const d = () => tabelle ?? tabelleAus(data);
  const kennung = () => JSON.stringify([titel, state.lauf, tabelle?.columns.map((c) => c.values) ?? data.rows]);
  const fertig = gesichert === kennung();
  return el("button", {
    className: "primary", id: "speichern", disabled: fertig || state.running || !(tabelle ?? data.rows),
    textContent: fertig ? "✓ Gespeichert" : "Speichern",
    onclick: () =>
      guard(async () => {
        const t = d(), k = kennung();
        const geraet = state.device?.info.name;
        const blob = schreibeMessung(titel, t, { versuch, geraet });
        await ablage.speichere("messung", `${titel}, ${zeitText(Date.now())}`, `${t.columns[0]?.values.length ?? 0} Werte`, blob);
        gesichert = k;
        toast("Gespeichert. Zu finden oben unter „Gespeichert“.");
      }),
  });
}

const projekt = new ProjektAnsicht(() => zeige(vorher), () => backend.kind === "station");
const fuehrung = new Fuehrung({
  data,
  station: () => backend.kind === "station",
  device: () => state.device,
  running: () => state.running,
  busy: () => state.busy,
  start: (cfg) => {
    // If the start fails, an older recording must not pass for the result.
    data.clear();
    state.lauf++;
    return guard(() => backend.start(cfg));
  },
  stop: () => guard(() => backend.stop()),
  disconnect: () => guard(() => backend.disconnect()),
  verbinden: () => verbindenElemente(),
  exportieren: (german) => download(german),
  zurueck: () => {
    fuehrung.waehle(null);
    zeige("katalog");
  },
  original: (o) => void oeffneOriginal(o),
  beispiele: () => beispiele.alle(),
  speichern: speicherKnopf,
});

function zeige(ansicht: typeof state.ansicht) {
  state.ansicht = ansicht;
  if (ansicht === "sammlung") void sammlung.lade();
  if (ansicht === "verbund") void verbund?.lade();
  render();
  window.scrollTo(0, 0);
}

/** Link of a QR code, handed over in the address by the camera app. */
function pruefeEinladung() {
  const m = /^#verbund\?(.+)$/.exec(location.hash);
  if (!m) return;
  history.replaceState(null, "", location.pathname + location.search);
  const e = liesEinladung(`messbar://verbund?${m[1]}`);
  if (!e || !verbund) return toast("Diese Einladung lässt sich hier nicht verwenden.");
  verbund.schlageVor(e);
  zeige("verbund");
}

function zeigeVersuch(v: Versuch) {
  fuehrung.waehle(v);
  zeige("messen");
}

/** `eintrag`: comes from the library, needs no save button. */
async function oeffneDatei(name: string, bytes: () => Promise<ArrayBuffer>, eintrag = false) {
  await guard(async () => {
    const b = await bytes();
    const p = await leseProjekt(new Uint8Array(b));
    let fertig = false;
    const knopf = () => {
      const k = el("button", {
        className: "primary", textContent: fertig ? "✓ Gespeichert" : "Speichern", disabled: fertig,
        onclick: () =>
          guard(async () => {
            const eigen = p.format === "messbar";
            await ablage.speichere(eigen ? "messung" : "projekt", eigen ? name.replace(/\.messbar$/i, "") : name, `${p.datasets.length} Messreihen`, new Blob([b]));
            fertig = true;
            k.replaceWith(knopf());
          }),
      });
      return k;
    };
    projekt.zeige(name, p, eintrag ? null : knopf);
    if (state.ansicht !== "projekt") vorher = state.ansicht;
    zeige("projekt");
  });
}

const oeffneEintrag = (e: Eintrag) => oeffneDatei(e.name, async () => (await ablage.lade(e.id)).arrayBuffer(), true);
/** Sample files are part of a loaded catalogue. */
const oeffneOriginal = (o: Original) => oeffneDatei(o.titel, () => beispiele.lade(o), true);

async function guard(f: () => Promise<unknown>) {
  state.busy = true;
  render();
  try {
    await f();
  } catch (e) {
    if (!(e instanceof DOMException && e.name === "NotFoundError")) toast(String((e as Error).message ?? e));
  } finally {
    state.busy = false;
    render();
  }
}

// ------------------------------------------------------------------ layout

function shell() {
  $("#app").replaceChildren(
    el("header", {},
      el("div", { className: "brand" }, el("img", { src: "./icon.svg", alt: "" }), "Messbar"),
      el("nav", {},
        el("button", { id: "nav-messen", textContent: "Messen", onclick: () => { fuehrung.waehle(null); zeige("messen"); } }),
        el("button", { id: "nav-katalog", textContent: "Versuche", onclick: () => zeige("katalog") }),
        el("button", { id: "nav-sammlung", textContent: "Gespeichert", onclick: () => zeige("sammlung") }),
        verbund && el("button", { id: "nav-verbund", textContent: "Verbund", onclick: () => zeige("verbund") }),
        el("button", { id: "nav-datei", textContent: "Datei öffnen", onclick: () => $("#datei").click() }),
        el("input", {
          id: "datei", type: "file", accept: DATEITYPEN, hidden: true,
          onchange: (e: Event) => {
            const input = e.target as HTMLInputElement;
            const f = input.files?.[0];
            if (f) void oeffneDatei(f.name, () => f.arrayBuffer());
            input.value = "";
          },
        }),
      ),
      el("span", { id: "mode", className: "badge" }),
      el("span", { id: "status", className: "status" }),
    ),
    el("main", { id: "messen" },
      el("aside", {},
        el("section", { className: "panel", id: "device-panel" }),
        el("section", { className: "panel", id: "measure-panel" }),
        el("section", { className: "panel", id: "netz-panel", hidden: true }),
        el("section", { className: "panel diag", id: "diag-panel" }),
      ),
      el("section", { id: "view" },
        el("div", { id: "guide" }),
        el("div", { id: "tiles" }),
        el("div", { id: "plots" }),
        el("div", { id: "beispiele" }),
      ),
    ),
    el("section", { id: "katalog" }, katalog.root),
    el("section", { id: "sammlung" }, sammlung.root),
    el("section", { id: "projekt" }, projekt.root),
    el("section", { id: "verbund" }, verbund?.root),
    el("div", { id: "toasts" }),
  );
  // Dropping a file anywhere opens it.
  window.addEventListener("dragover", (e) => e.preventDefault());
  window.addEventListener("drop", (e) => {
    e.preventDefault();
    const f = e.dataTransfer?.files[0];
    if (f?.name.endsWith(".mbkatalog")) void katalog.ladeKatalog(f);
    else if (f) void oeffneDatei(f.name, () => f.arrayBuffer());
  });
}

function render() {
  const mode = $("#mode");
  mode.textContent = backend.kind === "station" ? `Station ${backend.where}` : "Direkt im Browser";
  mode.title =
    backend.kind === "station"
      ? "Die Geräte hängen an der Messstation. Andere Geräte im Netz können diese Seite ebenfalls öffnen."
      : "Die Geräte werden direkt mit diesem Rechner verbunden (Chrome, Edge oder Chromebook).";
  const st = $("#status");
  st.textContent = state.running
    ? `● Messung läuft · ${data.rows} Werte · Intervall ${fmtPeriod(state.period)}`
    : state.device
      ? `${data.rows ? data.rows + " Werte" : "bereit"}`
      : "kein Gerät verbunden";
  st.classList.toggle("live", state.running);

  for (const a of ["messen", "katalog", "sammlung", "projekt", "verbund"] as const) $(`#${a}`).hidden = state.ansicht !== a;
  $("#nav-messen").classList.toggle("active", state.ansicht === "messen");
  $("#nav-katalog").classList.toggle("active", state.ansicht === "katalog");
  $("#nav-sammlung").classList.toggle("active", state.ansicht === "sammlung");
  $("#nav-verbund")?.classList.toggle("active", state.ansicht === "verbund");
  katalog.render(state.device);
  fuehrung.render($("#guide"), $("#beispiele"));
  const gefuehrt = fuehrung.versuch !== null;
  // The guide shows the connect buttons itself.
  $("#device-panel").hidden = gefuehrt && !state.device;
  $("#plots").hidden = fuehrung.eigenesDiagramm;
  $("#tiles").hidden = gefuehrt && !fuehrung.zeigtWerte;
  if (gefuehrt && !fuehrung.zeigtWerte) $("#plots").hidden = true;

  renderDevicePanel();
  renderMeasurePanel();
  if (netz && !netz.isConnected) {
    $("#netz-panel").replaceChildren(netz);
    $("#netz-panel").hidden = false;
  }
  renderDiagPanel();
  renderView();
}

/** Raw byte recording for bug reports: switch on, reproduce, save, send in. */
function renderDiagPanel() {
  const p = $("#diag-panel");
  const details = el("details", {
    open: state.diagOpen || state.trace,
    ontoggle: (e: Event) => (state.diagOpen = (e.target as HTMLDetailsElement).open),
  },
    el("summary", {}, "Diagnose", state.trace ? el("span", { className: "rec", textContent: " ● zeichnet auf" }) : ""),
    el("p", {
      className: "hint",
      textContent:
        "Funktioniert ein Gerät nicht wie erwartet: Aufzeichnung einschalten, dann verbinden und den Fehler nachstellen. " +
        "Die Datei enthält nur die Daten zwischen Programm und Gerät.",
    }),
    el("label", { className: "check" },
      el("input", {
        type: "checkbox",
        checked: state.trace,
        onchange: (e: Event) => guard(() => backend.setTrace((e.target as HTMLInputElement).checked)),
      }),
      el("span", { textContent: "Rohdaten aufzeichnen" }),
    ),
    el("button", { textContent: "Diagnose speichern", disabled: !state.traceUsed, onclick: saveTrace }),
  );
  p.replaceChildren(details);
}

function saveTrace() {
  if (backend.kind === "station") {
    // Served by the station: also works inside the Android app's WebView.
    location.href = "api/trace";
    return;
  }
  saveText(backend.traceText?.() ?? "", "text/plain;charset=utf-8", "messbar-diagnose", "txt");
}

function fmtPeriod(p: number | null) {
  if (p == null) return "–";
  return p >= 1 ? `${String(p).replace(".", ",")} s` : `${Math.round(p * 1000)} ms`;
}

function renderDevicePanel() {
  const p = $("#device-panel");
  const children: (Node | string)[] = [el("h2", { textContent: "Gerät" })];
  // Several stations: each with its device, and always the way to add one.
  const online = state.verbund?.mitglieder.filter((m) => m.online) ?? [];
  if (state.device && online.length > 1) {
    children.push(
      ...online.filter((m) => m.geraet).map((m) =>
        el("div", { className: "device" },
          el("strong", { textContent: m.geraet! }),
          el("small", { textContent: m.ich ? `${m.name} (diese Station)` : m.name }),
          el("button", {
            textContent: "Trennen", ariaLabel: `${m.geraet} an ${m.name} trennen`, disabled: state.busy,
            onclick: () => guard(() => backend.disconnect(m.id)),
          }),
        ),
      ),
      ...(state.running ? [] : verbindenElemente()),
    );
  } else if (state.device) {
    const i = state.device.info;
    children.push(
      el("div", { className: "device" },
        el("strong", { textContent: i.name }),
        el("small", {
          textContent: [i.model, i.serial && `SN ${i.serial}`, i.firmware && `FW ${i.firmware}`, i.battery_percent != null && `Akku ${i.battery_percent} %`]
            .filter(Boolean)
            .join(" · "),
        }),
      ),
      el("button", { textContent: "Trennen", disabled: state.busy, onclick: () => guard(() => backend.disconnect()) }),
    );
  } else {
    children.push(...verbindenElemente());
  }
  p.replaceChildren(...children);
}

/** Buttons and list for connecting a device. */
function verbindenElemente(): (Node | string)[] {
  if (backend.kind === "station") {
    return [
      el("button", {
        className: "primary",
        textContent: state.scanning ? "Suche läuft …" : "Geräte suchen",
        disabled: state.scanning || state.busy,
        onclick: () =>
          guard(async () => {
            state.scanning = true;
            render();
            try {
              state.devices = await backend.scan!();
              if (!state.devices.length) toast("Keine Geräte gefunden. Eingesteckt bzw. eingeschaltet?");
            } finally {
              state.scanning = false;
            }
          }),
      }),
      el("ul", { className: "devices" },
        ...state.devices.map((d) =>
          el("li", {},
            el("button", {
              disabled: state.busy,
              onclick: () => guard(() => backend.connect(d.id)),
            },
              el("span", { textContent: d.name }),
              el("small", { textContent: transportLabel(d) }),
            ),
          ),
        ),
      ),
    ];
  }
  return [
    el("button", {
      className: "primary",
      textContent: "USB-Gerät verbinden",
      disabled: !browserSupport.usb || state.busy,
      title: browserSupport.usb ? "" : "Dieser Browser unterstützt kein WebHID (Chrome, Edge, Chromebook verwenden).",
      onclick: () => guard(() => backend.connect("usb")),
    }),
    el("button", {
      className: "primary",
      textContent: "Bluetooth-Gerät verbinden",
      disabled: !browserSupport.bluetooth || state.busy,
      title: browserSupport.bluetooth ? "" : "Dieser Browser unterstützt kein Web Bluetooth.",
      onclick: () => guard(() => backend.connect("bluetooth")),
    }),
    el("button", { textContent: "Demo ohne Gerät", disabled: state.busy, onclick: () => guard(() => backend.connect("demo")) }),
    !browserSupport.usb && !browserSupport.bluetooth
      ? el("p", {
          className: "hint",
          textContent:
            "Für den direkten Gerätezugriff Chrome oder Edge am PC oder ein Chromebook verwenden – oder die Messbar-App bzw. eine Messstation nutzen.",
        })
      : "",
  ];
}

function transportLabel(d: DeviceDescriptor) {
  const t = { usb: "USB", bluetooth: "Bluetooth", serial: "Seriell", network: "Netzwerk", simulated: "Simulation" }[d.transport];
  return [d.station, t, d.rssi != null && `${d.rssi} dBm`].filter(Boolean).join(" · ");
}

function renderMeasurePanel() {
  const p = $("#measure-panel");
  if (!state.device || fuehrung.versuch) {
    p.replaceChildren();
    p.hidden = true;
    return;
  }
  p.hidden = false;
  const channels = state.device.channels;
  const list = el("div", { className: "channels" },
    ...channels.map((c) => {
      const blocked = c.exclusive_with.some((o) => state.selected.has(o));
      return el("label", { className: blocked ? "blocked" : "" },
        el("input", {
          type: "checkbox",
          checked: state.selected.has(c.number),
          disabled: state.running || (blocked && !state.selected.has(c.number)),
          onchange: (e: Event) => {
            if ((e.target as HTMLInputElement).checked) state.selected.add(c.number);
            else state.selected.delete(c.number);
            render();
          },
        }),
        el("span", { textContent: label(c) }),
      );
    }),
  );
  const minMs = Math.max(1, ...channels.filter((c) => state.selected.has(c.number)).map((c) => c.min_period * 1000));
  const period = el("label", { className: "period" },
    "Messintervall",
    el("input", {
      type: "number",
      min: String(Math.ceil(minMs)),
      step: "1",
      value: String(state.periodMs),
      disabled: state.running,
      onchange: (e: Event) => {
        state.periodMs = Math.max(minMs, Number((e.target as HTMLInputElement).value) || 100);
        render();
      },
    }),
    "ms",
  );
  const windowSel = el("label", { className: "period" },
    "Anzeige",
    el("select", {
      onchange: (e: Event) => {
        state.window = Number((e.target as HTMLSelectElement).value);
        dirty = true;
      },
    },
      ...[[0, "gesamte Messung"], [10, "letzte 10 s"], [30, "letzte 30 s"], [60, "letzte 60 s"], [300, "letzte 5 min"]].map(([v, t]) =>
        el("option", { value: String(v), textContent: String(t), selected: state.window === v }),
      ),
    ),
  );
  const actions = el("div", { className: "actions" },
    state.running
      ? el("button", { className: "stop", textContent: "■ Stopp", disabled: state.busy, onclick: () => guard(() => backend.stop()) })
      : el("button", {
          className: "start",
          textContent: "▶ Start",
          disabled: state.busy || state.selected.size === 0,
          onclick: () =>
            guard(() => backend.start({ period: state.periodMs / 1000, channels: [...state.selected].sort((a, b) => a - b) })),
        }),
  );
  const exportRow = el("div", { className: "actions" },
    speicherKnopf("Messung"),
    el("button", { textContent: "CSV (Excel/LibreOffice)", disabled: !data.rows, onclick: () => download(true) }),
    el("button", { textContent: "CSV (international)", disabled: !data.rows, onclick: () => download(false) }),
  );
  p.replaceChildren(el("h2", { textContent: "Messung" }), list, period, windowSel, actions, el("h2", { textContent: "Ergebnis" }), exportRow);
}

function download(german: boolean) {
  if (backend.kind === "station") {
    // Served by the station: also works inside the Android app's WebView.
    location.href = `api/export.csv${german ? "?format=de" : ""}`;
    return;
  }
  saveText("\ufeff" + data.csv(german), "text/csv;charset=utf-8", "messung", "csv");
}

let viewKey = "";
function renderView() {
  const channels = data.channels;
  const key = channels.map((c) => c.number + label(c)).join();
  if (key !== viewKey) {
    viewKey = key;
    $("#tiles").replaceChildren(
      ...channels.map((c, i) =>
        el("div", { className: "tile", style: `--c:${COLORS[i % COLORS.length]}` } as never,
          el("div", { className: "name", textContent: c.name }),
          el("div", { className: "value", id: `v${c.number}`, textContent: "–" }),
          el("div", { className: "unit", textContent: c.unit }),
        ),
      ),
    );
    $("#plots").replaceChildren(
      ...channels.map((c) => el("figure", {}, el("figcaption", { textContent: label(c) }), el("canvas", { id: `p${c.number}` }))),
    );
    if (!channels.length) {
      $("#plots").append(
        el("p", {
          className: "empty",
          textContent: state.device
            ? "Kanäle wählen und Start drücken."
            : "Zuerst ein Gerät verbinden. Oder oben „Versuche“ wählen: Messbar führt Schritt für Schritt durch.",
        }),
      );
    }
  }
  dirty = true;
}

function decimals(c: { uncertainty: number | null; range: [number, number] | null }) {
  if (c.uncertainty && c.uncertainty > 0) return Math.min(4, Math.max(0, -Math.floor(Math.log10(c.uncertainty))));
  const span = c.range ? c.range[1] - c.range[0] : 100;
  return span >= 1000 ? 0 : span >= 100 ? 1 : 2;
}

function frame() {
  if (dirty) {
    dirty = false;
    data.channels.forEach((c, i) => {
      const v = data.latest(c.number);
      const tile = document.getElementById(`v${c.number}`);
      if (tile) tile.textContent = v === undefined ? "–" : v.toFixed(decimals(c)).replace(".", ",");
      const canvas = document.getElementById(`p${c.number}`) as HTMLCanvasElement | null;
      if (canvas) drawPlot(canvas, data.series.get(c.number)!, { color: COLORS[i % COLORS.length], unit: c.unit, window: state.window });
    });
    if (state.ansicht === "projekt") projekt.draw();
    fuehrung.draw();
    const st = $("#status");
    if (state.running) st.textContent = `● Messung läuft · ${data.rows} Werte · Intervall ${fmtPeriod(state.period)}`;
  }
  requestAnimationFrame(frame);
}

// ------------------------------------------------------------------ wiring

function wire(b: Backend) {
  b.subscribe((e) => {
    switch (e.type) {
      case "connected":
        state.device = e.device;
        state.running = false;
        state.selected = new Set(e.device?.channels.filter((c) => c.default_enabled).map((c) => c.number) ?? []);
        if (e.device) {
          const sel = e.device.channels.filter((c) => state.selected.has(c.number));
          const typical = Math.max(0, ...sel.map((c) => c.typical_period));
          if (typical > 0) state.periodMs = Math.round(typical * 1000);
        } else {
          data.reset([]);
        }
        render();
        break;
      case "running":
        state.running = e.running;
        if (e.channels.length) {
          state.active = e.channels;
          state.period = e.period;
          state.selected = new Set(e.channels);
          const chans = e.infos?.length ? e.infos : state.device?.channels.filter((c) => e.channels.includes(c.number));
          const key = (cs: ChannelInfo[]) => cs.map((c) => c.number + label(c)).join();
          if (chans && key(chans) !== key(data.channels)) data.reset(chans);
        }
        render();
        break;
      case "verbund":
        state.verbund = e.verbund;
        verbund?.zeige(e.verbund);
        render();
        break;
      case "library":
        sammlungGeaendert();
        break;
      case "cleared":
        state.lauf++;
        if (state.device) data.reset(state.device.channels.filter((c) => state.selected.has(c.number)));
        render();
        break;
      case "samples":
        data.add(e.data);
        fuehrung.neueWerte();
        dirty = true;
        // The last values arrive after the stop: update count and result.
        if (!state.running) render();
        break;
      case "error":
        toast(e.message);
        break;
      case "trace":
        state.trace = e.active;
        if (e.active) state.traceUsed = true;
        render();
        break;
    }
  });
}

window.addEventListener("resize", () => (dirty = true));

(async () => {
  const station = await detectStation();
  if (station === "gesperrt") return zeigeZugang($("#app"));
  if (station) void ladeNetz().then((n) => { netz = n; render(); });
  backend = station ? new StationBackend() : new BrowserBackend();
  baueSammlung();
  shell();
  wire(backend);
  render();
  pruefeEinladung();
  window.addEventListener("hashchange", pruefeEinladung);
  requestAnimationFrame(frame);
})();
