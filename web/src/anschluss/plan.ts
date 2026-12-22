// What goes where: sockets and steps for each kind of device and experiment.
// Drawn by zeichnung.ts. No DOM, tested in test/anschluss.test.ts.

import type { Groesse, Versuch } from "../katalog/versuche.ts";
import type { ChannelInfo, Connected } from "../types.ts";

export type Bauart = "kabel" | "thermometer" | "bewegung" | "stick" | "mehrkanal" | "modul1" | "modul2";
export type Umgebung = "station" | "browser" | "android";

/** Neutral names: users recognise their device by the picture. */
export const GERAETE: { art: Bauart; name: string; merkmal: string }[] = [
  { art: "kabel", name: "Sensor mit eigenem USB oder Bluetooth", merkmal: "Der Sensor kommt direkt an den Computer." },
  { art: "thermometer", name: "USB-Thermometer", merkmal: "Metallstab mit USB-Stecker." },
  { art: "bewegung", name: "USB-Bewegungssensor", merkmal: "Klappbarer Kopf mit rundem Gitter." },
  { art: "stick", name: "Kleines Interface für einen Sensor", merkmal: "USB-Kabel auf der einen, eine Buchse auf der anderen Seite." },
  { art: "mehrkanal", name: "Interface mit CH 1 bis CH 4", merkmal: "Längliches Gehäuse, vier Buchsen in einer Reihe." },
  { art: "modul1", name: "Messmodul, Buchsen rechts", merkmal: "Hohes Gehäuse, rote und blaue Buchsen rechts." },
  { art: "modul2", name: "Messmodul 2, Buchsen links", merkmal: "Hohes Gehäuse, rote und blaue Buchsen links." },
];

export type SensorArt =
  | "weg" | "kraft" | "beschleunigung" | "temperatur" | "druck" | "spannung" | "strom" | "ph" | "leitfaehigkeit"
  | "licht" | "magnet" | "co2" | "puls" | "koerper" | "kolorimeter" | "uv" | "blutdruck" | "atem" | "feuchte";

const ARTEN: Record<string, SensorArt> = {
  Abstand: "weg", Kraft: "kraft", Beschleunigung: "beschleunigung", Temperatur: "temperatur", Druck: "druck", Spannung: "spannung",
  Stromstärke: "strom", "pH-Wert": "ph", Leitfähigkeit: "leitfaehigkeit", Beleuchtungsstärke: "licht", Magnetfeld: "magnet",
  "CO₂-Gehalt": "co2", Herzfrequenz: "puls", Körperspannung: "koerper", Transmission: "kolorimeter", "UV-Strahlung": "uv",
  Manschettendruck: "blutdruck", Atemstrom: "atem", Luftfeuchte: "feuchte",
};

export function sensorArt(g: Groesse): SensorArt {
  const a = ARTEN[g.name];
  if (!a) throw new Error(`Keine Zeichnung für ${g.name}`);
  return a;
}

/** Socket ids; for the modules input A/B with current (`i`) or voltage (`u`). */
export type Buchse = "ch1" | "ch2" | "ch3" | "ch4" | "dig1" | "dig2" | "Ai" | "Au" | "Bu" | "eine";

export const BUCHSE_NAME: Record<Buchse, string> = {
  ch1: "CH 1", ch2: "CH 2", ch3: "CH 3", ch4: "CH 4", dig1: "DIG/SONIC 1", dig2: "DIG/SONIC 2",
  Ai: "Eingang A, Strom I", Au: "Eingang A, Spannung U", Bu: "Eingang B, Spannung U", eine: "die Buchse",
};

export interface Anschluss {
  art: SensorArt;
  name: string;
  /** null: the sensor is the device itself. */
  buchse: Buchse | null;
}

export type Plan =
  | { geht: false; grund: string }
  | { geht: true; bauart: Bauart; anschluesse: Anschluss[]; kabellos: boolean; schritte: string[]; hinweis?: string };

const kurz = (g: Groesse) => g.sensor.replace(/ (oder|mit) .*| \(.*/, "");
const nein = (grund: string): Plan => ({ geht: false, grund });

/**
 * `kanaele`: channels already found on the connected device, in the order of
 * `v.groessen`; the picture then shows exactly these sockets.
 */
export function plane(bauart: Bauart, v: Versuch, umgebung: Umgebung, kanaele: (ChannelInfo | null)[] = []): Plan {
  const p = planeGeraet(bauart, v, kanaele);
  // First whether the device fits at all, then whether it works from here.
  if (!p.geht) return p;
  if (umgebung === "browser" && !["kabel", "thermometer"].includes(bauart))
    return nein("Dieses Gerät geht nicht direkt im Browser. Dafür das Programm Messbar auf dem Computer starten.");
  if (umgebung === "android" && bauart === "mehrkanal") return nein("Dieses Gerät geht am Tablet oder Handy noch nicht, nur am Computer.");
  return p;
}

function planeGeraet(bauart: Bauart, v: Versuch, kanaele: (ChannelInfo | null)[]): Plan {
  const arten = v.groessen.map(sensorArt);
  const elektrisch = arten.every((a) => a === "spannung" || a === "strom");
  if (v.kabellos && bauart !== "kabel") return nein("Der Sensor bewegt sich mit. Dafür braucht man einen Sensor mit Bluetooth.");
  const fertig = (buchsen: (Buchse | null)[], schritte: string[], hinweis?: string, groessen = v.groessen): Plan => ({
    geht: true, bauart, kabellos: v.kabellos ?? false, schritte, hinweis,
    anschluesse: groessen.map((g, i) => ({ art: sensorArt(g), name: kurz(g), buchse: buchsen[i] })),
  });
  const usb = "USB-Stecker in den Computer stecken.";

  switch (bauart) {
    case "kabel": {
      if (new Set(arten).size < arten.length)
        return nein("Der Versuch braucht zwei gleiche Sensoren. Messbar verbindet aber immer nur ein Gerät: Dafür ein Interface mit mehreren Buchsen verwenden.");
      if (arten.length > 1)
        return fertig(
          arten.map(() => null),
          ["Du brauchst einen einzigen Sensor, der alles zugleich misst.", v.kabellos ? "Sensor einschalten." : "Sensor mit dem USB-Kabel an den Computer stecken oder für Bluetooth einschalten."],
          "Messbar verbindet immer nur ein Gerät. Zwei einzelne Sensoren gehen nur an einem Interface mit mehreren Buchsen.",
        );
      return fertig(
        [null],
        [v.kabellos ? "Sensor einschalten. Er verbindet sich über Bluetooth." : `${kurz(v.groessen[0])} mit dem USB-Kabel an den Computer stecken oder für Bluetooth einschalten.`],
        elektrisch ? `${KLEINSPANNUNG} Höchstwert auf dem Sensor beachten.` : undefined,
      );
    }
    case "thermometer":
      if (arten.some((a) => a !== "temperatur")) return nein("Dieses Gerät misst nur Temperatur.");
      if (arten.length > 1) return nein("Dieses Gerät misst nur eine Temperatur, der Versuch braucht zwei.");
      return fertig([null], [usb]);
    case "bewegung":
      if (arten.some((a) => a !== "weg")) return nein("Dieses Gerät misst nur Abstände.");
      if (arten.length > 1) return nein("Dieses Gerät misst nur einen Abstand, der Versuch braucht zwei.");
      return fertig([null], ["Kopf aufklappen und auf das Ziel richten.", usb]);
    case "stick":
      if (arten.length > 1) return nein("Dieses Gerät hat nur eine Buchse, der Versuch braucht zwei Sensoren.");
      if (arten[0] === "weg") return nein("Der Stecker von Bewegungssensoren passt nicht in dieses Gerät.");
      return fertig(["eine"], [`${kurz(v.groessen[0])}: Stecker in die Buchse stecken, bis es klickt.`, usb], elektrisch ? ZEHN_VOLT : undefined);
    case "mehrkanal": {
      const frei: Record<"ch" | "dig", Buchse[]> = { ch: ["ch1", "ch2", "ch3", "ch4"], dig: ["dig1", "dig2"] };
      // Current first: the drawing has it on top, so the cables do not cross.
      const folge = arten.map((_, i) => i).sort((a, b) => Number(arten[b] === "strom") - Number(arten[a] === "strom"));
      const groessen = folge.map((i) => v.groessen[i]);
      const buchsen = verteile(groessen.map((g) => (sensorArt(g) === "weg" ? frei.dig : frei.ch)), folge.map((i) => (kanaele[i] ? buchseAusKanal(kanaele[i]) : null)));
      return fertig(
        buchsen,
        [
          ...groessen.map((g, i) => `${kurz(g)}: Stecker in Buchse „${BUCHSE_NAME[buchsen[i]!]}“ stecken, bis es klickt.`),
          "Netzteil einstecken oder Batterien einlegen. Das Gerät piept kurz.",
          "USB-Kabel vom Gerät zum Computer stecken. Die USB-Buchse liegt hinter der Schiebeklappe.",
        ],
        arten.includes("spannung") ? ZEHN_VOLT : undefined,
        groessen,
      );
    }
    case "modul1":
    case "modul2": {
      if (!elektrisch)
        return nein("Mit diesem Gerät misst Messbar bisher nur Spannung und Strom. Aufgesteckte Sensorboxen werden noch nicht umgerechnet.");
      // Current and voltage share input A: with both, the voltage goes to B.
      const strom = arten.includes("strom");
      const buchsen = verteile(arten.map((a): Buchse[] => (a === "strom" ? ["Ai"] : strom ? ["Bu"] : ["Au", "Bu"])), kanaele.map((c) => (c ? buchseAusKanal(c) : null)));
      const kabel = strom
        ? [
            "Strom, Eingang A: Kabel vom Pluspol des Netzgeräts in die rote Buchse „I“. Zweites Kabel von der blauen Buchse zum Bauteil.",
            "Vom Bauteil ein Kabel zurück zum Minuspol des Netzgeräts.",
            "Spannung, Eingang B: beide Enden des Bauteils mit der roten und der blauen Buchse verbinden.",
          ]
        : [`Beide Enden des Bauteils mit der roten Buchse „U“ und der blauen Buchse bei Eingang ${buchsen[0]![0]} verbinden.`];
      return fertig(buchsen, [...kabel, "Netzteil des Messmoduls einstecken.", "USB-Kabel vom Messmodul zum Computer stecken."], KLEINSPANNUNG);
    }
  }
}

const KLEINSPANNUNG = "Nur Batterien oder ein Netzgerät für Kleinspannung verwenden, niemals die Steckdose.";
const ZEHN_VOLT = `${KLEINSPANNUNG} Höchstens 10 V.`;

/** Sockets already in use stay; the others get the next free one. */
function verteile(erlaubt: Buchse[][], belegt: (Buchse | null)[]): Buchse[] {
  const benutzt = new Set(belegt.filter((b) => b !== null));
  return erlaubt.map((liste, i) => {
    const b = belegt[i] ?? liste.find((x) => !benutzt.has(x)) ?? liste[0];
    benutzt.add(b);
    return b;
  });
}

/** Socket behind a channel, from the names the drivers give. */
export function buchseAusKanal(c: ChannelInfo): Buchse | null {
  let m = /^Eingang ([1-4]):/.exec(c.name);
  if (m) return `ch${m[1]}` as Buchse;
  m = /^Abstand ([12])$/.exec(c.name);
  if (m) return `dig${m[1]}` as Buchse;
  m = /(Spannung|Stromstärke) ([AB])$/.exec(c.name);
  if (m) return m[1] === "Stromstärke" ? "Ai" : (`${m[2]}u` as Buchse);
  return null;
}

/** Kind of the connected device; `null` if there is no picture for it. */
export function erkenne(d: Connected): Bauart | null {
  const { driver = "", id = "" } = d.descriptor ?? {};
  if (driver.startsWith("gdx") || d.descriptor?.transport === "bluetooth") return "kabel";
  const pid = /:([0-9a-f]{4})@/.exec(id)?.[1];
  if (driver === "skip8-usb") return pid === "0002" ? "thermometer" : pid === "0004" ? "bewegung" : pid === "0003" ? "stick" : null;
  if (d.channels.some((c) => /^Eingang [1-4]:/.test(c.name))) return "mehrkanal";
  const u = d.channels.find((c) => /Spannung [AB]$/.test(c.name));
  // The second generation has a much larger voltage range.
  if (u && !/Sensorspannung/.test(u.name)) return (u.range?.[1] ?? 0) > 200 ? "modul2" : "modul1";
  return null;
}
