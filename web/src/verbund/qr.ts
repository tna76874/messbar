// QR code with an invitation to a group: address and code in one picture.
// The link opens the Android app when scanned with the camera app.

import qrcode from "qrcode-generator";
import { el } from "../dom.ts";

export interface Einladung {
  /** `ip:port`, several separated by commas. */
  adresse: string;
  code: string;
  /** Only for display. */
  name: string;
}

export function schreibeEinladung(e: Einladung): string {
  return `messbar://verbund?${new URLSearchParams({ adresse: e.adresse, code: e.code, name: e.name })}`;
}

export function liesEinladung(text: string): Einladung | null {
  const m = /^messbar:\/\/verbund\/?\?(.+)$/.exec(text.trim());
  if (!m) return null;
  const p = new URLSearchParams(m[1]);
  const adresse = p.get("adresse") ?? "", code = p.get("code") ?? "";
  if (!/^[\w.:,[\]-]{1,300}$/.test(adresse) || !/^\d{6}$/.test(code)) return null;
  return { adresse, code, name: (p.get("name") ?? "").slice(0, 40) };
}

export function qrBild(text: string): SVGElement {
  const qr = qrcode(0, "M");
  // The library writes one byte per character.
  qr.addData(String.fromCharCode(...new TextEncoder().encode(text)));
  qr.make();
  const n = qr.getModuleCount(), rand = 4;
  let d = "";
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) if (qr.isDark(y, x)) d += `M${x + rand} ${y + rand}h1v1h-1z`;
  const teil = (tag: string, attribute: Record<string, string>) => {
    const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [k, v] of Object.entries(attribute)) e.setAttribute(k, v);
    return e;
  };
  const svg = teil("svg", { viewBox: `0 0 ${n + 2 * rand} ${n + 2 * rand}`, role: "img", "aria-label": "QR-Code zum Beitreten", "shape-rendering": "crispEdges" });
  // Always dark on white, scanners expect that.
  svg.append(teil("rect", { width: "100%", height: "100%", fill: "#fff" }), teil("path", { d, fill: "#000" }));
  return svg as SVGElement;
}

/** Browsers offer the camera only on the computer itself or over HTTPS. */
export async function hatKamera(): Promise<boolean> {
  try {
    return (await navigator.mediaDevices.enumerateDevices()).some((d) => d.kind === "videoinput");
  } catch {
    return false;
  }
}

/** Camera picture until an invitation is found; `null` if cancelled. */
export async function scanne(): Promise<Einladung | null> {
  let strom: MediaStream;
  try {
    strom = await navigator.mediaDevices.getUserMedia({ video: { facingMode: "environment", width: { ideal: 1280 } } });
  } catch (e) {
    throw new Error((e as Error).name === "NotAllowedError" ? "Der Zugriff auf die Kamera wurde nicht erlaubt." : "Die Kamera lässt sich nicht öffnen.");
  }
  const video = el("video", { muted: true, playsInline: true, autoplay: true, srcObject: strom });
  const hinweis = el("p", { className: "hint", textContent: "Kamera auf den QR-Code der anderen Station richten." });
  const dialog = el("dialog", { className: "scanner" },
    video, hinweis, el("button", { type: "button", textContent: "Abbrechen", onclick: () => dialog.close() }));
  document.body.append(dialog);
  dialog.showModal();
  try {
    const { default: jsQR } = await import("jsqr");
    const flaeche = document.createElement("canvas");
    const stift = flaeche.getContext("2d", { willReadFrequently: true })!;
    await video.play().catch(() => {});
    while (dialog.open) {
      if (video.videoWidth) {
        // Smaller is faster and still sharp enough for this amount of text.
        const k = Math.min(1, 800 / Math.max(video.videoWidth, video.videoHeight));
        flaeche.width = Math.round(video.videoWidth * k);
        flaeche.height = Math.round(video.videoHeight * k);
        stift.drawImage(video, 0, 0, flaeche.width, flaeche.height);
        const bild = stift.getImageData(0, 0, flaeche.width, flaeche.height);
        const fund = jsQR(bild.data, bild.width, bild.height, { inversionAttempts: "dontInvert" });
        const e = fund && liesEinladung(new TextDecoder().decode(new Uint8Array(fund.binaryData)));
        if (e) return e;
        if (fund?.data) hinweis.textContent = "Das ist kein QR-Code von Messbar.";
      }
      await new Promise((r) => setTimeout(r, 150));
    }
    return null;
  } finally {
    for (const t of strom.getTracks()) t.stop();
    dialog.remove();
  }
}
