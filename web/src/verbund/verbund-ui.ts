// "Verbund": stations that work together. Found a group, invite others with
// a code, join, see who is there.

import { api } from "../backend/station.ts";
import { el, toast } from "../dom.ts";
import type { Mitglied, Verbund } from "../types.ts";
import { type Einladung, hatKamera, qrBild, schreibeEinladung, scanne } from "./qr.ts";

interface Fund {
  name: string;
  adresse: string;
}

export class VerbundAnsicht {
  readonly root = el("div");
  private stand: Verbund | null = null;
  private verwaltbar = false;
  private code: { text: string; bis: number; port: number | null; qr: SVGElement | null } | null = null;
  private beitreten = false;
  private gefunden: Fund[] | null = null;
  private kamera = false;
  /** Invitation from outside: joined only after a click. */
  private vorschlag: Einladung | null = null;
  private verlassen = false;
  private beschaeftigt = false;
  private uhr = 0;
  /** Inputs are kept while everything around them is drawn again. */
  private adresse = el("input", { id: "verbund-adresse", type: "text", placeholder: "z. B. 192.168.1.20", autocomplete: "off" });
  private ziffern = el("input", {
    id: "verbund-code", type: "text", inputMode: "numeric", autocomplete: "off", maxLength: 9, placeholder: "123 456",
  });
  private name = el("input", { id: "verbund-name", type: "text", maxLength: 40, onchange: () => this.benenne() });

  /** Pushed by the station after every change. */
  zeige(v: Verbund) {
    this.stand = v;
    this.zeichne();
  }

  async lade() {
    try {
      const v = await api<Verbund & { verwaltbar: boolean }>("verbund");
      this.verwaltbar = v.verwaltbar;
      this.zeige(v);
    } catch (e) {
      toast(String((e as Error).message ?? e));
    }
  }

  schlageVor(e: Einladung) {
    this.vorschlag = e;
    this.beitreten = true;
    this.gefunden = [];
    this.adresse.value = e.adresse;
    this.ziffern.value = e.code;
  }

  private async tue(f: () => Promise<unknown>) {
    this.beschaeftigt = true;
    this.zeichne();
    try {
      await f();
    } catch (e) {
      toast(String((e as Error).message ?? e));
    }
    this.beschaeftigt = false;
    await this.lade();
  }

  private benenne() {
    void this.tue(() => api("verbund/name", { name: this.name.value }));
  }

  private async einladen() {
    const c = await api<{ code: string; sekunden: number; port: number | null; adressen: string[] }>("verbund/code", null);
    const einladung = { adresse: c.adressen.join(","), code: c.code, name: this.stand?.name ?? "" };
    this.code = { text: `${c.code.slice(0, 3)} ${c.code.slice(3)}`, bis: Date.now() + c.sekunden * 1000, port: c.port, qr: c.adressen.length ? qrBild(schreibeEinladung(einladung)) : null };
    clearInterval(this.uhr);
    this.uhr = window.setInterval(() => this.zeichne(), 10_000);
  }

  private async suche() {
    this.beitreten = true;
    this.vorschlag = null;
    this.gefunden = null;
    this.zeichne();
    this.kamera = await hatKamera();
    this.gefunden = await api<Fund[]>("verbund/suche");
    if (this.gefunden.length === 1) this.adresse.value = this.gefunden[0].adresse;
  }

  private zeichne() {
    const v = this.stand;
    if (!v) return;
    // Drawing again takes the focus away.
    const aktiv = document.activeElement;
    if (aktiv !== this.name) this.name.value = v.name;
    this.name.disabled = !this.verwaltbar;
    this.root.replaceChildren(
      el("h1", { textContent: "Verbund" }),
      el("p", {
        className: "hint",
        textContent:
          "Mehrere Stationen im selben Netz messen zusammen: Jede zeigt alle Geräte und kann die gemeinsame Messung starten, stoppen und speichern. " +
          "Alles unter „Gespeichert“ gleichen sie untereinander ab, auch Umbenennen und Löschen.",
      }),
      !this.verwaltbar
        ? el("p", { className: "vorsicht", textContent: "Ändern lässt sich der Verbund nur am Rechner der Station selbst." })
        : "",
      el("section", { className: "panel" },
        el("label", { className: "verbund-feld" }, "Name dieser Station", this.name),
      ),
      ...(v.aktiv ? this.mitglied(v) : this.allein()),
    );
    if (aktiv instanceof HTMLElement && this.root.contains(aktiv)) aktiv.focus();
  }

  private knopf(text: string, f: () => Promise<unknown>, className = "") {
    return el("button", { textContent: text, className, disabled: this.beschaeftigt || !this.verwaltbar, onclick: () => void this.tue(f) });
  }

  private allein(): HTMLElement[] {
    if (!this.beitreten) {
      return [
        el("section", { className: "panel" },
          el("h2", { textContent: "Noch kein Verbund" }),
          el("p", { textContent: "Auf der ersten Station gründen, auf allen weiteren beitreten." }),
          el("div", { className: "knoepfe" },
            this.knopf("Verbund gründen", async () => {
              await api("verbund/neu", null);
              await this.einladen();
            }, "primary"),
            this.knopf("Einem Verbund beitreten", () => this.suche()),
          ),
        ),
      ];
    }
    const beitritt = () => {
      if (!this.adresse.value.trim()) throw new Error("Bitte eine Station auswählen oder ihre Adresse eingeben.");
      return api("verbund/beitreten", { adresse: this.adresse.value, code: this.ziffern.value }).then(() => {
        this.beitreten = false;
        this.vorschlag = null;
        this.ziffern.value = "";
      });
    };
    const perKamera = async () => {
      const e = await scanne();
      if (!e) return;
      this.adresse.value = e.adresse;
      this.ziffern.value = e.code;
      await beitritt();
    };
    return [
      el("section", { className: "panel" },
        el("h2", { textContent: "Beitreten" }),
        this.vorschlag
          ? el("p", { id: "verbund-vorschlag", textContent: `Einladung${this.vorschlag.name ? ` von „${this.vorschlag.name}“` : ""} gescannt. Mit „Beitreten“ bestätigen.` })
          : el("p", { textContent: "Auf einer Station des Verbunds „Weitere Station einladen“ drücken. Dort erscheinen ein Code und ein QR-Code." }),
        this.kamera && !this.vorschlag
          ? el("div", { className: "knoepfe" }, this.knopf("QR-Code scannen", perKamera, "primary"))
          : "",
        this.vorschlag
          ? ""
          : this.gefunden === null
          ? el("p", { className: "hint", textContent: "Suche nach Stationen …" })
          : this.gefunden.length
            ? el("ul", { className: "devices" },
                ...this.gefunden.map((g) =>
                  el("li", {},
                    el("button", {
                      className: this.adresse.value === g.adresse ? "gewaehlt" : "",
                      ariaPressed: String(this.adresse.value === g.adresse),
                      onclick: () => {
                        this.adresse.value = g.adresse;
                        this.zeichne();
                      },
                    },
                      el("span", { textContent: g.name }),
                      el("small", { textContent: g.adresse }),
                    ),
                  ),
                ),
              )
            : el("p", { textContent: "Keine einladende Station gefunden. Wird der Code dort angezeigt? Manche Netze verhindern die Suche: dann die Adresse von Hand eingeben." }),
        el("form", {
          onsubmit: (e: Event) => {
            e.preventDefault();
            void this.tue(async () => beitritt());
          },
        },
          el("label", { className: "verbund-feld" }, "Adresse der Station", this.adresse),
          el("label", { className: "verbund-feld" }, "Code", this.ziffern),
          el("div", { className: "knoepfe" },
            el("button", { type: "submit", className: "primary", textContent: "Beitreten", disabled: this.beschaeftigt || !this.verwaltbar }),
            el("button", { type: "button", textContent: "Nochmal suchen", disabled: this.beschaeftigt, onclick: () => void this.tue(() => this.suche()) }),
            el("button", { type: "button", textContent: "Abbrechen", onclick: () => { this.beitreten = false; this.vorschlag = null; this.zeichne(); } }),
          ),
        ),
      ),
    ];
  }

  private mitglied(v: Verbund): HTMLElement[] {
    const rest = this.code ? Math.ceil((this.code.bis - Date.now()) / 60_000) : 0;
    if (rest <= 0) {
      this.code = null;
      clearInterval(this.uhr);
    }
    return [
      el("section", { className: "panel" },
        el("h2", { textContent: "Stationen" }),
        el("ul", { className: "gespeichert", id: "verbund-liste" }, ...v.mitglieder.map((m) => this.zeile(m))),
        v.dateien_offen ? el("p", { className: "hint", textContent: `Noch ${v.dateien_offen} ${v.dateien_offen === 1 ? "Datei" : "Dateien"} zu übertragen.` }) : "",
        v.fehler ? el("p", { className: "vorsicht", textContent: `Abgleich unvollständig: ${v.fehler}` }) : "",
      ),
      el("section", { className: "panel" },
        el("h2", { textContent: "Weitere Station" }),
        this.code
          ? el("div", {},
              el("p", { textContent: "Auf der anderen Station „Verbund“ öffnen, „Einem Verbund beitreten“ wählen und diesen Code eingeben:" }),
              el("p", { className: "code", id: "verbund-anzeige", textContent: this.code.text }),
              this.code.qr && el("p", { textContent: "Oder dort „QR-Code scannen“. Auf Android geht auch die Kamera-App, sie öffnet Messbar." }),
              this.code.qr && el("div", { id: "verbund-qr" }, this.code.qr),
              el("p", {
                className: "hint",
                textContent: `Gilt noch ${rest} ${rest === 1 ? "Minute" : "Minuten"}, auch für mehrere Stationen.${this.code.port ? ` Port für andere Stationen: ${this.code.port}.` : ""}`,
              }),
            )
          : "",
        el("div", { className: "knoepfe" }, this.knopf(this.code ? "Neuer Code" : "Weitere Station einladen", () => this.einladen(), this.code ? "" : "primary")),
      ),
      el("section", { className: "panel" },
        el("h2", { textContent: "Verlassen" }),
        el("p", { textContent: "Gespeichertes bleibt auf dieser Station." }),
        el("div", { className: "knoepfe" },
          ...(this.verlassen
            ? [
                this.knopf("Ja, verlassen", async () => {
                  this.verlassen = false;
                  await api("verbund/verlassen", null);
                  this.code = null;
                }, "stop"),
                el("button", { textContent: "Nein", onclick: () => { this.verlassen = false; this.zeichne(); } }),
              ]
            : [el("button", {
                textContent: "Verbund verlassen", disabled: this.beschaeftigt || !this.verwaltbar,
                onclick: () => { this.verlassen = true; this.zeichne(); },
              })]),
        ),
      ),
    ];
  }

  private zeile(m: Mitglied): HTMLElement {
    const text = [
      m.ich ? "diese Station" : m.online ? "verbunden" : "nicht erreichbar",
      m.online && (m.geraet ?? "kein Gerät"),
      m.misst && "misst",
    ].filter(Boolean).join(" · ");
    return el("li", { className: m.online ? "" : "offline" },
      el("div", {}, el("strong", { textContent: m.name }), el("small", { textContent: text })),
      m.online ? "" : el("div", { className: "knoepfe" }, this.knopf("Aus der Liste nehmen", () => api("verbund/vergessen", { id: m.id }))),
    );
  }
}
