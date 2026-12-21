// Simulated device for the static page (same curves as the Rust simulator).

import type { BackendEvent, Connected, SampleTuple, StartConfig } from "../types.ts";

const ch = (number: number, name: string, unit: string, range: [number, number]) => ({
  number,
  name,
  unit,
  default_enabled: number === 1,
  min_period: 0.001,
  typical_period: 0.1,
  exclusive_with: [],
  range,
  uncertainty: 0.1,
});

export class DemoDevice {
  readonly connected: Connected = {
    info: { name: "Demo-Messgerät", model: "SIM-1", serial: "0000", firmware: null, battery_percent: 100 },
    channels: [ch(1, "Temperatur", "°C", [-20, 120]), ch(2, "Spannung", "V", [-10, 10]), ch(3, "Kraft", "N", [-50, 50])],
  };
  private timer?: number;

  constructor(private emit: (e: BackendEvent) => void) {}

  start(cfg: StartConfig) {
    this.stop();
    const channels = cfg.channels.length ? cfg.channels : [1];
    const period = Math.max(cfg.period ?? 0.1, 0.01);
    let index = 0;
    const t0 = performance.now();
    this.emit({ type: "cleared" });
    this.emit({ type: "running", running: true, channels, period });
    this.timer = window.setInterval(() => {
      const due = Math.floor((performance.now() - t0) / 1000 / period);
      const data: SampleTuple[] = [];
      for (; index <= due; index++) {
        const t = index * period;
        for (const c of channels) data.push([c, index, t, simulate(c, t)]);
      }
      if (data.length) this.emit({ type: "samples", data });
    }, 50);
  }

  stop() {
    if (this.timer === undefined) return;
    window.clearInterval(this.timer);
    this.timer = undefined;
    this.emit({ type: "running", running: false, channels: [], period: null });
  }
}

function simulate(c: number, t: number): number {
  const noise = Math.random() - 0.5;
  switch (c) {
    case 1:
      return 20 + 60 * (1 - Math.exp(-t / 60)) + 0.05 * noise;
    case 2:
      return 5 * Math.sin(2 * Math.PI * 0.5 * t) + 0.02 * noise;
    case 3:
      return 10 * Math.exp(-t / 8) * Math.cos(2 * Math.PI * 1.2 * t) + 0.1 * noise;
    default:
      return 0;
  }
}
