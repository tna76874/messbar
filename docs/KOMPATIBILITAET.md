# Kompatibilität

Diese Liste nennt Gerätefamilien, deren Kommunikationsprotokolle Messbar
umsetzt. Marken gehören ihren Inhabern; Messbar ist ein unabhängiges
Projekt.

**Kein Treiber wurde bisher an echter Hardware getestet.** „Umgesetzt“ heißt:
nach öffentlicher Dokumentation programmiert und gegen ein simuliertes Gerät
geprüft.

## Vernier (USB-Hersteller-ID `08F7`)

| Gerät | USB-ID | Verbindung | Treiber | Stand |
|---|---|---|---|---|
| Go Direct® Sensoren | `0010` | USB, Bluetooth LE | `gdx-usb`, `gdx-ble` | umgesetzt |
| Go!Temp® | `0002` | USB | `skip8-usb` | umgesetzt |
| Go!Link® mit Analogsensoren | `0003` | USB | `skip8-usb` | umgesetzt: Sensorerkennung, Kalibrierung aus dem Sensor, Rohspannung |
| Go!Motion® | `0004` | USB | `skip8-usb` | umgesetzt (Abstand) |
| Mini GC | `0007` | USB | `skip8-usb` | nur als Analog-Interface, ohne Ofen- und Drucksteuerung |
| LabPro® (nicht mehr erhältlich) | `0001` | USB, seriell | `cmdlist-usb`, `serial` | umgesetzt: 4 analoge und 2 Ultraschall-Eingänge; digitale Eingänge fehlen |
| LabQuest®, LabQuest Mini, 2, 3, Stream® | `0005`, `0008`, … | USB | – | nicht möglich: Protokoll nicht offen dokumentiert |
| SpectroVis®, SpectroVis Plus | `0006`, `0009` | USB | – | nicht möglich: Protokoll nicht offen dokumentiert |

## LD Didactic (USB-Hersteller-ID `0F11`)

| Gerät | USB-ID | Verbindung | Treiber | Stand |
|---|---|---|---|---|
| Sensor-CASSY, Power-CASSY (auch kaskadiert) | `1000` | USB, seriell | `escbus-usb`, `serial` | umgesetzt: Spannung, Stromstärke; Power-CASSY nur ablesen |
| Sensor-CASSY 2 | `1001` | USB | `escbus-usb` | umgesetzt: Spannung, Stromstärke |
| Pocket-CASSY 2, Mobile-CASSY, Mobile-CASSY 2 | `1011`, `1020`, `1021` | USB | `escbus-usb` | Sensorspannung |
| Joule- und Wattmeter | `1080` | USB | `escbus-usb` | umgesetzt: Spannung, Stromstärke |
| UMI P, C, B | `1090`, `10A0`, `10B0` | USB | `escbus-usb` | Sensorspannung |
| Pocket-CASSY (1), Micro-CASSY, Power Analyser u. a. | `1010`, `1031`–`1043` | USB | – | Protokoll nicht beschrieben |
| Röntgengeräte, VideoCom | `1100`, `1101`, `1200` | USB | – | nicht umgesetzt |

Angeschlossene Sensorboxen werden am Typ erkannt (z. B. „Typ 042“), der Wert
erscheint aber als Spannung: Die Umrechnung der einzelnen Boxen steht nicht in
der Protokollbeschreibung. Timer, Zählrohr, Oszilloskop und Ausgänge fehlen noch.

## Projektdateien

| Programm | Endung | Stand |
|---|---|---|
| Logger Pro | `.cmbl` | geprüft an über 1500 echten Dateien |
| Graphical Analysis | `.gambl` | geprüft an 71 echten Dateien; Videos werden nicht gezeigt |
| Graphical Analysis, LabQuest | `.gmbl`, `.qmbl`, `.ambl` | sollte gehen, aber ohne echte Datei geprüft |
| CASSY Lab 2 | `.labx` | geprüft an 239 echten Dateien |
| CASSY Lab 1 | `.lab` | nicht möglich; in CASSY Lab 2 öffnen und als `.labx` speichern |

Übernommen werden Messreihen, Einheiten und die Auswahl der Diagramme, nicht
aber Formeln, Anpassungskurven und Geräteeinstellungen.

## Betriebssysteme

| | USB | Bluetooth |
|---|---|---|
| Linux | hidraw bzw. ldusb, udev-Regel nötig | BlueZ |
| Windows 10/11 | ohne Treiberinstallation (HID); LabPro braucht den WinUSB-Treiber | WinRT |
| macOS | ohne Treiberinstallation (HID) | CoreBluetooth (Bluetooth-Freigabe erteilen) |
| Android 8+ | USB-OTG | ja (Berechtigung „Geräte in der Nähe“) |
| Browser | WebHID (Chrome, Edge, ChromeOS) | Web Bluetooth (Chrome, Edge, ChromeOS, Android-Chrome) |

Im **Browser** laufen Go Direct, Go!Temp und Go!Link (Rohspannung, ohne
Sensorerkennung). Unter **Android** gehen serielle Geräte noch nicht; LabPro geht nur per USB.

## Quellen

- LabPro: [Technical Reference Manual](https://www2.vernier.com/labpro/labpro_tech_manual.pdf)
- Go!-Geräte: [GoIO_SDK](https://github.com/VernierST/GoIO_SDK) (BSD-3-Clause)
- Go Direct: [godirect-js](https://github.com/VernierST/godirect-js) (BSD-3-Clause)
- CASSY: [CASSY SDK](https://www.ld-didactic.de/software/cassysdk.zip), Abschnitt „USB and Serial Protocol“
