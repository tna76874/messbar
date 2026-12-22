// The library: saved recordings, project files and catalogues. The station
// keeps it on its disk (all clients see the same), the static page in the
// browser's database. Entries are identified by the SHA-256 of their content.

export type Art = "messung" | "projekt" | "katalog";

export interface Eintrag {
  id: string;
  kind: Art;
  name: string;
  info: string;
  size: number;
  /** ms since 1970 */
  created: number;
  changed: number;
}

export interface Ablage {
  liste(): Promise<Eintrag[]>;
  lade(id: string): Promise<Blob>;
  speichere(kind: Art, name: string, info: string, inhalt: Blob): Promise<Eintrag>;
  benenne(id: string, name: string): Promise<void>;
  loesche(id: string): Promise<void>;
}

const NICHT_DA = "Dieser Eintrag ist nicht mehr vorhanden.";

export class StationAblage implements Ablage {
  private async ruf(pfad: string, init: RequestInit = {}): Promise<Response> {
    const r = await fetch(`api/library${pfad}`, init);
    if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `Fehler ${r.status}`);
    return r;
  }
  async liste() {
    return (await (await this.ruf("", { cache: "no-store" })).json()) as Eintrag[];
  }
  async lade(id: string) {
    return (await this.ruf(`/${id}`)).blob();
  }
  async speichere(kind: Art, name: string, info: string, inhalt: Blob) {
    const r = await this.ruf(`?${new URLSearchParams({ kind, name, info })}`, {
      method: "POST",
      headers: { "content-type": "application/octet-stream" },
      body: await inhalt.arrayBuffer(),
    });
    return (await r.json()) as Eintrag;
  }
  async benenne(id: string, name: string) {
    await this.ruf(`/${id}`, { method: "PATCH", headers: { "content-type": "application/json" }, body: JSON.stringify({ name }) });
  }
  async loesche(id: string) {
    await this.ruf(`/${id}`, { method: "DELETE" });
  }
}

type Gespeichert = Eintrag & { inhalt: Blob };

export class BrowserAblage implements Ablage {
  /** `geaendert`: called after every change, as the station does by event. */
  constructor(private geaendert: () => void) {}

  private db<T>(modus: IDBTransactionMode, f: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
    return new Promise((resolve, reject) => {
      const offen = indexedDB.open("messbar", 2);
      offen.onupgradeneeded = () => {
        // Version 1 only held one catalogue, in another form.
        for (const n of [...offen.result.objectStoreNames]) offen.result.deleteObjectStore(n);
        offen.result.createObjectStore("sammlung", { keyPath: "id" });
      };
      offen.onerror = () => reject(new Error("Die Datenbank des Browsers ist nicht verfügbar (privates Fenster?)."));
      offen.onsuccess = () => {
        const tx = offen.result.transaction("sammlung", modus);
        const r = f(tx.objectStore("sammlung"));
        const ende = (g: () => void) => {
          offen.result.close();
          g();
        };
        tx.oncomplete = () => ende(() => resolve(r.result));
        tx.onabort = () => ende(() => reject(new Error("Speichern nicht möglich. Ist noch genug Platz frei?")));
      };
    });
  }

  private async hole(id: string): Promise<Gespeichert> {
    const e = await this.db<Gespeichert | undefined>("readonly", (s) => s.get(id));
    if (!e) throw new Error(NICHT_DA);
    return e;
  }

  async liste() {
    const alle = await this.db<Gespeichert[]>("readonly", (s) => s.getAll());
    return alle.map(({ inhalt: _, ...e }) => e).sort((a, b) => b.created - a.created);
  }
  async lade(id: string) {
    return (await this.hole(id)).inhalt;
  }
  async speichere(kind: Art, name: string, info: string, inhalt: Blob) {
    // A copy: the chosen file may be moved later.
    const bytes = await inhalt.arrayBuffer();
    const summe = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
    const id = [...summe].map((b) => b.toString(16).padStart(2, "0")).join("");
    const da = await this.db<Gespeichert | undefined>("readonly", (s) => s.get(id));
    if (da) return da;
    const t = Date.now();
    const e: Eintrag = { id, kind, name, info, size: bytes.byteLength, created: t, changed: t };
    await this.db("readwrite", (s) => s.put({ ...e, inhalt: new Blob([bytes]) }));
    // Ask the browser not to clear the data when space runs low.
    void navigator.storage?.persist?.().catch(() => false);
    this.geaendert();
    return e;
  }
  async benenne(id: string, name: string) {
    const e = await this.hole(id);
    await this.db("readwrite", (s) => s.put({ ...e, name, changed: Date.now() }));
    this.geaendert();
  }
  async loesche(id: string) {
    await this.db("readwrite", (s) => s.delete(id));
    this.geaendert();
  }
}
