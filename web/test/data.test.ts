import { test } from "node:test";
import assert from "node:assert/strict";
import { DataSet } from "../src/data.ts";

const ch = (number: number, name: string, unit: string) => ({
  number, name, unit, default_enabled: true, min_period: 0, typical_period: 0.1,
  exclusive_with: [], range: null, uncertainty: null,
});

test("CSV matches the Rust export format", () => {
  const d = new DataSet();
  d.reset([ch(1, "Temperatur", "°C"), ch(2, "Druck", "kPa")]);
  d.add([[1, 0, 0, 21.5], [2, 0, 0, 101.3], [1, 1, 0.5, 21.75]]);
  assert.equal(d.csv(true), "Zeit (s);Temperatur (°C);Druck (kPa)\n0;21,5;101,3\n0,5;21,75;\n");
});

test("repeated snapshot values are ignored", () => {
  const d = new DataSet();
  d.reset([ch(1, "T", "")]);
  d.add([[1, 0, 0, 1], [1, 1, 0.1, 2]]);
  d.add([[1, 0, 0, 1], [1, 1, 0.1, 2], [1, 2, 0.2, 3]]);
  assert.equal(d.rows, 3);
});

test("csv time without float noise", () => {
  const d = new DataSet();
  d.reset([ch(1, "Temperatur", "°C")]);
  d.add([0, 1, 2, 3].map((i): [number, number, number, number] => [1, i, i * 0.1, 20]));
  assert.ok(d.csv(false).includes("\n0.3,20\n"), d.csv(false));
});
