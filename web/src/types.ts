// Shapes shared with the Rust side (serde JSON of messbar-core types).

export type Transport = "usb" | "bluetooth" | "serial" | "network" | "simulated";

export interface DeviceDescriptor {
  id: string;
  driver: string;
  name: string;
  transport: Transport;
  rssi: number | null;
  /** Name of the station it is attached to, if there are several. */
  station?: string;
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

export interface Mitglied {
  id: string;
  name: string;
  ich: boolean;
  online: boolean;
  laufzeit_ms: number | null;
  geraet: string | null;
  misst: boolean;
}

/** Group of stations; `aktiv` is false for a single one. */
export interface Verbund {
  aktiv: boolean;
  id: string;
  name: string;
  mitglieder: Mitglied[];
  dateien_offen: number;
  fehler: string | null;
}

export type BackendEvent =
  | { type: "connected"; device: Connected | null }
  /** `infos`: channels of the recording, if the device has changed since. */
  | { type: "running"; running: boolean; channels: number[]; period: number | null; infos?: ChannelInfo[] }
  | { type: "verbund"; verbund: Verbund }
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
