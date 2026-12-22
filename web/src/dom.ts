// Small DOM helpers shared by the views.

export const $ = <T extends HTMLElement>(sel: string) => document.querySelector(sel) as T;

export const el = <K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & Record<string, unknown> = {},
  ...children: (Node | string | null | undefined | false)[]
) => {
  const e = document.createElement(tag);
  Object.assign(e, props);
  for (const c of children) if (c) e.append(c);
  return e;
};

export function toast(message: string) {
  const t = el("div", { className: "toast", textContent: message });
  $("#toasts").append(t);
  setTimeout(() => t.remove(), 6000);
}

export const COLORS = ["#0f5c8c", "#d1495b", "#2a9d8f", "#e9a03b", "#6a4c93", "#3d5a80"];

/**
 * Offer a text file for saving. `viaStation`: use a data URL, which the
 * Android app's WebView can pass on (it cannot read blob URLs).
 */
export function saveText(text: string, type: string, prefix: string, ext: string, viaStation = false) {
  const blob = !viaStation;
  const a = el("a", {
    href: blob ? URL.createObjectURL(new Blob([text], { type })) : `data:${type},${encodeURIComponent(text)}`,
    download: `${prefix}-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-")}.${ext}`,
  });
  a.click();
  if (blob) setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}
