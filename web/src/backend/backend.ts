import type { BackendEvent, DeviceDescriptor, StartConfig } from "../types.ts";

/** What the UI needs from either the station server or the browser itself. */
export interface Backend {
  readonly kind: "station" | "browser";
  /** Human readable description of where devices are attached. */
  readonly where: string;
  /** Station: list devices. Browser: not available (pickers instead). */
  scan?(): Promise<DeviceDescriptor[]>;
  connect(target: string): Promise<void>;
  disconnect(): Promise<void>;
  start(cfg: StartConfig): Promise<void>;
  stop(): Promise<void>;
  subscribe(cb: (e: BackendEvent) => void): void;
}

export class Emitter {
  private listeners: ((e: BackendEvent) => void)[] = [];
  subscribe(cb: (e: BackendEvent) => void) {
    this.listeners.push(cb);
  }
  emit(e: BackendEvent) {
    for (const l of this.listeners) l(e);
  }
}
