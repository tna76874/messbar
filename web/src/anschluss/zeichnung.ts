// Connection drawings as SVG text: our own simplified pictures, one style for
// all devices. Colours come from the page (light and dark); meaning never
// depends on colour alone. Only fixed texts of plan.ts end up in here.

import type { Bauart, Buchse, Plan, SensorArt } from "./plan.ts";

type P = [number, number];
const C = { linie: "var(--fg)", flaeche: "var(--panel)", grau: "var(--grid)", matt: "var(--fg-muted)", an: "var(--accent)", rot: "#d92d3a", blau: "#2f6fe0" };

const rect = (x: number, y: number, w: number, h: number, r = 6, f = C.flaeche, s = C.linie, b = 2.5) =>
  `<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="${r}" fill="${f}" stroke="${s}" stroke-width="${b}"/>`;
const kreis = (x: number, y: number, r: number, f = C.flaeche, s = C.linie, b = 2.5) => `<circle cx="${x}" cy="${y}" r="${r}" fill="${f}" stroke="${s}" stroke-width="${b}"/>`;
const pfad = (d: string, s = C.linie, b = 2.5, f = "none", extra = "") =>
  `<path d="${d}" fill="${f}" stroke="${s}" stroke-width="${b}" stroke-linecap="round" stroke-linejoin="round" ${extra}/>`;
const text = (x: number, y: number, t: string, o: { g?: number; a?: "start" | "middle" | "end"; f?: string; fett?: boolean } = {}) =>
  `<text x="${x}" y="${y}" font-size="${o.g ?? 17}" text-anchor="${o.a ?? "middle"}" fill="${o.f ?? C.linie}"${o.fett ? ' font-weight="700"' : ""}>${t}</text>`;
const gruppe = (x: number, y: number, inhalt: string, s = 1) => `<g transform="translate(${x} ${y}) scale(${s})">${inhalt}</g>`;

/** Cable with an outline, so that crossings stay readable. */
const kabel = (d: string, farbe = C.linie) => pfad(d, C.flaeche, 9) + pfad(d, farbe, 4.5);
const bogen = ([x0, y0]: P, [x1, y1]: P) => {
  const m = (x0 + x1) / 2;
  return `M${x0} ${y0}C${m} ${y0} ${m} ${y1} ${x1} ${y1}`;
};
/** Step number, the same as in the list below the picture. */
const nummer = (x: number, y: number, n: number) => kreis(x, y, 15, C.an, C.flaeche, 3) + text(x, y + 6.5, String(n), { g: 18, f: C.flaeche, fett: true });

/** Sensors, 170 × 90, cable leaves at (170, 45). */
const SENSOREN: Record<SensorArt, string> = {
  temperatur: rect(92, 32, 78, 26, 12, C.grau) + pfad("M92 45H8", C.linie, 7) + pfad("M92 45H10", C.grau, 2.5),
  ph: rect(100, 28, 70, 34, 6, C.grau) + rect(28, 34, 72, 22, 4) + kreis(22, 45, 13) + text(135, 51, "pH", { fett: true }),
  leitfaehigkeit: rect(100, 28, 70, 34, 6, C.grau) + rect(8, 33, 92, 24, 5) + rect(20, 40, 30, 10, 2, C.linie) + text(135, 51, "µS", { fett: true }),
  weg: rect(60, 8, 110, 74, 10, C.grau) + kreis(105, 45, 27) + kreis(105, 45, 17, "none") + kreis(105, 45, 7, "none") + pfad("M44 25Q30 45 44 65M28 17Q8 45 28 73", C.an, 3),
  kraft: rect(62, 18, 108, 54, 8, C.grau) + pfad("M62 45H44M44 45a12 12 0 1 1 -12 12", C.linie, 4.5) + text(116, 53, "N", { g: 24, fett: true }),
  beschleunigung: rect(85, 15, 85, 60, 8, C.grau) + pfad("M72 45H18M32 33L16 45L32 57", C.an, 5) + text(127, 52, "a", { g: 24, fett: true }),
  druck: rect(92, 20, 78, 50, 8, C.grau) + pfad("M92 45H78") + rect(18, 34, 60, 22, 3) + pfad("M44 34V56M44 45H4M4 34V56", C.linie, 4) + text(131, 52, "kPa", { fett: true }),
  licht: rect(74, 30, 96, 30, 8, C.grau) + kreis(28, 45, 11, "none", C.an, 3) + pfad("M28 24V17M28 66V73M13 30L8 25M13 60L8 65M43 30L48 25M43 60L48 65M49 45H64", C.an, 3),
  uv: rect(74, 30, 96, 30, 8, C.grau) + text(122, 52, "UV", { fett: true }) + pfad("M12 22L62 40M12 45H62M12 68L62 50", C.an, 3),
  magnet: rect(74, 32, 96, 26, 6, C.grau) + rect(62, 38, 14, 14, 2, C.linie) + rect(6, 30, 22, 30, 2, C.rot) + rect(28, 30, 22, 30, 2, C.blau) + text(17, 51, "N", { g: 15, f: "#fff", fett: true }) + text(39, 51, "S", { g: 15, f: "#fff", fett: true }),
  co2: rect(90, 20, 80, 50, 8, C.grau) + rect(14, 28, 76, 34, 5) + [28, 44, 60, 76].map((x) => kreis(x, 38, 3, C.linie) + kreis(x, 52, 3, C.linie)).join("") + text(130, 52, "CO₂", { fett: true }),
  puls: rect(90, 24, 80, 42, 8, C.grau) + pfad("M48 70C10 46 14 18 34 18C44 18 48 28 48 32C48 28 52 18 62 18C82 18 86 46 48 70Z", C.rot, 3) + pfad("M22 44H38L44 32L52 56L58 44H74", C.linie, 2.5) + pfad("M76 45H90"),
  koerper: rect(100, 22, 70, 46, 8, C.grau) + [14, 45, 76].map((y) => pfad(`M100 45C70 45 60 ${y} 30 ${y}`) + kreis(22, y, 10)).join("") + text(135, 51, "mV", { fett: true }),
  kolorimeter: rect(20, 14, 150, 62, 10, C.grau) + rect(48, 4, 26, 40, 3, C.flaeche) + rect(48, 22, 26, 22, 3, C.an) + text(122, 53, "% T", { g: 20, fett: true }),
  blutdruck: rect(100, 24, 70, 42, 8, C.grau) + rect(8, 14, 64, 44, 14) + pfad("M30 14V58M72 36C84 36 84 45 100 45") + pfad("M50 58V66") + `<ellipse cx="50" cy="75" rx="18" ry="10" fill="${C.linie}"/>` + text(135, 51, "p", { g: 20, fett: true }),
  atem: rect(88, 36, 82, 24, 8, C.grau) + rect(48, 12, 40, 68, 8) + rect(6, 32, 42, 28, 6) + pfad("M58 30H78M58 45H78M58 60H78", C.an, 3),
  feuchte: rect(74, 30, 96, 30, 8, C.grau) + pfad("M36 16C54 40 58 48 58 56A22 20 0 0 1 14 56C14 48 18 40 36 16Z", C.an, 3) + text(36, 63, "%", { g: 18, fett: true }),
  spannung: rect(60, 6, 110, 78, 8, C.grau) + text(118, 55, "V", { g: 30, fett: true }),
  strom: rect(60, 6, 110, 78, 8, C.grau) + text(118, 55, "A", { g: 30, fett: true }),
};

const computer = (x: number, y: number) =>
  gruppe(x, y, rect(14, 0, 112, 76, 6) + rect(22, 8, 96, 60, 2, C.grau, C.matt, 1.5) + pfad("M28 58C44 58 48 20 66 24S86 48 112 38", C.an, 3.5) + pfad("M2 90L14 76H126L138 90Z", C.linie, 2.5, C.flaeche)) +
  text(x + 70, y + 114, "Computer");

const netzteil = (x: number, y: number) => rect(x, y, 62, 44, 6, C.linie) + pfad(`M${x + 20} ${y}v-14M${x + 42} ${y}v-14`, C.linie, 5) + text(x + 31, y + 66, "Netzteil");

const usbStecker = (x: number, y: number) => rect(x - 34, y - 11, 24, 22, 3, C.linie) + rect(x - 10, y - 8, 14, 16, 1, C.grau);

const MK = { x: 390, y: 40, w: 180, h: 360 };
const MO = { x: 400, y: 30, w: 170, h: 400 };

/** Where the cable goes in. */
function ort(b: Bauart, s: Buchse): P {
  if (b === "mehrkanal") {
    const n = Number(s.slice(-1));
    return s.startsWith("ch") ? [MK.x, MK.y + 60 * n] : [MK.x + MK.w, MK.y + 60 * n];
  }
  return [MO.x + (b === "modul1" ? 122 : 36), MO.y + { Ai: 88, Au: 116, Bu: 252 }[s as "Ai" | "Au" | "Bu"]];
}
/** The blue socket belonging to a red one. */
const masse = (b: Bauart, s: Buchse): P => [ort(b, s)[0], MO.y + (s === "Bu" ? 280 : 144)];

function geraet(b: Bauart, an: Set<Buchse>): string {
  if (b === "mehrkanal") {
    const { x, y, w, h } = MK;
    const buchse = (s: Buchse, name: string) => {
      const [bx, by] = ort(b, s);
      const links = bx === x;
      const aktiv = an.has(s);
      return rect(links ? bx - 3 : bx - 19, by - 14, 22, 28, 3, aktiv ? C.an : C.flaeche, aktiv ? C.an : C.linie, aktiv ? 5 : 2.5) +
        (links
          ? text(bx + 28, by + 6, name, { a: "start", fett: aktiv })
          : text(bx - 26, by - 2, "DIG/", { a: "end", g: 13, fett: aktiv }) + text(bx - 26, by + 13, name, { a: "end", g: 13, fett: aktiv }));
    };
    return rect(x, y, w, h, 22, C.grau) +
      [0, 1, 2].map((i) => kreis(x + 50 + i * 40, y + 26, 10)).join("") +
      buchse("ch1", "CH 1") + buchse("ch2", "CH 2") + buchse("ch3", "CH 3") + buchse("ch4", "CH 4") +
      buchse("dig1", "SONIC 1") + buchse("dig2", "SONIC 2") +
      rect(x + w - 16, y + 226, 19, 28, 3, C.linie) + text(x + w - 24, y + 246, "USB", { a: "end", g: 15 }) +
      kreis(x + 4, y + 310, 9, C.linie) + text(x + 24, y + 316, "Strom", { a: "start", g: 15 });
  }
  if (b === "stick") return rect(360, 85, 130, 64, 14, C.grau) + rect(357, 102, 24, 30, 3, C.an, C.an, 4);
  // Modules: the two generations differ in the side of the sockets.
  const { x, y, w, h } = MO;
  const zwei = b === "modul2";
  const px = ort(b, "Au")[0];
  const buchse = (py: number, farbe: string, name: string, aktiv: boolean) =>
    (aktiv ? kreis(px, py, 15, "none", C.an, 4) : "") + kreis(px, py, 10, farbe, C.linie, 2) + kreis(px, py, 3.5, C.linie) +
    (name ? text(px + 19, py + 5, name, { a: "start", g: 15, fett: aktiv }) : "");
  const A = an.has("Ai") || an.has("Au"), B = an.has("Bu");
  const feld = (o: number, hoch: number, aktiv: boolean) => rect(x + 12, y + o, w - 24, hoch, 5, C.grau, aktiv ? C.an : C.matt, aktiv ? 3 : 1);
  const schacht = (o: number) => rect(x + 112, y + o, 36, 15, 4, C.matt, C.linie, 2);
  return rect(x, y, w, h, 5) + rect(x + w, y + 6, 14, h - 18, 4, C.matt) +
    feld(28, 134, A) + feld(168, 130, B) + feld(306, 66, false) +
    text(x + 20, y + 50, "Eingang A", { a: "start", g: 13.5, fett: A }) + text(x + 20, y + 190, "Eingang B", { a: "start", g: 13.5, fett: B }) +
    schacht(36) + schacht(176) +
    buchse(y + 88, C.rot, "I", an.has("Ai")) + buchse(y + 116, C.rot, "U", an.has("Au")) + buchse(y + 144, C.blau, "", A) +
    buchse(y + 252, C.rot, "U", B) + buchse(y + 280, C.blau, "", B) +
    [60, 90, 120].map((o) => kreis(x + o, y + 326, 7, C.matt, C.linie, 1.5) + kreis(x + o, y + 352, 7, C.matt, C.linie, 1.5)).join("") +
    text(x + w / 2, y + 390, zwei ? "Messmodul 2" : "Messmodul", { g: 14, f: C.matt });
}

/** Series circuit with source; `i`/`u`: plus and minus terminal of the meter. */
function schaltung(i: [P, P] | null, u: [P, P], minus: string): string {
  const oben = i ? 262 : (u[0][1] + u[1][1]) / 2 - 40;
  const teil = rect(20, oben, 120, 80, 8, C.grau) + text(80, oben + 46, "Bauteil", { fett: true });
  let s = teil;
  if (i) {
    s += rect(20, 60, 120, 80, 8, C.grau) + text(74, 98, "Netzgerät", { g: 16, fett: true }) + text(74, 120, "0 bis 10 V", { g: 13, f: C.matt }) +
      kabel(`M20 100H8V${oben + 104}H80V${oben + 80}`, minus) + text(30, 134, "−", { g: 20, fett: true }) + text(128, 80, "+", { g: 20, fett: true }) +
      kabel(bogen([140, 78], i[0]), C.rot) + kabel(`M80 ${oben}V${oben - 40}Q80 ${oben - 56} 110 ${oben - 56}C200 ${oben - 56} 220 ${i[1][1]} ${i[1][0]} ${i[1][1]}`, minus);
  }
  return s + kabel(bogen([140, oben + 18], u[0]), C.rot) + kabel(bogen([140, oben + 62], u[1]), minus);
}

const svg = (box: string, label: string, inhalt: string) =>
  `<svg viewBox="${box}" role="img" aria-label="${label}" xmlns="http://www.w3.org/2000/svg" font-family="system-ui, sans-serif">${inhalt}</svg>`;

/** Voltage/current sensor box at (x, y); returns its terminals. */
function messkasten(x: number, y: number, art: "spannung" | "strom" | "beides"): { bild: string; plus: P; minus: P } {
  const zeichen = art === "beides" ? "V A" : art === "strom" ? "A" : "V";
  return {
    bild: rect(x, y, 90, 78, 8, C.grau) + text(x + 54, y + 48, zeichen, { g: art === "beides" ? 20 : 28, fett: true }) +
      text(x + 45, y + 98, art === "strom" ? "Stromsensor" : art === "spannung" ? "Spannungssensor" : "Sensor", { g: 15 }) +
      kreis(x, y + 20, 7, C.rot) + kreis(x, y + 58, 7, C.linie),
    plus: [x, y + 20], minus: [x, y + 58],
  };
}

export function zeichne(p: Extract<Plan, { geht: true }>): string {
  const label = p.schritte.map((s, i) => `Schritt ${i + 1}: ${s}`).join(" ").replaceAll('"', "").replaceAll("&", "und").replaceAll("<", "");
  const b = p.bauart;
  const elektrisch = p.anschluesse.every((a) => a.art === "spannung" || a.art === "strom");
  const name = (a: { name: string }, x: number, y: number) => text(x, y, a.name, { g: a.name.length > 20 ? 15 : 17 });

  if (b === "kabel" || b === "thermometer" || b === "bewegung") {
    const mehrere = p.anschluesse.length > 1;
    const a = p.anschluesse[0];
    let s = "", start: P;
    if (elektrisch) {
      const k = messkasten(250, 70, mehrere ? "beides" : (a.art as "spannung" | "strom"));
      s += schaltung(null, [k.plus, k.minus], C.linie) + k.bild;
      start = [340, 109];
    } else if (mehrere) {
      // One housing, several quantities.
      s += rect(20, 20, 250, 200, 16, C.flaeche, C.an, 3) + p.anschluesse.map((x, i) => gruppe(50, 32 + i * 92, SENSOREN[x.art], 0.9)).join("") + text(145, 246, "ein Sensor für beides", { fett: true });
      start = [270, 109];
    } else {
      s += gruppe(40, 50, SENSOREN[a.art], 1.3) + name(a, 150, 200);
      start = [261, 109];
    }
    const nr = p.schritte.length;
    if (p.kabellos) s += pfad("M300 80Q330 109 300 138M330 62Q376 109 330 156", C.an, 5) + pfad("M590 80Q560 109 590 138M560 62Q514 109 560 156", C.an, 5) + text(445, 115, "Bluetooth", { fett: true }) + nummer(445, 80, nr);
    else {
      s += kabel(`M${start[0]} ${start[1]}C400 ${start[1]} 460 124 600 124`) + usbStecker(626, 124) + text(560, 160, "USB", { fett: true }) + nummer(560, 92, nr);
      if (b === "bewegung") s += nummer(60, 60, 1);
      if (b === "kabel") s += pfad("M462 184Q474 196 462 208M474 176Q494 196 474 216", C.an, 4) + text(452, 202, "oder Bluetooth", { a: "end", g: 16 });
    }
    return svg("0 0 800 260", label, s + computer(640, 70));
  }

  if (b === "stick") {
    const a = p.anschluesse[0];
    let s: string, start: P;
    if (elektrisch) {
      const k = messkasten(215, 78, a.art as "spannung" | "strom");
      s = schaltung(null, [k.plus, k.minus], C.linie) + k.bild;
      start = [305, 117];
    } else {
      s = gruppe(20, 60, SENSOREN[a.art], 1.25) + name(a, 126, 205);
      start = [232, 117];
    }
    return svg("0 0 800 260", label, s + geraet(b, new Set(["eine"])) + kabel(`M${start[0]} ${start[1]}H362`) + nummer(334, 88, 1) + text(425, 178, "Interface") +
      kabel("M490 117C540 117 560 124 606 124") + usbStecker(626, 124) + text(570, 160, "USB", { fett: true }) + nummer(560, 90, 2) + computer(640, 70));
  }

  const an = new Set(p.anschluesse.map((a) => a.buchse!));
  let s = "";
  if (b === "mehrkanal") {
    s += geraet(b, an);
    const kasten = elektrisch
      ? p.anschluesse.map((a) => ({ a, k: messkasten(210, p.anschluesse.length === 1 ? 70 : a.art === "strom" ? 60 : 250, a.art as "spannung" | "strom") }))
      : [];
    if (elektrisch) {
      const f = (art: SensorArt) => kasten.find((x) => x.a.art === art)?.k;
      const i = f("strom"), u = f("spannung")!;
      s += schaltung(i ? [i.plus, i.minus] : null, [u.plus, u.minus], C.linie) + kasten.map((x) => x.k.bild).join("");
    }
    p.anschluesse.forEach((a, i) => {
      const ziel = ort(b, a.buchse!);
      let start: P;
      if (elektrisch) start = [300, kasten[i].k.plus[1] + 19];
      else {
        const y = 50 + i * 150;
        s += gruppe(20, y, SENSOREN[a.art]) + name(a, 115, y + 116);
        start = [190, y + 45];
      }
      if (ziel[0] === MK.x) s += kabel(bogen(start, ziel)) + nummer(ziel[0] - 26, ziel[1] - 22, i + 1);
      else {
        // The sockets for distance sensors are on the other long side.
        const oben = 22 - i * 12, rechts = ziel[0] + 24 + i * 14, gasse = 230 + i * 40;
        s += kabel(`M${start[0]} ${start[1]}H${gasse}V${oben}H${rechts}V${ziel[1]}H${ziel[0]}`) + nummer(ziel[0] + 60, ziel[1] + 4, i + 1);
      }
    });
    const n = p.anschluesse.length;
    s += netzteil(230, 392) + kabel(`M292 414C330 414 340 350 ${MK.x} 350`) + nummer(322, 366, n + 1) +
      kabel(`M${MK.x + MK.w} 280C600 280 590 244 620 244`) + usbStecker(646, 244) + nummer(600, 300, n + 2) + computer(652, 190);
    return svg("0 0 800 470", label, s);
  }

  s += geraet(b, an);
  const strom = p.anschluesse.find((a) => a.art === "strom");
  const u = p.anschluesse.find((a) => a.art === "spannung")!.buchse!;
  s += schaltung(strom ? [ort(b, "Ai"), masse(b, "Ai")] : null, [ort(b, u), masse(b, u)], C.blau);
  const n = p.schritte.length;
  s += strom ? nummer(250, 92, 1) + nummer(26, 236, 2) + nummer(250, 292, 3) : nummer(250, (ort(b, u)[1] + masse(b, u)[1]) / 2, 1);
  s += kabel(`M${MO.x + MO.w + 14} 130C610 130 600 134 620 134`) + usbStecker(646, 134) + nummer(606, 100, n) + computer(652, 80) +
    netzteil(690, 340) + kabel(`M${MO.x + MO.w + 14} 362H690`) + nummer(630, 340, n - 1);
  return svg("0 0 800 450", label, s);
}

/** Small picture for choosing the device. */
export function bild(b: Bauart): string {
  const leer = new Set<Buchse>();
  if (b === "mehrkanal") return svg("350 20 260 400", "", geraet(b, leer));
  if (b === "modul1" || b === "modul2") return svg("360 20 260 420", "", geraet(b, leer));
  if (b === "stick") return svg("280 50 320 140", "", kabel("M490 117H560") + usbStecker(576, 117) + geraet(b, leer));
  if (b === "thermometer") return svg("0 0 260 90", "", SENSOREN.temperatur + kabel("M170 45H222") + usbStecker(246, 45));
  if (b === "bewegung") return svg("0 0 260 90", "", SENSOREN.weg + kabel("M170 45H222") + usbStecker(246, 45));
  return svg("0 0 260 90", "", rect(10, 14, 110, 62, 12, C.grau) + text(65, 52, "Sensor", { fett: true }) + kabel("M120 45H176") + usbStecker(200, 45) + pfad("M222 32Q234 45 222 58M234 24Q252 45 234 66", C.an, 4));
}
