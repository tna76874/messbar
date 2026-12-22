import { test } from "node:test";
import assert from "node:assert/strict";
import { type Bauart, erkenne, GERAETE, plane } from "../src/anschluss/plan.ts";
import { bild, zeichne } from "../src/anschluss/zeichnung.ts";
import { waehleKanaele } from "../src/katalog/logik.ts";
import { VERSUCHE } from "../src/katalog/versuche.ts";

const messbar = VERSUCHE.filter((v) => v.messung.art !== "ansehen");
const versuch = (id: string) => VERSUCHE.find((v) => v.id === id)!;
const kanal = (number: number, name: string, unit: string, max = 10, exclusive_with: number[] = []) => ({
  number, name, unit, default_enabled: false, min_period: 0.01, typical_period: 0.1, exclusive_with, range: [-max, max] as [number, number], uncertainty: null,
});

test("every device and experiment has a picture or a reason", () => {
  for (const v of messbar) {
    let geht = 0;
    for (const { art } of GERAETE) {
      const p = plane(art, v, "station");
      if (!p.geht) {
        assert.ok(p.grund.length > 20);
        continue;
      }
      geht++;
      const s = zeichne(p);
      assert.doesNotMatch(s, /NaN|undefined|null/, `${v.id} ${art}`);
      const buchsen = p.anschluesse.map((a) => a.buchse).filter(Boolean);
      assert.equal(new Set(buchsen).size, buchsen.length, `${v.id} ${art}: Buchse doppelt`);
      // Every numbered step has its number in the picture (one text says what to buy).
      if (!(art === "kabel" && v.groessen.length > 1))
        for (let i = 1; i <= p.schritte.length; i++) assert.ok(s.includes(`font-weight="700">${i}</text>`), `${v.id} ${art}: Nummer ${i} fehlt`);
    }
    assert.ok(geht > 0, v.id);
  }
  for (const { art } of GERAETE) assert.doesNotMatch(bild(art), /NaN|undefined/);
});

test("current goes to A, voltage to B", () => {
  const buchsen = (b: Bauart, id: string) => {
    const p = plane(b, versuch(id), "station");
    return p.geht ? p.anschluesse.map((a) => a.buchse) : p.grund;
  };
  assert.deepEqual(buchsen("modul1", "kennlinie"), ["Bu", "Ai"]);
  assert.deepEqual(buchsen("modul2", "kondensator"), ["Au"]);
  assert.match(String(buchsen("kabel", "stoss")), /zwei gleiche/);
  assert.deepEqual(buchsen("mehrkanal", "stoss"), ["dig1", "dig2"]);
  assert.deepEqual(buchsen("mehrkanal", "druck-temperatur"), ["ch1", "ch2"]);
  assert.match(String(buchsen("modul1", "abkuehlung")), /nur Spannung und Strom/);
  assert.match(String(buchsen("stick", "stoss")), /zwei Sensoren/);
  assert.match(String(buchsen("mehrkanal", "plattenteller")), /Bluetooth/);
  assert.equal(plane("mehrkanal", versuch("abkuehlung"), "browser").geht, false);
});

test("the picture shows the sockets in use, and the plan matches the choice of channels", () => {
  const modul = [kanal(1, "Spannung A", "V", 100, [2]), kanal(2, "Stromstärke A", "A", 3, [1]), kanal(3, "Spannung B", "V", 100)];
  const info = { name: "", model: null, serial: null, firmware: null, battery_percent: null };
  assert.equal(erkenne({ info, channels: modul }), "modul1");
  assert.equal(erkenne({ info, channels: [kanal(1, "Spannung A", "V", 610)] }), "modul2");
  assert.equal(erkenne({ info, channels: [kanal(1, "Temperatur", "°C")] }), null);
  assert.equal(erkenne({ descriptor: { id: "skip8-usb:0004@1", driver: "skip8-usb", transport: "usb" }, info, channels: [] }), "bewegung");
  const v = versuch("kennlinie");
  const p = plane("modul1", v, "station", waehleKanaele(v, modul));
  assert.deepEqual(p.geht && p.anschluesse.map((a) => a.buchse), ["Bu", "Ai"]);

  // Temperature sits in CH 3: the missing pressure sensor gets a free socket.
  const mk = [kanal(1, "Eingang 1: Spannung 0…5 V", "V"), kanal(3, "Eingang 3: Temperatur", "°C")];
  assert.equal(erkenne({ info, channels: mk }), "mehrkanal");
  const w = versuch("druck-temperatur");
  const q = plane("mehrkanal", w, "station", waehleKanaele(w, mk));
  assert.deepEqual(q.geht && q.anschluesse.map((a) => a.buchse), ["ch3", "ch1"]);
});
