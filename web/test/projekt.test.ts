import { test } from "node:test";
import assert from "node:assert/strict";
import { type Datensatz, gruppen, passendeSpalten, startAuswahl, tabelleCsv } from "../src/projekt.ts";

const sp = (name: string, unit: string, values: (number | null)[]) => ({ name, symbol: "", unit, values });
const d: Datensatz = {
  name: "Lauf 1",
  columns: [sp("Zeit", "s", [0, 0.5]), sp("Kraft; außen", "N", [1.5, null]), sp("Kraft 2", "N", [2, 3]), sp("pH", "", [7, 7]), sp("Energie", "keV", [1, 2, 3])],
  plots: [{ x: 0, y: [2, 4] }],
};

test("columns of equal length go together", () => {
  assert.deepEqual(passendeSpalten(d, 0), [1, 2, 3]);
  assert.deepEqual(passendeSpalten(d, 4), []);
  assert.deepEqual(startAuswahl(d, 0), [2]);
  assert.deepEqual(startAuswahl(d, 1), [0, 2, 3]);
  assert.deepEqual(gruppen(d, [1, 2, 3]), [[1, 2], [3]]);
});

test("CSV with gaps", () => {
  assert.equal(tabelleCsv(d.columns.slice(0, 3), true), 'Zeit (s);"Kraft; außen (N)";Kraft 2 (N)\n0;1,5;2\n0,5;;3\n');
  assert.ok(tabelleCsv(d.columns.slice(0, 3), false).endsWith("0.5,,3\n"));
});
