// Access code of a station: asked on other devices, shown at the station.

import { api } from "./backend/station.ts";
import { el } from "./dom.ts";

/** Instead of the whole UI, until the right code was typed. */
export function zeigeZugang(app: HTMLElement) {
  const code = el("input", {
    id: "zugangscode", type: "text", autocomplete: "off", autocapitalize: "off", spellcheck: false, required: true,
  });
  const fehler = el("p", { className: "vorsicht", hidden: true, role: "alert" });
  const knopf = el("button", { type: "submit", className: "primary", textContent: "Weiter" });
  app.replaceChildren(
    el("header", {}, el("div", { className: "brand" }, el("img", { src: "./icon.svg", alt: "" }), "Messbar")),
    el("form", {
      className: "panel zugang",
      onsubmit: async (e: Event) => {
        e.preventDefault();
        knopf.disabled = true;
        try {
          await api("zugang", { code: code.value });
          location.reload();
        } catch (x) {
          fehler.textContent = String((x as Error).message ?? x);
          fehler.hidden = false;
          knopf.disabled = false;
          code.select();
        }
      },
    },
      el("h1", { textContent: "Zugangscode" }),
      el("p", { textContent: "Der Code steht am Rechner der Messstation: auf der Seite „Messen“ unter „Andere Geräte“ und im Startfenster." }),
      el("label", { className: "verbund-feld" }, "Code", code),
      fehler,
      knopf,
    ),
  );
  code.focus();
}

/** Address and code for others; `null` if nobody can reach the station. */
export async function ladeNetz(): Promise<HTMLElement | null> {
  const n = await api<{ code: string | null; adressen: string[] }>("zugang").catch(() => null);
  if (!n?.adressen.length) return null;
  return el("details", {},
    el("summary", { textContent: "Andere Geräte" }),
    el("p", { className: "hint", textContent: "Tablets, Handys oder der Beamer-Rechner im selben Netz öffnen im Browser:" }),
    ...n.adressen.map((a) => el("p", { className: "adresse", textContent: a })),
    n.code
      ? el("p", {}, "Zugangscode: ", el("strong", { className: "adresse", id: "zugang-anzeige", textContent: n.code.replace(/^(\d{3})(\d{3})$/, "$1 $2") }))
      : el("p", { className: "vorsicht", textContent: "Ohne Code: Jeder im Netz hat Zugriff." }),
  );
}
