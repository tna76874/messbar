import "./style.css";
import type { Backend } from "./backend/backend.ts";
import { BrowserBackend, browserSupport } from "./backend/browser.ts";
import { detectStation, StationBackend } from "./backend/station.ts";
import { DataSet } from "./data.ts";
import { drawPlot } from "./plot.ts";
import { type Connected, type DeviceDescriptor, label } from "./types.ts";

const COLORS = ["#0f5c8c", "#d1495b", "#2a9d8f", "#e9a03b", "#6a4c93", "#3d5a80"];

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
};
const data = new DataSet();
let backend: Backend;
let dirty = true;

const $ = <T extends HTMLElement>(sel: string) => document.querySelector(sel) as T;
const el = <K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & Record<string, unknown> = {},
  ...children: (Node | string | null | undefined | false)[]
) => {
  const e = document.createElement(tag);
  Object.assign(e, props);
  for (const c of children) if (c) e.append(c);
  return e;
};

function toast(message: string) {
  const t = el("div", { className: "toast", textContent: message });
  $("#toasts").append(t);
  setTimeout(() => t.remove(), 6000);
}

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
      el("span", { id: "mode", className: "badge" }),
      el("span", { id: "status", className: "status" }),
    ),
    el("main", {},
      el("aside", {},
        el("section", { className: "panel", id: "device-panel" }),
        el("section", { className: "panel", id: "measure-panel" }),
        el("section", { className: "panel diag", id: "diag-panel" }),
      ),
      el("section", { id: "view" },
        el("div", { id: "tiles" }),
        el("div", { id: "plots" }),
      ),
    ),
    el("div", { id: "toasts" }),
  );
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

  renderDevicePanel();
  renderMeasurePanel();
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
  saveBlob(backend.traceText?.() ?? "", "text/plain;charset=utf-8", "messbar-diagnose", "txt");
}

function saveBlob(text: string, type: string, prefix: string, ext: string) {
  const a = el("a", {
    href: URL.createObjectURL(new Blob([text], { type })),
    download: `${prefix}-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-")}.${ext}`,
  });
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

function fmtPeriod(p: number | null) {
  if (p == null) return "–";
  return p >= 1 ? `${String(p).replace(".", ",")} s` : `${Math.round(p * 1000)} ms`;
}

function renderDevicePanel() {
  const p = $("#device-panel");
  const children: (Node | string)[] = [el("h2", { textContent: "Gerät" })];
  if (state.device) {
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
  } else if (backend.kind === "station") {
    children.push(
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
    );
  } else {
    children.push(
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
    );
  }
  p.replaceChildren(...children);
}

function transportLabel(d: DeviceDescriptor) {
  const t = { usb: "USB", bluetooth: "Bluetooth", serial: "Seriell", network: "Netzwerk", simulated: "Simulation" }[d.transport];
  return d.rssi != null ? `${t} · ${d.rssi} dBm` : t;
}

function renderMeasurePanel() {
  const p = $("#measure-panel");
  if (!state.device) {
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
    el("button", { textContent: "CSV (Excel/LibreOffice)", disabled: !data.rows, onclick: () => download(true) }),
    el("button", { textContent: "CSV (international)", disabled: !data.rows, onclick: () => download(false) }),
  );
  p.replaceChildren(el("h2", { textContent: "Messung" }), list, period, windowSel, actions, el("h2", { textContent: "Export" }), exportRow);
}

function download(german: boolean) {
  if (backend.kind === "station") {
    // Served by the station: also works inside the Android app's WebView.
    location.href = `api/export.csv${german ? "?format=de" : ""}`;
    return;
  }
  saveBlob("\ufeff" + data.csv(german), "text/csv;charset=utf-8", "messung", "csv");
}

let viewKey = "";
function renderView() {
  const channels = data.channels;
  const key = channels.map((c) => c.number).join(",");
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
          textContent: state.device ? "Kanäle wählen und Start drücken." : "Zuerst ein Gerät verbinden.",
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
          if (state.device) {
            const chans = state.device.channels.filter((c) => e.channels.includes(c.number));
            if (chans.map((c) => c.number).join() !== data.channels.map((c) => c.number).join()) data.reset(chans);
          }
        }
        render();
        break;
      case "cleared":
        if (state.device) data.reset(state.device.channels.filter((c) => state.selected.has(c.number)));
        render();
        break;
      case "samples":
        data.add(e.data);
        dirty = true;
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
  backend = (await detectStation()) ? new StationBackend() : new BrowserBackend();
  shell();
  wire(backend);
  render();
  requestAnimationFrame(frame);
})();
