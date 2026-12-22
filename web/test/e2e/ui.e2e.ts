// End-to-end check of the web UI in headless Chromium:
//
// 1. Station: the real program with the demo device. Search, connect,
//    measure, a second client watching, stop, CSV export, diagnostic file,
//    disconnect, phone layout.
// 2. Group: two stations join, measure together and share their library.
// 3. Access code: another device in the network has to enter it.
// 4. Static page (web/dist-pages, as on GitHub Pages): direct mode, the
//    WebAssembly protocol module of the production build, demo measurement,
//    CSV and diagnostic file as browser downloads.
//
// Screenshots go to the output directory, also on failure.
//
//   npx tsx test/e2e/ui.e2e.ts <messbar binary> <chrome binary> <out dir> [part]
//   Parts (station, verbund, zugang, seite) may run at the same time, with an output
//   directory each.
//   (make e2e)

import { type ChildProcess, spawn } from "node:child_process";
import { readdirSync, readFileSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { networkInterfaces } from "node:os";
import { extname, join, resolve } from "node:path";
import { Chrome, type Page, sleep, until } from "./cdp.ts";

const [binArg, chromeBin, outArg, teil] = process.argv.slice(2);
if (!binArg || !chromeBin || !outArg || (teil && !["station", "verbund", "zugang", "seite"].includes(teil))) {
  console.error("Aufruf: ui.e2e.ts <messbar> <chrome> <ausgabeordner> [station|verbund|zugang|seite]");
  process.exit(2);
}
const bin = resolve(binArg);
const out = resolve(outArg);
const pagesDir = resolve(import.meta.dirname, "../../dist-pages");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });

const STATION_PORT = 8197;
const PAGES_PORT = 8198;
/** Two stations: this port and the next, 10 more for each other. */
const VERBUND_PORT = 8180;
const ZUGANG_PORT = 8170;
const procs: ChildProcess[] = [];
let chrome: Chrome | undefined;
process.on("exit", () => {
  chrome?.close();
  procs.forEach((p) => p.kill());
});

let current: Page | undefined;
let failed = false;

async function step(name: string, f: () => Promise<void>) {
  try {
    await f();
    console.log(`  ✓ ${name}`);
  } catch (e) {
    failed = true;
    console.log(`  ✗ ${name}\n      ${(e as Error).message}`);
    const shot = join(out, `fehler-${name.replace(/[^\wäöüß-]+/gi, "_")}.png`);
    await current?.screenshot(shot).catch(() => {});
    throw e;
  }
}

function assert(ok: unknown, msg: string): asserts ok {
  if (!ok) throw new Error(msg);
}

/** Pixels in the colour of the first series on canvas `id`. */
const plotPixels = (id: string) => `(() => {
  const c = document.getElementById(${JSON.stringify(id)});
  if (!c || !c.width) return 0;
  const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
  let n = 0;
  for (let i = 0; i < d.length; i += 4)
    if (Math.abs(d[i] - 15) < 40 && Math.abs(d[i + 1] - 92) < 40 && Math.abs(d[i + 2] - 140) < 40 && d[i + 3] > 200) n++;
  return n;
})()`;

const rows = async (p: Page) => Number((await p.text("#status")).match(/(\d+) Werte/)?.[1] ?? 0);

async function setPeriod(p: Page, ms: number) {
  await p.eval(`(() => {
    const i = document.querySelector(".period input[type=number]");
    i.value = "${ms}";
    i.dispatchEvent(new Event("change"));
  })()`);
}

/** Choose a file in a hidden file input. `parts`: strings or byte arrays. */
async function chooseFile(p: Page, input: string, name: string, bytes: Uint8Array) {
  await p.eval(`(() => {
    const t = new DataTransfer();
    t.items.add(new File([Uint8Array.from(${JSON.stringify([...bytes])})], ${JSON.stringify(name)}));
    const i = document.querySelector(${JSON.stringify(input)});
    i.files = t.files;
    i.dispatchEvent(new Event("change"));
  })()`);
}

// Self-made file in the shape of a real one.
const PROJEKT = `<Document><DataSet><DataSetName>Lauf A</DataSetName><DataSetPosition>1</DataSetPosition><DataSetLatest>1</DataSetLatest>
<DataColumn><ID>1</ID><DataObjectName>Zeit</DataObjectName><ColumnUnits>s</ColumnUnits><ColumnCells>
0
1
2
</ColumnCells></DataColumn>
<DataColumn><ID>2</ID><DataObjectName>Temperatur</DataObjectName><ColumnUnits>°C</ColumnUnits><ColumnCells>
20.5
Z1 1:
22
</ColumnCells></DataColumn></DataSet></Document>`;

function katalogDatei(): Uint8Array {
  const inhalt = new TextEncoder().encode(PROJEKT);
  const index = new TextEncoder().encode(JSON.stringify([
    { id: "test:eigene", von: "Eigene", titel: "Testmessung lokal", reihe: "Test", versuche: ["abkuehlung"], ab: 0, laenge: inhalt.length },
  ]));
  return Buffer.concat([Buffer.from("MESSBARKATALOG1\n"), new Uint8Array(new Uint32Array([index.length]).buffer), index, inhalt]);
}

const button = (label: string) => `[...document.querySelectorAll("button")].find((b) => b.offsetParent && b.textContent.includes(${JSON.stringify(label)}))`;

/** Catalogue, guided measurement in both modes, project files, own package. */
async function versuche(p: Page, tag: string, connect: () => Promise<void>) {
  await step("Katalog durchsuchen", async () => {
    await p.click("Versuche");
    await p.waitFor("Karten", `document.querySelectorAll("#katalog .card").length > 50`);
    await p.screenshot(join(out, `${tag}-katalog.png`));
    await p.eval(`(() => { const i = document.querySelector("#katalog input[type=search]"); i.value = "kuhlt ab"; i.dispatchEvent(new Event("input")); })()`);
    await p.waitFor("ein Treffer", `document.querySelectorAll("#katalog .card").length === 1`);
  });

  await step("Eigenen Katalog laden, bleibt nach Neuladen", async () => {
    await chooseFile(p, "#katalog-datei", "test.mbkatalog", katalogDatei());
    await p.waitFor("gespeichert", `document.querySelector(".paket").textContent.includes("1 Beispieldateien gespeichert")`);
    await p.eval(`location.reload()`);
    await p.waitFor("neu geladen", `document.querySelector("#nav-katalog") !== null && document.querySelector(".paket")?.textContent.includes("1 Beispieldateien gespeichert")`);
  });

  await step("Versuch wählen, Gerät verbinden", async () => {
    await p.click("Versuche");
    await p.click("Heißes Wasser kühlt ab");
    await p.waitFor("Schritt 1 aktiv", `document.querySelector(".schritt.jetzt h2")?.textContent === "Gerät anschließen"`);
    await p.click("USB-Thermometer");
    await p.waitFor("Anschlussbild", `document.querySelector(".anschlussbild svg")?.getAttribute("aria-label").includes("USB-Stecker") && document.querySelectorAll(".nummern li").length === 1`);
    await p.click("USB-Bewegungssensor");
    await p.waitFor("Begründung", `document.querySelector("#geht-nicht")?.textContent.includes("nur Abstände")`);
    await p.click("Interface mit CH 1 bis CH 4");
    await p.waitFor("passend zum Weg", tag === "station" ? `document.querySelector(".nummern").textContent.includes("CH 1")` : `document.querySelector("#geht-nicht").textContent.includes("Browser")`);
    await p.eval(`document.querySelector("#guide").scrollIntoView()`);
    await p.screenshot(join(out, `${tag}-anschluss.png`));
    await connect();
    await p.waitFor("Schritt 2 aktiv", `document.querySelector(".schritt.jetzt h2")?.textContent === "Messen"`);
    await p.screenshot(join(out, `${tag}-versuch.png`));
  });

  await step("Beispiel aus dem eigenen Katalog ansehen", async () => {
    await p.eval(`document.querySelector("#beispiele details").open = true`);
    await p.waitFor("Eintrag", `document.querySelector("#beispiele .originale")?.textContent.includes("Testmessung lokal")`);
    await p.eval(`[...document.querySelectorAll("#beispiele .originale li")].find((l) => l.textContent.includes("Testmessung lokal")).querySelector("button").click()`);
    await p.waitFor("Diagramm", `document.querySelector("#projekt h1")?.textContent === "Testmessung lokal" && ${plotPixels("projekt-0")} > 20`);
    await p.click("Zurück");
    await p.waitFor("wieder beim Versuch", `document.querySelector("#guide h1")?.textContent === "Heißes Wasser kühlt ab"`);
  });

  await step("Geführte Messung mit einem Klick", async () => {
    await p.click("Messung starten");
    await p.waitFor("Restzeit", `document.querySelector("#restzeit")?.textContent.includes("noch 20 Minuten")`);
    await until("2 Werte im Abstand von 2 s", async () => (await rows(p)) >= 2);
    await p.click("Vorzeitig beenden");
    await p.waitFor("Ergebnis", `document.querySelector(".schritt.jetzt h2")?.textContent === "Fertig"`);
  });

  await step("Messung endet von selbst", async () => {
    await p.click("Alle Versuche");
    await p.click("Kraftstoß");
    await p.click("Messung starten");
    await p.waitFor("von selbst fertig", `document.querySelector(".schritt.jetzt h2")?.textContent === "Fertig"`, 15_000);
    await p.screenshot(join(out, `${tag}-ergebnis.png`));
  });

  await step("Speichern und wiederfinden", async () => {
    await p.click("Speichern");
    await p.waitFor("gespeichert", `document.querySelector("#speichern")?.textContent === "✓ Gespeichert"`);
    await p.eval(`location.reload()`);
    await p.waitFor("neu geladen", `document.querySelector("#nav-sammlung") !== null && document.querySelector("#mode")?.textContent !== ""`);
    await p.eval(`document.querySelector("#nav-sammlung").click()`);
    const zeile = `[...document.querySelectorAll(".gespeichert li")].find((l) => l.textContent.includes("Kraftstoß"))`;
    await p.waitFor("Eintrag", `${zeile} !== undefined`);
    await p.screenshot(join(out, `${tag}-gespeichert.png`));
    const knopf = (name: string) => p.eval(`[...${zeile}.querySelectorAll("button")].find((b) => b.textContent === ${JSON.stringify(name)}).click()`);
    await knopf("Öffnen");
    await p.waitFor("Diagramm", `document.querySelector("#projekt h1")?.textContent.startsWith("Kraftstoß") && ${plotPixels("projekt-0")} > 200`);
    await p.click("Zurück");
    await p.waitFor("wieder in der Liste", `!document.querySelector("#sammlung").hidden && ${zeile} !== undefined`);
    await knopf("Als Datei");
    const datei = await chrome!.download(/^Kraftstoß_.*\.messbar$/);
    await knopf("Umbenennen");
    await p.waitFor("Namensfeld", `document.querySelector("#neuer-name") !== null`);
    await p.eval(`document.querySelector("#neuer-name").value = "Mein Kraftstoß"`);
    await p.click("Fertig");
    await p.waitFor("neuer Name", `${zeile}?.querySelector("strong").textContent === "Mein Kraftstoß"`);
    await knopf("Löschen");
    await p.waitFor("Rückfrage", `${zeile}?.textContent.includes("Endgültig löschen?")`);
    await p.click("Ja, löschen");
    await p.waitFor("gelöscht", `${zeile} === undefined`);
    // The exported file brings it back.
    await chooseFile(p, "#datei", "Zurück.messbar", new TextEncoder().encode(datei.text));
    await p.waitFor("Datei geöffnet", `document.querySelector("#projekt h1")?.textContent === "Zurück"`);
    await p.eval(`[...document.querySelectorAll("#projekt button")].find((b) => b.textContent === "Speichern").click()`);
    await p.waitFor("wieder gespeichert", `[...document.querySelectorAll("#projekt button")].some((b) => b.textContent === "✓ Gespeichert")`);
    await p.click("Versuche");
    await p.click("Das beste Mischungsverhältnis");
    if (tag === "browser") await connect();
    await p.waitFor("Gerät bereit", `document.querySelector(".schritt.jetzt h2")?.textContent === "Messen"`);
    await p.click("Alle Versuche");
  });

  await step("Punkte aufnehmen", async () => {
    await p.click("Das beste Mischungsverhältnis");
    await p.click("Messung starten");
    await p.waitFor("Eingabefeld", `document.querySelector("#punkt-x") !== null`);
    const punkt = async (x: string) => {
      await p.eval(`document.querySelector("#punkt-x").value = ${JSON.stringify(x)}`);
      await p.click("Wert übernehmen");
    };
    await until("Messwerte", async () => (await rows(p)) >= 2);
    await punkt("abc");
    await p.waitFor("Hinweis auf Tippfehler", `document.querySelector("#punkt-fehler").textContent.includes("Zahl")`);
    await punkt("10");
    await punkt("12,5");
    await p.waitFor("zwei Zeilen", `document.querySelectorAll("#guide tbody tr").length === 2`);
    await p.click("■ Fertig");
    await p.waitFor("Ergebnis", `document.querySelector(".schritt.jetzt h2")?.textContent === "Fertig"`);
    await p.screenshot(join(out, `${tag}-punkte.png`));
    await p.click("CSV (Excel/LibreOffice)");
    const csv = await chrome!.download(/^stoffmengenverhaeltnis-.*\.csv$/);
    const zeilen = csv.text.replace(/^\ufeff/, "").trimEnd().split("\n");
    assert(zeilen[0] === "Volumen Lösung A (mL);Temperatur (°C)" && /^12,5;\d+,\d+$/.test(zeilen[2]), zeilen.join(" | "));
  });

  await step("Fehlender Sensor wird genannt", async () => {
    await p.click("Alle Versuche");
    await p.click("Druck und Volumen (Boyle-Mariotte)");
    await p.waitFor("Hinweis", `document.querySelector(".bedarf").textContent.includes("nicht gefunden. Nötig: Gasdrucksensor")`);
    assert(await p.eval(`${button("Messung starten")}.disabled`), "Start müsste gesperrt sein");
  });

  await step("Projektdatei öffnen", async () => {
    await chooseFile(p, "#datei", "Kühlung.cmbl", new TextEncoder().encode(PROJEKT));
    await p.waitFor("Anzeige", `document.querySelector("#projekt h1")?.textContent === "Kühlung"`);
    await p.screenshot(join(out, `${tag}-projekt.png`));
    await p.click("CSV (international)");
    const csv = await chrome!.download(/^Kühlung-.*\.csv$/);
    assert(csv.text.replace(/^\ufeff/, "") === "Zeit (s),Temperatur (°C)\n0,20.5\n1,\n2,22\n", csv.text);
    await chooseFile(p, "#datei", "foto.png", new Uint8Array([137, 80, 78, 71, 0, 1]));
    await p.waitFor("Fehlermeldung", `document.querySelector("#toasts").textContent.includes("kennt Messbar nicht")`);
    await p.click("Messen");
  });
}

async function noErrors(...pages: Page[]) {
  const errors = pages.flatMap((p) => p.errors);
  assert(errors.length === 0, errors.join("\n      "));
}

// ---------------------------------------------------------------- station

async function station() {
  console.log("Messstation (Demo-Gerät):");
  // A folder of its own: never the user's library.
  const daten = join(out, "daten");
  rmSync(daten, { recursive: true, force: true });
  procs.push(spawn(bin, ["--demo", "serve", "--daten", daten, "--listen", `127.0.0.1:${STATION_PORT}`, "--no-browser"], { stdio: "ignore" }));
  const base = `http://127.0.0.1:${STATION_PORT}/`;
  await until("Station startet", async () => (await fetch(base + "api/info")).ok);

  const p = await chrome!.page(base);
  current = p;
  await step("Oberfläche erkennt die Station", async () => {
    await p.waitFor("Modus-Anzeige", `document.querySelector("#mode")?.textContent.startsWith("Station")`);
    assert((await p.text("#status")) === "kein Gerät verbunden", await p.text("#status"));
  });

  await step("Diagnose einschalten", async () => {
    await p.eval(`document.querySelector("#diag-panel summary").click()`);
    await p.eval(`document.querySelector("#diag-panel input[type=checkbox]").click()`);
    await p.waitFor("Station zeichnet auf", `fetch("api/status").then((r) => r.json()).then((s) => s.trace)`);
    await p.waitFor("Anzeige „zeichnet auf“", `document.querySelector("#diag-panel .rec") !== null`);
  });

  await step("Gerät suchen und verbinden", async () => {
    await p.click("Geräte suchen");
    await p.waitFor("Demo-Gerät in der Liste", `document.querySelector("ul.devices")?.textContent.includes("Demo-Messgerät")`, 20_000);
    await p.click("Demo-Messgerät");
    await p.waitFor("Gerät verbunden", `document.querySelector(".device strong")?.textContent === "Demo-Messgerät"`);
    const checked = await p.eval<string[]>(
      `[...document.querySelectorAll(".channels label")].filter((l) => l.querySelector("input").checked).map((l) => l.textContent)`,
    );
    assert(checked.length === 1 && checked[0] === "Temperatur (°C)", `Standardkanal: ${checked}`);
  });

  await step("Messen", async () => {
    await setPeriod(p, 50);
    await p.click("Start");
    await p.waitFor("Messung läuft", `document.querySelector("#status").textContent.includes("Messung läuft")`);
    await p.waitFor("Intervall 50 ms", `document.querySelector("#status").textContent.includes("Intervall 50 ms")`);
    await until("20 Messwerte", async () => (await rows(p)) >= 20);
    const value = await p.text("#v1");
    assert(/^\d+,\d+$/.test(value), `Kachel zeigt „${value}“`);
    await p.waitFor("Diagramm gezeichnet", `${plotPixels("p1")} > 50`);
  });

  const viewer = await chrome!.page(base);
  await step("Zweiter Client sieht dieselbe Messung", async () => {
    current = viewer;
    await viewer.waitFor("Messung läuft beim Zuschauer", `document.querySelector("#status").textContent.includes("Messung läuft")`);
    await viewer.waitFor("Werte beim Zuschauer", `document.querySelector("#v1")?.textContent !== "–"`);
    // The late client got the backlog: about as many rows as the first one.
    const [a, b] = [await rows(p), await rows(viewer)];
    assert(b > 0 && b >= a - 10, `Zuschauer ${b} Werte, Lehrkraft ${a}`);
    current = p;
  });
  await p.screenshot(join(out, "station.png"));

  await step("Stoppen und CSV exportieren", async () => {
    await p.click("Stopp");
    await p.waitFor("Messung gestoppt", `!document.querySelector("#status").textContent.includes("läuft")`);
    await p.click("CSV (Excel/LibreOffice)");
    const csv = await chrome!.download(/^messung\.csv$/);
    const lines = csv.text.replace(/^\ufeff/, "").trimEnd().split("\n");
    assert(lines[0] === "Zeit (s);Temperatur (°C)", `Kopfzeile: ${lines[0]}`);
    assert(lines[2]?.startsWith("0,05;"), `zweite Messung bei 0,05 s: ${lines[2]}`);
    // Every value the station recorded reached the UI.
    await until(`Anzeige ${lines.length - 1} Werte wie in der Datei`, async () => (await rows(p)) === lines.length - 1, 3000);
  });

  await step("Diagnose speichern", async () => {
    await p.click("Diagnose speichern");
    const d = await chrome!.download(/^messbar-diagnose\.txt$/);
    assert(d.text.startsWith("# Messbar-Diagnose"), d.text.slice(0, 80));
    assert(d.text.includes("# Gerätesuche:"), "Gerätesuche fehlt in der Diagnose");
    await p.eval(`document.querySelector("#diag-panel input[type=checkbox]").click()`);
    await p.waitFor("Aufzeichnung aus", `fetch("api/status").then((r) => r.json()).then((s) => !s.trace)`);
  });

  await step("Trennen", async () => {
    await p.click("Trennen");
    await p.waitFor("wieder ohne Gerät", `document.querySelector("#status").textContent === "kein Gerät verbunden"`);
    await viewer.waitFor("Zuschauer sieht die Trennung", `document.querySelector("#status").textContent === "kein Gerät verbunden"`);
  });

  await versuche(p, "station", async () => {
    await p.click("Geräte suchen");
    await p.waitFor("Liste", `document.querySelector("#guide ul.devices li") !== null`, 20_000);
    await p.click("Demo-Messgerät");
  });
  await step("Demo wieder trennen", async () => {
    await p.click("Trennen");
    await p.waitFor("getrennt", `document.querySelector("#status").textContent === "kein Gerät verbunden"`);
  });

  await step("Handy-Ansicht ohne seitliches Scrollen", async () => {
    await p.viewport(390, 844, true);
    await p.click("Geräte suchen");
    await p.waitFor("Liste", `document.querySelector("ul.devices li") !== null`, 20_000);
    await p.click("Demo-Messgerät");
    await p.waitFor("verbunden", `document.querySelector(".device strong") !== null`);
    const [sw, w] = await p.eval<[number, number]>(`[document.documentElement.scrollWidth, innerWidth]`);
    await p.screenshot(join(out, "station-handy.png"));
    assert(sw <= w, `Seite ${sw} px breit bei ${w} px Bildschirm`);
  });

  await step("Keine JavaScript-Fehler", () => noErrors(p, viewer));
}

// ---------------------------------------------------------------- group

/** What the camera "sees": read by Chromium whenever the camera is opened. */
const kamerabild = join(out, "kamera.y4m");

/** Film the QR code shown on a page: 640 × 480, grey, code in the middle. */
async function filmeQr(p: Page) {
  const grau = await p.eval<string>(`(async () => {
    const bild = new Image();
    const svg = document.querySelector("#verbund-qr svg").cloneNode(true);
    svg.setAttribute("width", "400"); svg.setAttribute("height", "400");
    bild.src = "data:image/svg+xml," + encodeURIComponent(new XMLSerializer().serializeToString(svg));
    await bild.decode();
    const c = document.createElement("canvas"); c.width = 640; c.height = 480;
    const g = c.getContext("2d"); g.fillStyle = "#888"; g.fillRect(0, 0, 640, 480); g.drawImage(bild, 120, 40, 400, 400);
    const d = g.getImageData(0, 0, 640, 480).data; let s = "";
    for (let i = 0; i < d.length; i += 4) s += String.fromCharCode(16 + Math.round(d[i] * 219 / 255));
    return btoa(s);
  })()`);
  const bild = Buffer.concat([Buffer.from("FRAME\n"), Buffer.from(grau, "base64"), Buffer.alloc(640 * 480 / 2, 128)]);
  writeFileSync(kamerabild, Buffer.concat([Buffer.from("YUV4MPEG2 W640 H480 F10:1 Ip A1:1 C420jpeg\n"), bild, bild]));
}

async function verbund() {
  console.log("Verbund aus zwei Stationen:");
  const seiten: Page[] = [];
  for (const [i, name] of ["Fenster", "Tafel"].entries()) {
    const daten = join(out, `verbund-${i}`);
    rmSync(daten, { recursive: true, force: true });
    const http = VERBUND_PORT + i;
    procs.push(spawn(bin, [
      "--demo", "serve", "--daten", daten, "--listen", `127.0.0.1:${http}`, "--no-browser",
      "--station", name, "--verbund-port", String(http + 10),
    ], { stdio: "ignore" }));
    const base = `http://127.0.0.1:${http}/`;
    await until("Station startet", async () => (await fetch(base + "api/info")).ok);
    seiten.push(await chrome!.page(base));
  }
  const [a, b] = seiten;
  const kanaele = (p: Page) => p.eval<string[]>(`[...document.querySelectorAll(".channels label")].map((l) => l.textContent)`);

  await step("Gründen und mit Code beitreten", async () => {
    current = a;
    await a.waitFor("Oberfläche", `document.querySelector("#nav-verbund") !== null`);
    await a.eval(`document.querySelector("#nav-verbund").click()`);
    await a.waitFor("verwaltbar", `[...document.querySelectorAll("#verbund button")].some((b) => b.textContent === "Verbund gründen" && !b.disabled)`);
    await a.click("Verbund gründen");
    await a.waitFor("Code", `/^\\d{3} \\d{3}$/.test(document.querySelector("#verbund-anzeige")?.textContent)`);
    const code = await a.text("#verbund-anzeige");
    await a.screenshot(join(out, "verbund-code.png"));

    current = b;
    await b.waitFor("Oberfläche", `document.querySelector("#nav-verbund") !== null`);
    await b.eval(`document.querySelector("#nav-verbund").click()`);
    await b.waitFor("verwaltbar", `[...document.querySelectorAll("#verbund button")].some((b) => b.textContent === "Einem Verbund beitreten" && !b.disabled)`);
    await b.click("Einem Verbund beitreten");
    await b.waitFor("Suche fertig", `!document.querySelector("#verbund").textContent.includes("Suche nach Stationen") && !document.querySelector("#verbund [type=submit]").disabled`);
    await b.screenshot(join(out, "verbund-beitreten.png"));
    await b.eval(`(() => {
      document.querySelector("#verbund-adresse").value = "127.0.0.1:${VERBUND_PORT + 10}";
      document.querySelector("#verbund-code").value = ${JSON.stringify(code)};
      document.querySelector("#verbund [type=submit]").click();
    })()`);
    for (const p of seiten) {
      await p.waitFor("beide verbunden", `[...document.querySelectorAll("#verbund-liste li:not(.offline)")].length === 2 && document.querySelector("#verbund-liste").textContent.includes("verbunden")`, 15_000);
    }
    await b.screenshot(join(out, "verbund-liste.png"));
  });

  await step("Geräte beider Stationen von einer aus verbinden", async () => {
    current = a;
    await a.eval(`document.querySelector("#nav-messen").click()`);
    await b.eval(`document.querySelector("#nav-messen").click()`);
    const verbinde = async (station: string) => {
      await a.click("Geräte suchen");
      await a.waitFor("Gerät in der Liste", `[...document.querySelectorAll("ul.devices button")].some((b) => b.offsetParent && !b.disabled && b.textContent.includes("${station}"))`, 20_000);
      await a.eval(`[...document.querySelectorAll("ul.devices button")].find((b) => b.offsetParent && b.textContent.includes("${station}")).click()`);
    };
    await verbinde("Fenster");
    await a.waitFor("eigenes Gerät", `document.querySelector(".device strong") !== null`);
    await verbinde("Tafel");
    for (const p of seiten) {
      await until("6 Kanäle", async () => (await kanaele(p)).length === 6);
      const k = await kanaele(p);
      assert(k[0] === "Temperatur · Fenster (°C)" && k[3] === "Temperatur · Tafel (°C)", k.join(", "));
    }
  });

  await step("Gemeinsam messen, auf der anderen Station stoppen", async () => {
    await setPeriod(a, 50);
    await a.click("Start");
    for (const p of seiten) {
      await until("Werte", async () => (await rows(p)) >= 20);
      await p.waitFor("zwei Kacheln mit Werten", `[...document.querySelectorAll(".tile .value")].filter((v) => /\\d/.test(v.textContent)).length === 2`);
    }
    await a.screenshot(join(out, "verbund-messen.png"));
    await b.click("Stopp");
    for (const p of seiten) await p.waitFor("gestoppt", `!document.querySelector("#status").textContent.includes("läuft")`);
    await until("gleich viele Werte", async () => (await rows(a)) === (await rows(b)));
    const [x, y] = await Promise.all(seiten.map((p) => p.eval<string>(`fetch("api/export.csv").then((r) => r.text())`)));
    assert(x === y && x.split("\n")[1].split(",").length === 3, `${x.slice(0, 200)}\n${y.slice(0, 200)}`);
  });

  await step("Gespeichertes ist auf beiden Stationen", async () => {
    await a.click("Speichern");
    await b.eval(`document.querySelector("#nav-sammlung").click()`);
    await b.waitFor("Eintrag bei der anderen Station", `document.querySelector(".gespeichert li")?.textContent.includes("Messung")`);
  });

  await step("Verbund verlassen", async () => {
    current = b;
    await b.eval(`document.querySelector("#nav-verbund").click()`);
    await b.waitFor("Knopf", `[...document.querySelectorAll("#verbund button")].some((b) => b.textContent === "Verbund verlassen" && !b.disabled)`);
    await b.click("Verbund verlassen");
    await b.click("Ja, verlassen");
    await b.waitFor("wieder allein", `document.querySelector("#verbund").textContent.includes("Noch kein Verbund")`);
    await a.eval(`document.querySelector("#nav-verbund").click()`);
    await a.waitFor("nur noch eine Station", `document.querySelectorAll("#verbund-liste li").length === 1`);
  });

  await step("Einladung aus der Kamera-App erst nach Bestätigung", async () => {
    await b.eval(`location.hash = "#verbund?adresse=192.0.2.1:1&code=654321&name=Fremd"`);
    await b.waitFor("Vorschlag", `document.querySelector("#verbund-vorschlag")?.textContent.includes("Fremd")`);
    const felder = await b.eval<string>(`["#verbund-adresse", "#verbund-code"].map((s) => document.querySelector(s).value).join(" ") + location.hash`);
    assert(felder === "192.0.2.1:1 654321", felder);
    await b.click("Abbrechen");
  });

  await step("Mit dem QR-Code beitreten", async () => {
    current = a;
    await a.eval(`[...document.querySelectorAll("#verbund button")].find((b) => ["Neuer Code", "Weitere Station einladen"].includes(b.textContent)).click()`);
    await a.waitFor("QR-Code", `document.querySelector("#verbund-qr svg") !== null`);
    await a.screenshot(join(out, "verbund-qr.png"));
    await sleep(500); // the new code replaces the old picture
    await filmeQr(a);
    current = b;
    await b.click("Einem Verbund beitreten");
    await b.waitFor("Suche fertig", `[...document.querySelectorAll("#verbund button")].some((k) => k.textContent === "QR-Code scannen" && !k.disabled)`);
    await b.click("QR-Code scannen");
    for (const p of seiten) {
      await p.waitFor("wieder verbunden", `[...document.querySelectorAll("#verbund-liste li:not(.offline)")].length === 2`, 15_000);
    }
    assert(await b.eval(`document.querySelector("dialog") === null`), "Kamera noch offen");
  });

  await step("Keine JavaScript-Fehler", () => noErrors(a, b));
}

// ---------------------------------------------------------------- access code

async function zugang() {
  const ip = Object.values(networkInterfaces()).flat().find((i) => i && i.family === "IPv4" && !i.internal)?.address;
  if (!ip) {
    console.log("Zugangscode: übersprungen, dieser Rechner hat kein Netz.");
    return;
  }
  console.log("Zugangscode für andere Geräte:");
  const daten = join(out, "zugang");
  rmSync(daten, { recursive: true, force: true });
  procs.push(spawn(bin, ["--demo", "serve", "--daten", daten, "--listen", `0.0.0.0:${ZUGANG_PORT}`, "--no-browser", "--zugangscode", "123456"], { stdio: "ignore" }));
  await until("Station startet", async () => (await fetch(`http://127.0.0.1:${ZUGANG_PORT}/api/info`)).ok);
  const hier = await chrome!.page(`http://127.0.0.1:${ZUGANG_PORT}/`);
  // By its network address the same computer counts as another device.
  const dort = await chrome!.page(`http://${ip}:${ZUGANG_PORT}/`);

  await step("Am Rechner selbst frei, mit Adresse und Code für andere", async () => {
    current = hier;
    await hier.waitFor("Anzeige", `document.querySelector("#zugang-anzeige")?.textContent === "123 456"`);
    assert((await hier.text("#netz-panel")).includes(`http://${ip}:${ZUGANG_PORT}`), "Adresse fehlt");
    await hier.eval(`document.querySelector("#netz-panel details").open = true`);
    await hier.screenshot(join(out, "zugang-anzeige.png"));
  });

  await step("Anderes Gerät braucht den Code", async () => {
    current = dort;
    await dort.waitFor("Abfrage", `document.querySelector("#zugangscode") !== null`);
    const tippe = (code: string) => dort.eval(`(() => { document.querySelector("#zugangscode").value = "${code}"; document.querySelector(".zugang [type=submit]").click(); })()`);
    await tippe("111111");
    await dort.waitFor("Ablehnung", `document.querySelector("[role=alert]")?.textContent.includes("stimmt nicht")`);
    await dort.screenshot(join(out, "zugang-abfrage.png"));
    await tippe("123 456");
    await dort.waitFor("Oberfläche", `document.querySelector("#mode")?.textContent.startsWith("Station")`);
    await dort.click("Geräte suchen");
    await dort.waitFor("Demo-Gerät", `document.querySelector("ul.devices")?.textContent.includes("Demo-Messgerät")`, 20_000);
    await dort.click("Demo-Messgerät");
    for (const p of [hier, dort]) await p.waitFor("verbunden", `document.querySelector(".device strong") !== null`);
  });

  await step("Keine JavaScript-Fehler", () => noErrors(hier, dort));
}

// ---------------------------------------------------------------- static page

const MIME: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
  ".json": "application/json",
};

async function staticPage() {
  console.log("Statische Seite (direkt im Browser):");
  const server = createServer((req, res) => {
    const path = decodeURIComponent(new URL(req.url ?? "/", "http://x").pathname);
    const file = join(pagesDir, path.endsWith("/") ? path + "index.html" : path);
    try {
      const body = readFileSync(file);
      res.writeHead(200, { "content-type": MIME[extname(file)] ?? "application/octet-stream" });
      res.end(body);
    } catch {
      res.writeHead(404).end();
    }
  }).listen(PAGES_PORT, "127.0.0.1");
  process.on("exit", () => server.close());

  const p = await chrome!.page(`http://127.0.0.1:${PAGES_PORT}/`);
  current = p;
  await step("Oberfläche im Direktmodus", async () => {
    await p.waitFor("Modus-Anzeige", `document.querySelector("#mode")?.textContent === "Direkt im Browser"`);
    for (const label of ["USB-Gerät verbinden", "Bluetooth-Gerät verbinden", "Demo ohne Gerät"]) {
      assert(await p.eval(`[...document.querySelectorAll("button")].some((b) => b.textContent === ${JSON.stringify(label)})`), `Knopf ${label} fehlt`);
    }
  });

  await step("Protokollmodul (WebAssembly) im fertigen Build", async () => {
    const module = readdirSync(join(pagesDir, "assets")).find((f) => /^messbar_wasm-.*\.js$/.test(f));
    assert(module, "messbar_wasm-*.js fehlt in dist-pages/assets");
    // Opening a session must produce the first command for the device.
    const bytes = await p.eval<number[]>(`import("./assets/${module}").then(async (m) => {
      await m.default();
      const s = new m.Session("gdx-usb");
      s.set_now(0);
      s.open();
      return [...(s.take_output() ?? [])];
    })`);
    assert(bytes.includes(0x58) && bytes.includes(0x1a), `erstes Paket: ${bytes.map((b) => b.toString(16)).join(" ")}`);
  });

  await step("Demo messen", async () => {
    await p.eval(`document.querySelector("#diag-panel summary").click()`);
    await p.eval(`document.querySelector("#diag-panel input[type=checkbox]").click()`);
    await p.waitFor("Aufzeichnung läuft", `document.querySelector("#diag-panel .rec") !== null`);
    await p.click("Demo ohne Gerät");
    await p.waitFor("Demo verbunden", `document.querySelector(".device strong") !== null`);
    await p.click("Start");
    await until("10 Messwerte", async () => (await rows(p)) >= 10);
    await p.waitFor("Diagramm gezeichnet", `${plotPixels("p1")} > 50`);
    await p.screenshot(join(out, "browser.png"));
    await p.click("Stopp");
  });

  await step("CSV und Diagnose als Download", async () => {
    await p.click("CSV (international)");
    const csv = await chrome!.download(/^messung-.*\.csv$/);
    assert(csv.text.replace(/^\ufeff/, "").startsWith("Zeit (s),"), csv.text.slice(0, 40));
    await p.click("Diagnose speichern");
    const d = await chrome!.download(/^messbar-diagnose-.*\.txt$/);
    assert(d.text.startsWith("# Messbar-Diagnose"), d.text.slice(0, 80));
    assert(/# Version \d+\.\d+\.\d+, Browser /.test(d.text), "Versionszeile fehlt");
  });

  await step("Demo trennen", () => p.click("Trennen"));
  await versuche(p, "browser", () => p.click("Demo ohne Gerät"));

  await step("Keine JavaScript-Fehler", () => noErrors(p));
}

try {
  chrome = await Chrome.launch(chromeBin, out, [
    "--use-fake-ui-for-media-stream", // camera allowed without asking
    "--use-fake-device-for-media-stream",
    `--use-file-for-fake-video-capture=${kamerabild}`,
  ]);
  for (const [name, f] of Object.entries({ station, verbund, zugang, seite: staticPage })) if (!teil || teil === name) await f();
} catch {
  failed = true;
}
console.log(failed ? `\nFehlgeschlagen. Bildschirmfotos: ${out}` : `\nAlles in Ordnung. Bildschirmfotos: ${out}`);
process.exit(failed ? 1 : 0);
