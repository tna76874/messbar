# Protokollnotizen

Kurzfassung; die maßgebliche Beschreibung steht als Dokumentation in
`crates/messbar-proto`.

## Paketprotokoll (`gdx`)

* USB-HID (VID `08F7`, PID `0010`): Berichte `[Länge, Daten…]`, 64 Byte.
  Bluetooth LE: Dienst `d91714ef-…`, Befehle an `f4bf14a6-…`, Antworten als
  Benachrichtigung von `b41e6675-…`, Blöcke zu 20 Byte.
* Kopf `[Typ, Länge, Zähler, Prüfsumme]`; Befehle Typ `0x58`, der Zähler
  wird je Befehl um eins verringert, die Prüfsumme ist die Bytesumme.
* Ablauf beim Öffnen: `INIT (1A)` → `GET_STATUS (10)` → `GET_INFO (55)` →
  `GET_DEFAULT_SENSORS_MASK (56)` → `GET_SENSOR_IDS (51)` →
  `GET_SENSOR_INFO (50)` je Kanal.
* Messen: `SET_MEASUREMENT_PERIOD (1B)` in µs, `START (18)` mit Kanalmaske,
  `STOP (19)`. Messpakete Typ `0x20`, Werte als `f32`/`i32`, verschränkt.

## 8-Byte-Protokoll (`skip8`)

* USB-HID, unter Linux vom Kerneltreiber `ldusb` übernommen
  (`/dev/ldusbN`). PID `0002` Thermometer, `0003` Analog-Interface.
* Befehl = 8 Byte `[Befehl, Parameter…]`; `INIT (1A)`,
  `SET_MEASUREMENT_PERIOD (1B)` in Ticks (1 ms bzw. 128 µs),
  `START (18)`, `STOP (19)`, `SET_ANALOG_INPUT_CHANNEL (29)`.
* Messpakete: `[Anzahl, Zähler, Wert0, Wert1, Wert2]`, `i16`.
  Thermometer: `Wert × 1/128 °C`. Analog: 0–5 V `Wert × 2,5/32768 + 2,5`,
  ±10 V `Wert × 10/32768`.

## Offene Punkte

* Sensorerkennung (Widerstands-ID / Sensorspeicher) und Kalibrierungen
  beim Analog-Interface.
* Ultraschall-Bewegungssensor (eigenes 32-Bit-Messformat).

## Ergänzung `skip8`: Sensorerkennung und Bewegungssensor

- Lange Antworten kommen in mehreren Paketen: Bit `0x08` erstes, `0x10` letztes Paket.
- `0x28` liefert die Sensornummer: 0 unbekannt, 1–19 feste Tabelle, ab 20
  Sensorspeicher (128 Bytes) mit `0x27` lesen. Aufbau: `messbar-proto/src/sensor.rs`.
- Bewegungssensor (PID `0004`): ein `i32` je Paket ab Byte 2, Einheit µm.

## Textbefehle (`cmdlist`)

- USB-Bulk (PID `0001`) oder seriell 38400 8N1. Befehl `s{Nummer,Parameter…}` + CR,
  Antwort `{ Zahl, … }` oder `"Text "`. USB füllt auf 64 Bytes auf.
- Ablauf: `s{0}` zurücksetzen, `s{1,Kanal,1}` Sensor erkennen, `s{116,Kanal}` Name,
  `s{115,Kanal}` Daten, `s{3,Intervall,-1,0}` Messung, `s{6,0}` Ende.
- Jeder Messwertsatz endet mit der Zeit seit dem vorigen.

## Adressierte Befehle (`escbus`)

- USB-HID mit 8- oder 64-Byte-Reports (Hersteller-ID `0F11`) oder seriell 38400 8N1.
- `1B Adresse Befehl Parameter…`; ein `1B` in den Daten wird verdoppelt. Module
  der Kaskade: `FF, FE, FC, F8, F0, E0, C0, 80`. Nicht vorhandene antworten nicht.
- Antwort: Ergebniscode (0 = Fehler), dann Werte, höchstes Byte zuerst.
- Messwert: Befehl 18 (Eingang A) oder 19 (B) mit Bereichscode; 2000 Digits = Bereichsende.
