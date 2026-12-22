import { test } from "node:test";
import assert from "node:assert/strict";
import { DataSet } from "../src/data.ts";
import { leseProjekt } from "../src/projekt.ts";
import { dateiName, leseMessung, schreibeMessung, tabelleAus } from "../src/sammlung/messung.ts";

const kanal = (number: number, name: string, unit: string) => ({
  number, name, unit, default_enabled: true, min_period: 0.01, typical_period: 0.1, exclusive_with: [], range: null, uncertainty: null,
});

test("a recording survives saving and loading", async () => {
  const data = new DataSet();
  data.reset([kanal(1, "Temperatur", "°C"), kanal(3, "Kraft", "N")]);
  data.add([[1, 0, 0, 20.5], [3, 0, 0, 1], [1, 1, 0.1, 21], [3, 1, 0.1, NaN], [1, 2, 0.1 * 3, 22]]);
  const blob = schreibeMessung("Abkühlung", tabelleAus(data), { geraet: "Demo", versuch: "abkuehlung" }, new Date(2026, 11, 22, 14, 3));
  const p = await leseProjekt(new Uint8Array(await blob.arrayBuffer()));
  assert.equal(p.format, "messbar");
  assert.deepEqual(p.datasets[0].columns.map((c) => c.values), [[0, 0.1, 0.3], [20.5, 21, 22], [1, null, null]]);
  assert.deepEqual(p.datasets[0].plots, [{ x: 0, y: [1, 2] }]);
  assert.match(p.notes.join(), /Demo.*22\.12\.2026/);
});

test("foreign and damaged files are refused or cleaned", () => {
  const kopf = { format: "messbar-messung", version: 1, gespeichert: "", datensaetze: [] as unknown[] };
  assert.throws(() => leseMessung("{kaputt"), /beschädigt/);
  assert.throws(() => leseMessung("null"), /beschädigt/);
  assert.throws(() => leseMessung('{"a":1}'), /keine Messbar-Messung/);
  assert.throws(() => leseMessung(JSON.stringify({ ...kopf, version: 2 })), /neueren Version/);
  assert.throws(() => leseMessung(JSON.stringify({ ...kopf, datensaetze: [{ columns: [{ values: "x" }] }] })), /beschädigt/);
  const p = leseMessung(JSON.stringify({ ...kopf, datensaetze: [{ name: 5, columns: [{ name: {}, unit: "s", values: [1, "2", null] }], plots: [{ x: 9, y: [0] }, { x: 0, y: [0, 7, "a"] }] }] }));
  assert.deepEqual(p.datasets, [{ name: "", columns: [{ name: "", symbol: "", unit: "s", values: [1, null, null] }], plots: [{ x: 0, y: [0] }] }]);
});

test("file names", () => {
  assert.equal(dateiName("Kraftstoß, 22.12.2026, 14:03"), "Kraftstoß_22.12.2026_14_03");
  assert.equal(dateiName("../../x"), "x");
  assert.equal(dateiName("???"), "messung");
});
