// Checks a catalogue package with the real reader:
//   npx tsx test/paket-pruefen.ts <file.mbkatalog>
import { readFileSync } from "node:fs";
import { dateiAus, lesePaket } from "../src/katalog/paket.ts";
import { initSync, read_project } from "../src/wasm/messbar_wasm.js";

initSync({ module: readFileSync(new URL("../src/wasm/messbar_wasm_bg.wasm", import.meta.url)) });
const p = await lesePaket("test", new Blob([readFileSync(process.argv[2])]));
let fehler = 0;
for (const e of p.eintraege) {
  try {
    const d = JSON.parse(read_project(new Uint8Array(await dateiAus(p, e))));
    if (!d.datasets.length) throw new Error("keine Messwerte");
  } catch (x) {
    fehler++;
    console.log(e.id, String(x));
  }
}
console.log(`${p.eintraege.length} Dateien, ${fehler} Fehler`);
process.exit(fehler ? 1 : 0);
