import assert from "node:assert/strict";
import { test } from "node:test";
import { liesEinladung, schreibeEinladung } from "../src/verbund/qr.ts";

test("Einladung im QR-Code", () => {
  const e = { adresse: "192.168.1.2:47810,10.0.0.3:47810", code: "012345", name: "Raum 7 & Übung" };
  assert.deepEqual(liesEinladung(schreibeEinladung(e)), e);
  for (const t of ["https://example.org", "messbar://verbund", "messbar://verbund?code=012345", "messbar://verbund?adresse=a&code=12"])
    assert.equal(liesEinladung(t), null, t);
});
