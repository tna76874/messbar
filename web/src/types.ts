// Shapes shared with the Rust side (serde JSON of messbar-core types).

export type Transport = "usb" | "bluetooth" | "serial" | "network" | "simulated";

export interface DeviceDescriptor {
  id: string;
  driver: string;
  name: string;
  transport: Transport;
  rssi: number | null;
}

export interface DeviceInfo {
  name: string;
  model: string | null;
  serial: string | null;
  firmware: string | null;
  battery_percent: number | null;
}

export interface ChannelInfo {
  number: number;
  name: string;
  unit: string;
  default_enabled: boolean;
  /** seconds */
  min_period: number;
  /** seconds */
  typical_period: number;
  exclusive_with: number[];
  range: [number, number] | null;
  uncertainty: number | null;
}

export interface Connected {
  /** Where it was found; the static page and the demo have none. */
  descriptor?: Pick<DeviceDescriptor, "id" | "driver" | "transport">;
  info: DeviceInfo;
  channels: ChannelInfo[];
}

/** `[channel, index, time (s), value]` */
export type SampleTuple = [number, number, number, number];

export interface StartConfig {
  /** seconds, null = device default */
  period: number | null;
  channels: number[];
}

export type BackendEvent =
  | { type: "connected"; device: Connected | null }
  | { type: "running"; running: boolean; channels: number[]; period: number | null }
  | { type: "samples"; data: SampleTuple[] }
  | { type: "cleared" }
  /** The library changed. */
  | { type: "library" }
  | { type: "error"; message: string }
  /** Diagnostic recording of the raw device traffic switched on or off. */
  | { type: "trace"; active: boolean };

export function label(c: ChannelInfo): string {
  return c.unit ? `${c.name} (${c.unit})` : c.name;
}
