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
| `GET /api/info` | Name, Version |
| `GET /api/devices?timeout=4` | Geräte suchen |
| `GET /api/status` | Zustand |
| `POST /api/connect` `{ "id": … }` | Gerät öffnen |
| `POST /api/start` `{ "period": 0.1, "channels": [1] }` | Messung starten (Sekunden) |
| `POST /api/stop`, `POST /api/disconnect` | |
| `GET /api/export.csv?format=de` | Aufzeichnung als CSV |
| `GET /api/live` (WebSocket) | `status`, `samples` (`[kanal, index, zeit, wert]`), `cleared` |

Neu verbundene Clients erhalten sofort den Zustand und alle bisherigen Werte.
