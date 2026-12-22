import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { mittelwert, normEinheit, originaleZu, sucheTrifft, waehleKanaele, zahl } from "../src/katalog/logik.ts";
import { dateiAus, lesePaket } from "../src/katalog/paket.ts";
import { VERSUCHE } from "../src/katalog/versuche.ts";
import type { ChannelInfo } from "../src/types.ts";

const ch = (number: number, name: string, unit: string, exclusive_with: number[] = [], default_enabled = false): ChannelInfo => ({
  number, name, unit, default_enabled, min_period: 0, typical_period: 0.1, exclusive_with, range: null, uncertainty: null,
});
const versuch = (id: string) => VERSUCHE.find((v) => v.id === id)!;
const nummern = (id: string, c: ChannelInfo[]) => waehleKanaele(versuch(id), c).map((x) => x?.number ?? null);

test("every catalogue entry is complete", () => {
  assert.equal(new Set(VERSUCHE.map((v) => v.id)).size, VERSUCHE.length);
  for (const v of VERSUCHE) {
    assert.ok(v.ziel && v.auswertung, v.id);
    if (v.messung.art === "ansehen") {
      assert.ok(v.messung.fehlt && !v.groessen.length, v.id);
      continue;
    }
    assert.ok(v.groessen.length && v.aufbau.length, v.id);
    if (v.messung.art === "xy") assert.equal(v.groessen.length, 2, v.id);
    if (v.messung.art === "punkte") assert.notEqual(zahl(v.messung.beispiel), null, v.id);
    else assert.ok(v.messung.dauer / v.messung.intervall >= 40, `${v.id}: zu wenige Werte`);
  }
});

test("no vendor files or links in the sources", () => {
  const src = new URL("../src/", import.meta.url);
  for (const f of readdirSync(src, { recursive: true, encoding: "utf8" }))
    if (/\.(ts|json|css)$/.test(f)) assert.doesNotMatch(readFileSync(new URL(f, src), "utf8"), /ld-didactic\.|amazonaws|vernier\.com/, f);
});

test("channels are chosen by quantity", () => {
  assert.deepEqual(nummern("abkuehlung", [ch(1, "Spannung", "V"), ch(2, "Temperature", "C")]), [2]);
  assert.deepEqual(nummern("abkuehlung", [ch(1, "Spannung", "V")]), [null]);
  // Two sensors of the same kind: two different channels.
  assert.deepEqual(nummern("newton-3", [ch(1, "Force", "N"), ch(2, "Force", "N")]), [1, 2]);
  assert.deepEqual(nummern("newton-3", [ch(1, "Force", "N")]), [1, null]);
  // Voltage A and current A exclude each other: use voltage B.
  const interf = [ch(1, "Spannung A", "V", [2], true), ch(2, "Stromstärke A", "A", [1]), ch(3, "Spannung B", "V", [], true)];
  assert.deepEqual(nummern("kennlinie", interf), [3, 2]);
  // Ambiguous units need the right name.
  assert.deepEqual(nummern("titration-ph", [ch(1, "Status", ""), ch(2, "pH", "")]), [2]);
  assert.deepEqual(nummern("zellatmung", [ch(1, "Relative Humidity", "%"), ch(2, "CO2 Gas", "ppm")]), [2]);
});

test("helpers", () => {
  assert.equal(normEinheit("lux"), normEinheit("lx"));
  assert.equal(normEinheit("\u03bcS/cm"), normEinheit("\u00b5S/cm"));
  assert.notEqual(normEinheit("mW"), normEinheit("MW"));
  assert.deepEqual(["1,5", " -2 ", ".5", "1e3", "", "abc", "1,2,3"].map(zahl), [1.5, -2, 0.5, 1000, null, null, null]);
  assert.equal(mittelwert([0, 1, 2, 3], [9, 9, 4, 6], 1), 5);
  assert.equal(mittelwert([], [], 1), null);
  assert.ok(sucheTrifft("kuhl wasser", "Heißes Wasser kühlt ab") && !sucheTrifft("strom", "Wasser"));
});

test("catalogue package", async () => {
  const datei = (id: string, ab: number) => ({ id, von: "Vernier", titel: "Eigenes", reihe: "Test", versuche: ["abkuehlung"], ab, laenge: 3 });
  const paket = (index: unknown, inhalt = "abcdef") => {
    const j = new TextEncoder().encode(JSON.stringify(index));
    return new Blob(["MESSBARKATALOG1\n", new Uint32Array([j.length]), j, inhalt]);
  };
  const p = await lesePaket("test", paket([datei("ga:PWV_30_Newtons_Law_of_Cooling", 0), { ...datei("lp:neu", 3), seite: "javascript:alert(1)", url: "https://example.org/x" }]));
  assert.equal(new TextDecoder().decode(await dateiAus(p, p.eintraege[1])), "def");
  assert.equal(p.eintraege[1].seite, undefined);
  assert.equal(p.eintraege[1].url, "https://example.org/x");
  const alle = p.eintraege.map((e) => ({ ...e, paket: "x" }));
  assert.deepEqual(originaleZu(versuch("abkuehlung"), alle).length, 2);
  assert.deepEqual(originaleZu(versuch("boyle"), alle), []);
  await assert.rejects(lesePaket("x", new Blob(["hello"])), /kein Messbar-Katalog/);
  await assert.rejects(lesePaket("x", paket([datei("a", 4)])), /unvollständig/);
  await assert.rejects(lesePaket("x", paket([{ id: 1 }])), /kein Messbar-Katalog/);
});
