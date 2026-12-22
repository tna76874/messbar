// Backend talking to a measuring station (`messbar serve`, Android app).

import type { ChannelInfo, Connected, DeviceDescriptor, SampleTuple, StartConfig, Verbund } from "../types.ts";
import { type Backend, Emitter } from "./backend.ts";

interface Status {
  device: (Connected & { descriptor: DeviceDescriptor }) | null;
  running: boolean;
  active_channels: number[];
  period: number | null;
  recorded: ChannelInfo[];
  last_error: string | null;
  trace: boolean;
}

type StationEvent =
  | ({ type: "status" } & Status)
  | { type: "samples"; data: SampleTuple[] }
  | { type: "cleared" }
  | { type: "library" }
  | ({ type: "verbund" } & Verbund);

/** `body`: sent by POST as JSON, also `null`. */
export async function api<T>(path: string, body?: unknown): Promise<T> {
  const r = await fetch(`api/${path}`, {
    method: body === undefined ? "GET" : "POST",
    headers: body === undefined ? {} : { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error ?? `${r.status} ${r.statusText}`);
  return j as T;
}

/** `null`: no station. `gesperrt`: it asks for the access code first. */
export async function detectStation(): Promise<"offen" | "gesperrt" | null> {
  try {
    const r = await fetch("api/info", { cache: "no-store" });
    if (!r.ok) return null;
    const j = await r.json();
    return j.mode !== "station" ? null : j.zugang === false ? "gesperrt" : "offen";
  } catch {
    return null;
  }
}

export class StationBackend extends Emitter implements Backend {
  readonly kind = "station" as const;
  readonly where = location.host;
  private lastDevice: string | null = null;
  private lastRunning: boolean | null = null;
  private lastTrace: boolean | null = null;

  constructor() {
    super();
    this.open();
  }

  private open() {
    const url = new URL("api/live", location.href);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(url);
    ws.onmessage = (m) => this.handle(JSON.parse(m.data) as StationEvent);
    ws.onclose = async () => {
      // Restarted: there is a new access code.
      if ((await detectStation()) === "gesperrt") return location.reload();
      this.emit({ type: "error", message: "Verbindung zur Station unterbrochen – verbinde neu …" });
      setTimeout(() => this.open(), 2000);
    };
  }

  private handle(e: StationEvent) {
    switch (e.type) {
      case "status": {
        // In a group the devices of other stations come and go.
        const id = e.device && JSON.stringify([e.device.descriptor.id, e.device.channels.map((c) => [c.number, c.name, c.unit])]);
        if (id !== this.lastDevice) {
          this.lastDevice = id;
          this.emit({ type: "connected", device: e.device });
        }
        if (e.running !== this.lastRunning || e.running) {
          this.lastRunning = e.running;
          this.emit({ type: "running", running: e.running, channels: e.active_channels, period: e.period, infos: e.recorded });
        }
        if (e.trace !== this.lastTrace) {
          this.lastTrace = e.trace;
          this.emit({ type: "trace", active: e.trace });
        }
        if (e.last_error) this.emit({ type: "error", message: e.last_error });
        break;
      }
      case "samples":
        if (e.data.length) this.emit({ type: "samples", data: e.data });
        break;
      case "verbund":
        this.emit({ type: "verbund", verbund: e });
        break;
      case "cleared":
        // The next status tells which channels follow.
        this.lastRunning = null;
        this.emit({ type: e.type });
        break;
      case "library":
        this.emit({ type: e.type });
        break;
    }
  }

  scan(): Promise<DeviceDescriptor[]> {
    return api<DeviceDescriptor[]>("devices?timeout=4");
  }
  async connect(id: string) {
    await api("connect", { id });
  }
  async disconnect(station?: string) {
    await api(`disconnect${station ? `?${new URLSearchParams({ station })}` : ""}`, {});
  }
  async start(cfg: StartConfig) {
    await api("start", cfg);
  }
  async stop() {
    await api("stop", {});
  }
  async setTrace(on: boolean) {
    await api("trace", { active: on });
  }
}
