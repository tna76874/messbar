import { test } from "node:test";
import assert from "node:assert/strict";
import { Trace } from "../src/trace.ts";

test("trace lines match the Rust format", () => {
  let now = 1000;
  const t = new Trace(() => now);
  t.chunk(">", new Uint8Array([1])); // not recording yet: ignored
  assert.equal(t.hasData, false);

  t.start("1.2.3");
  now = 1012.3456;
  t.chunk(">", new Uint8Array([0x01, 0xab, 0x00]));
  now = 1013;
  t.chunk("<", new Uint8Array([]));
  t.stop();
  t.note("after stop: ignored");

  const lines = t.text().trimEnd().split("\n");
  assert.match(lines[1], /^# Version 1\.2\.3, /);
  // Same as `format_line` in crates/messbar-drivers/src/trace.rs.
  assert.equal(lines[3], "    12.346 > 01 ab 00");
  assert.equal(lines[4], "    13.000 <");
  assert.equal(lines[5], "# Ende der Aufzeichnung");
  assert.equal(lines.length, 6);
});
