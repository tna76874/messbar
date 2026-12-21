# Neue Geräte anbinden

Ein Treiber besteht aus bis zu drei Teilen. Vorlage sind `gdx` und `skip8`.

## 1. Protokoll (`crates/messbar-proto/src/<name>.rs`)

Reine Funktionen: Befehle kodieren, empfangene Pakete dekodieren,
Antworten auswerten, Rohwerte umrechnen. Keine Ein-/Ausgabe, keine
Abhängigkeiten. Mit Unit-Tests aus echten Mitschnitten absichern
(z. B. aus Wireshark/usbmon oder einem seriellen Logger).

## 2. Gerätelogik (`crates/messbar-drivers/src/<name>.rs`)

* `Device` implementieren: Handshake beim Öffnen, Kanalliste,
  `start` liefert einen `SampleStream`, `stop`, `close`.
* Nur über `PacketLink` mit dem Gerät sprechen – dann funktioniert die
  Logik mit jedem Transport, auch mit `external` (Android) und in Tests.
* `Driver` implementieren: `scan` findet Geräte, `open` öffnet einen
  Transport und erzeugt das `Device`. Die Treiber-ID ist das Präfix der
  Geräte-ID (`<treiber>:<adresse>`).
* In `default_registry` eintragen.
* Im `open` des `Device` den Link mit `trace::wrap(&descriptor, opened)`
  umhüllen. Dann erscheint der Verkehr in Diagnose-Aufzeichnungen
  (`--trace`, *Diagnose* in der Oberfläche); `trace::parse` liest sie
  zurück, etwa um aus einer Aufzeichnung einen Test zu machen.

## 3. Transport (falls neu)

Vorhanden: USB-HID (`hid.rs`), Linux-ldusb (`ldusb.rs`), Bluetooth LE
(`ble.rs`), extern (`external.rs`). Für **serielle** Interfaces (auch
USB-Seriell-Adapter) bietet sich ein `serial.rs` auf Basis des Crates
`serialport` an: ein Thread liest Bytes und reicht sie weiter, `send`
schreibt. Ältere Interface-Familien, die per RS-232 oder USB-CDC angebunden
sind, lassen sich so ergänzen, ohne Oberfläche oder Station anzufassen.

## Browser und Android

* Browser: `crates/messbar-wasm/src/session.rs` um den Ablauf des neuen
  Protokolls ergänzen und in `web/src/backend/browser.ts` den
  WebHID-/Bluetooth-Filter erweitern. Serielle Geräte gingen über Web Serial.
* Android: `external::Protocol` erweitern und in Kotlin den Transport
  bereitstellen (`UsbHost`, `BleHost`).

## Checkliste

- [ ] Protokoll-Tests mit realen Bytefolgen
- [ ] Tests der Gerätelogik gegen ein simuliertes Gerät auf einem
      `PacketLink` im Speicher: Handshake, Befehle mit Parametern,
      Umrechnung, abgelehnte und unbeantwortete Befehle
      (Beispiel: `messbar-drivers/src/skip8.rs`, Modul `tests`)
- [ ] Ende-zu-Ende-Test mit `ExternalDriver` und simuliertem Gerät
      (Beispiel: `messbar-drivers/src/lib.rs`)
- [ ] Link in `open` mit `trace::wrap` umhüllt (Diagnose-Aufzeichnung)
- [ ] Eintrag in `docs/KOMPATIBILITAET.md`
