// Recorded series and CSV export (same format as the Rust `Recording`).

import { type ChannelInfo, label, type SampleTuple } from "./types.ts";

export class Series {
  t: number[] = [];
  v: number[] = [];
}

export class DataSet {
  channels: ChannelInfo[] = [];
  series = new Map<number, Series>();

  reset(channels: ChannelInfo[]) {
    this.channels = channels;
    this.series = new Map(channels.map((c) => [c.number, new Series()]));
  }

  clear() {
    for (const s of this.series.values()) {
      s.t = [];
      s.v = [];
    }
  }

  add(data: SampleTuple[]) {
    for (const [ch, idx, t, v] of data) {
      const s = this.series.get(ch);
      if (!s) continue;
      // Snapshots after reconnect may repeat values: keep index order.
      if (idx < s.t.length) continue;
      s.t.push(t);
      s.v.push(v);
    }
  }

  get rows(): number {
    let n = 0;
    for (const s of this.series.values()) n = Math.max(n, s.t.length);
    return n;
  }

  latest(ch: number): number | undefined {
    const s = this.series.get(ch);
    return s && s.v.length ? s.v[s.v.length - 1] : undefined;
  }

  csv(german: boolean): string {
    const sep = german ? ";" : ",";
    const num = (x: number) => (german ? String(x).replace(".", ",") : String(x));
    const esc = (s: string) => (s.includes(sep) || s.includes('"') ? `"${s.replaceAll('"', '""')}"` : s);
    const lines = [[esc("Zeit (s)"), ...this.channels.map((c) => esc(label(c)))].join(sep)];
    for (let row = 0; row < this.rows; row++) {
      let time = 0;
      for (const c of this.channels) {
        const s = this.series.get(c.number)!;
        if (row < s.t.length) {
          time = s.t[row];
          break;
        }
      }
      const cells = this.channels.map((c) => {
        const s = this.series.get(c.number)!;
        return row < s.v.length ? num(s.v[row]) : "";
      });
      // Round to nanoseconds so that 0.1 * 3 is written as 0.3 (same as the station).
      lines.push([num(Math.round(time * 1e9) / 1e9), ...cells].join(sep));
    }
    return lines.join("\n") + "\n";
  }
}
