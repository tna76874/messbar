// Tiny driver for headless Chromium over the DevTools protocol (no test
// framework, no extra packages): start the browser, open pages, evaluate
// JavaScript, click, take screenshots, collect downloads and JS errors.

import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Poll `f` until it returns something truthy, or fail with `what`. */
export async function until<T>(what: string, f: () => Promise<T> | T, timeoutMs = 10_000): Promise<NonNullable<T>> {
  const t0 = Date.now();
  let last: unknown;
  for (;;) {
    try {
      const v = await f();
      if (v) return v as NonNullable<T>;
    } catch (e) {
      last = e;
    }
    if (Date.now() - t0 > timeoutMs) throw new Error(`Zeitüberschreitung: ${what}${last ? ` (${last})` : ""}`);
    await sleep(100);
  }
}

type Pending = { resolve: (v: any) => void; reject: (e: Error) => void; method: string };

export class Chrome {
  private ws!: WebSocket;
  private id = 0;
  private pending = new Map<number, Pending>();
  private handlers: ((msg: any) => void)[] = [];
  private proc!: ChildProcess;
  downloads = "";

  static async launch(bin: string, dir: string, extra: string[] = []): Promise<Chrome> {
    const c = new Chrome();
    const profile = join(dir, "profile");
    mkdirSync(profile, { recursive: true });
    c.proc = spawn(
      bin,
      [
        "--headless",
        "--no-sandbox", // containers often lack user namespaces; local test pages only
        "--remote-debugging-port=0",
        `--user-data-dir=${profile}`,
        "--no-first-run",
        "--disable-gpu",
        ...extra,
        "about:blank",
      ],
      { stdio: "ignore" },
    );
    c.proc.on("exit", (code) => {
      if (code) console.error(`Chromium beendet (Code ${code})`);
    });
    // Chromium writes the port it chose into the profile.
    const portFile = join(profile, "DevToolsActivePort");
    const [port, path] = await until("Chromium startet", () =>
      existsSync(portFile) ? readFileSync(portFile, "utf8").trim().split("\n") : null,
    );
    c.ws = new WebSocket(`ws://127.0.0.1:${port}${path}`);
    await new Promise((r, j) => {
      c.ws.onopen = r;
      c.ws.onerror = () => j(new Error("DevTools nicht erreichbar"));
    });
    c.ws.onmessage = (m) => {
      const msg = JSON.parse(String(m.data));
      const p = msg.id && c.pending.get(msg.id);
      if (p) {
        c.pending.delete(msg.id);
        if (msg.error) p.reject(new Error(`${p.method}: ${msg.error.message}`));
        else p.resolve(msg.result);
      }
      for (const h of c.handlers) h(msg);
    };
    c.downloads = join(dir, "downloads");
    mkdirSync(c.downloads, { recursive: true });
    await c.send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: c.downloads });
    return c;
  }

  send(method: string, params: object = {}, sessionId?: string): Promise<any> {
    const id = ++this.id;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject, method });
      this.ws.send(JSON.stringify({ id, method, params, sessionId }));
    });
  }

  on(h: (msg: any) => void) {
    this.handlers.push(h);
  }

  async page(url: string, viewport = { width: 1280, height: 800, mobile: false }): Promise<Page> {
    // Own window per page: as a tab in the background, full Chrome (unlike the
    // headless shell) pauses requestAnimationFrame and nothing is drawn.
    const { targetId } = await this.send("Target.createTarget", { url: "about:blank", newWindow: true });
    const { sessionId } = await this.send("Target.attachToTarget", { targetId, flatten: true });
    const page = new Page(this, sessionId);
    await page.send("Runtime.enable");
    await page.send("Page.enable");
    await page.viewport(viewport.width, viewport.height, viewport.mobile);
    await page.send("Page.navigate", { url });
    return page;
  }

  /** Wait for a finished download whose name matches, return its content. */
  async download(pattern: RegExp): Promise<{ name: string; text: string }> {
    const name = await until(`Download ${pattern}`, () =>
      readdirSync(this.downloads).find((f) => pattern.test(f) && !f.endsWith(".crdownload")),
    );
    await sleep(200); // let the rename after writing settle
    return { name, text: readFileSync(join(this.downloads, name), "utf8") };
  }

  close() {
    this.proc.kill();
  }
}

export class Page {
  /** Uncaught exceptions and console.error calls of this page. */
  errors: string[] = [];

  constructor(
    private chrome: Chrome,
    private sessionId: string,
  ) {
    chrome.on((m) => {
      if (m.sessionId !== sessionId) return;
      if (m.method === "Runtime.exceptionThrown") {
        const d = m.params.exceptionDetails;
        this.errors.push(`Ausnahme: ${d.exception?.description ?? d.text}`);
      }
      if (m.method === "Runtime.consoleAPICalled" && m.params.type === "error") {
        this.errors.push(`console.error: ${m.params.args.map((a: any) => a.value ?? a.description).join(" ")}`);
      }
    });
  }

  send(method: string, params: object = {}) {
    return this.chrome.send(method, params, this.sessionId);
  }

  async viewport(width: number, height: number, mobile = false) {
    await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: mobile ? 2 : 1, mobile });
  }

  /** Evaluate an expression (promises are awaited) and return its value. */
  async eval<T = unknown>(expression: string): Promise<T> {
    const r = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) {
      throw new Error(`Fehler im Browser: ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}`);
    }
    return r.result.value as T;
  }

  waitFor(what: string, expression: string, timeoutMs = 10_000) {
    return until(what, () => this.eval(expression), timeoutMs);
  }

  /** Text of the first element matching `selector` ("" if none). */
  text(selector: string) {
    return this.eval<string>(`document.querySelector(${JSON.stringify(selector)})?.textContent ?? ""`);
  }

  /** Click the button (or summary) whose text contains `label`; waits while it is disabled. */
  async click(label: string) {
    const tryClick = () => this.eval<string>(`(() => {
      const b = [...document.querySelectorAll("button, summary")].find((b) => b.textContent.includes(${JSON.stringify(label)}));
      if (!b) return "fehlt";
      if (b.disabled) return "deaktiviert";
      b.click();
      return "ok";
    })()`);
    let r = await tryClick();
    for (let i = 0; r === "deaktiviert" && i < 100; i++) {
      await new Promise((f) => setTimeout(f, 50));
      r = await tryClick();
    }
    if (r !== "ok") throw new Error(`Knopf „${label}“ ${r}`);
  }

  async screenshot(path: string) {
    const r = await this.send("Page.captureScreenshot", { format: "png" });
    writeFileSync(path, Buffer.from(r.data, "base64"));
  }
}
