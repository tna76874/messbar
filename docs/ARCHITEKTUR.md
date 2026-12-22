# Architektur

## Schichten

```
 Oberfläche (web/)                Kommandozeile
      │ HTTP/WebSocket                  │
 messbar-server ── Station ── Registry (messbar-core)
                                   │  Driver / Device
 messbar-drivers  Gerätelogik:  gdx.rs, skip8.rs
                   Transporte:   hid.rs, ldusb.rs, ble.rs, external.rs
                                   │  PacketLink (Bytes rein/raus)
 messbar-proto    Kodierung/Dekodierung, ohne Ein-/Ausgabe
```

* **messbar-proto** wandelt nur Bytes in Nachrichten und zurück. Keine
  Threads, keine Zeitgeber – deshalb läuft derselbe Code nativ, als
  WebAssembly und auf Android, und lässt sich mit aufgezeichneten Bytefolgen
  testen.
* **messbar-core** definiert das Gerätemodell: `Driver` (suchen, öffnen),
  `Device` (Kanäle, Start/Stopp, Strom von `Sample`s), `Registry`
  (alle Treiber), `Recording` (Aufzeichnung, CSV) und den Simulator.
* **messbar-drivers** verbindet Protokolle mit Transporten. Ein Transport
  implementiert `PacketLink` und liefert empfangene Datenblöcke über einen
  Kanal; die Gerätelogik ist transportunabhängig.
* **messbar-server** hält genau ein geöffnetes Gerät (die „Station“),
  zeichnet auf und verteilt Status und Messwerte an beliebig viele Clients.

## Drei Laufzeitumgebungen

| | Gerätezugriff | Protokoll | Oberfläche |
|---|---|---|---|
| Station (PC, Pi) | hidapi, ldusb, btleplug | `messbar-drivers` | vom Server ausgeliefert |
| Browser | WebHID, Web Bluetooth (JavaScript) | `messbar-wasm` (Rust → WebAssembly) | statische Seite |
| Android | UsbManager, BluetoothGatt (Kotlin) | `messbar-drivers` über `external.rs` | WebView auf 127.0.0.1 |

Die Oberfläche erkennt beim Start, ob sie von einer Station kommt
(`/api/info`), und nutzt sonst den direkten Gerätezugriff des Browsers.

## Schnittstelle der Station

| Route | Zweck |
|---|---|
| `GET /api/info` | Name, Version, ob ein Zugangscode fehlt |
| `POST /api/zugang` `{ "code": … }` | Zugang für andere Geräte (Cookie); ohne ihn geht dort nur `info` |
| `GET /api/devices?timeout=4` | Geräte suchen |
| `GET /api/status` | Zustand |
| `POST /api/connect` `{ "id": … }` | Gerät öffnen |
| `POST /api/start` `{ "period": 0.1, "channels": [1] }` | Messung starten (Sekunden) |
| `POST /api/stop`, `POST /api/disconnect?station=…` | ohne `station`: eigenes Gerät |
| `GET /api/export.csv?format=de` | Aufzeichnung als CSV |
| `GET /api/live` (WebSocket) | `status`, `samples` (`[kanal, index, zeit, wert]`), `cleared`, `library`, `verbund` |

Neu verbundene Clients erhalten sofort den Zustand und alle bisherigen Werte.

Verwaltung des Verbunds (nur vom Rechner selbst, außer mit `--fernverwaltung`):
`GET /api/verbund`, `GET /api/verbund/suche` und `POST /api/verbund/…` mit `neu`,
`code`, `beitreten`, `verlassen`, `name`, `vergessen`.

## Verbund

`messbar-server/src/mesh/` legt sich zwischen Schnittstelle und Station. Ohne
Verbund reicht es alles durch.

* **Verbindungen** (`channel.rs`, `peer.rs`): Jede Station hält eine TCP-Verbindung
  zu jeder anderen, verschlüsselt mit Noise (`NNpsk0`) und dem gemeinsamen
  Schlüssel des Verbunds. Beim Beitritt macht SPAKE2 aus dem kurzen Code einen
  sicheren Schlüssel; Mithören hilft nicht beim Raten, und nach fünf falschen
  Versuchen ist der Code verbraucht. Der Schlüssel liegt in `verbund.json` im
  Datenordner.
* **QR-Code:** `messbar://verbund?adresse=IP:PORT,…&code=…&name=…`. Gescannt in der
  Oberfläche (`web/src/verbund/qr.ts`) oder mit der Kamera-App, dann öffnet Android
  die App über diesen Link und fragt vor dem Beitritt nach. Die Kamera geben
  Browser nur am Rechner der Station selbst frei (sonst wäre HTTPS nötig).
* **Suche** (`discovery.rs`): Frage per UDP-Rundruf, damit auch Stationen mit neuer
  Adresse wiedergefunden werden. Antworten sind nur Hinweise, geprüft wird beim
  Verbinden.
* **Gemeinsame Messung** (`run.rs`): Wer startet, vereinbart mit allen Beteiligten
  einen Zeitpunkt. Den Uhrenunterschied schätzt jede Verbindung laufend aus
  Hin- und Rückweg. Jede Station meldet, wie viel später ihr Gerät wirklich
  startete; was vor dem letzten Start gemessen wurde, entfällt. Alle messen mit
  demselben Intervall, Zeile *n* ist überall derselbe Augenblick, auf höchstens ein
  halbes Intervall genau. Dazu kommt, was ein Gerät selbst zum Anlaufen braucht.
* **Keine Hauptstation:** Jede Station setzt die Aufzeichnung selbst zusammen und
  holt die Werte direkt bei der Quelle, fortlaufend ab dem letzten bekannten Wert.
  Nach einer Unterbrechung entsteht so keine Lücke.
* **Sammlung:** Jede Station nennt ihre Einträge; es gilt die jüngere Änderung.
  Inhalte werden einzeln im Hintergrund geholt, kleine zuerst, und an der
  Prüfsumme geprüft.

Grenzen: Messwerte werden nicht über dritte Stationen weitergereicht, alle müssen
sich gegenseitig erreichen. Unterschiedlich schnell laufende Geräteuhren gleicht
Messbar bei langen Messungen nicht aus.
