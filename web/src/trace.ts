// Diagnostic recording of the raw device traffic for the browser path
// (WebHID / Web Bluetooth). Same text format as the Rust side
// (crates/messbar-drivers/src/trace.rs), so both read the same way:
//
//   # comment
//       12.345 > 01 0a ff     (ms since start, > to the device, < from it)

/** Upper limit of the recording, in characters. */
export const MAX_TRACE = 16 << 20;

export class Trace {
  active = false;
  private lines: string[] = [];
  private size = 0;
  private truncated = false;
  private t0 = 0;

  constructor(private readonly now: () => number = () => performance.now()) {}

  start(version: string) {
    this.lines = [];
    this.size = 0;
    this.truncated = false;
    this.t0 = this.now();
    this.active = true;
    this.note("Messbar-Diagnose: Rohdaten der Geräteverbindung");
    const ua = typeof navigator !== "undefined" ? navigator.userAgent : "unbekannt";
    this.note(`Version ${version}, Browser ${ua}, Beginn ${new Date().toISOString().slice(0, 19).replace("T", " ")} UTC`);
    this.note("Zeit in ms seit Beginn, > an das Gerät, < vom Gerät, Bytes hexadezimal");
  }

  stop() {
    if (this.active) this.note("Ende der Aufzeichnung");
    this.active = false;
  }

  /** Whether there is anything to save (also after `stop`). */
  get hasData() {
    return this.lines.length > 0;
  }

  note(msg: string) {
    if (this.active) this.push(`# ${msg}`);
  }

  chunk(dir: ">" | "<", bytes: Uint8Array) {
    if (!this.active) return;
    const t = (this.now() - this.t0).toFixed(3).padStart(10);
    let line = `${t} ${dir}`;
    for (const b of bytes) line += " " + b.toString(16).padStart(2, "0");
    this.push(line);
  }

  text(): string {
    return this.lines.length ? this.lines.join("\n") + "\n" : "";
  }

  private push(line: string) {
    if (this.size + line.length < MAX_TRACE) {
      this.lines.push(line);
      this.size += line.length + 1;
    } else if (!this.truncated) {
      this.truncated = true;
      this.lines.push("# Speicher voll: Aufzeichnung abgebrochen");
    }
  }
}
