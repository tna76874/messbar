# Kompatibilität

Diese Liste nennt Gerätefamilien, deren Kommunikationsprotokolle Messbar
umsetzt. Marken gehören ihren Inhabern; Messbar ist ein unabhängiges
Projekt.

| Gerätefamilie | Verbindung | Treiber-ID | Stand |
|---|---|---|---|
| Vernier Go Direct® Sensoren (alle mit USB/Bluetooth) | USB, Bluetooth LE | `gdx-usb`, `gdx-ble` | umgesetzt, Test mit Hardware ausstehend |
| Vernier Go!Temp® | USB | `skip8-usb` | Temperatur, Test ausstehend |
| Vernier Go!Link® mit Analogsensoren | USB | `skip8-usb` | Rohspannung 0–5 V / ±10 V; Sensorerkennung und gespeicherte Kalibrierung folgen |
| Vernier Go!Motion® | USB | – | geplant (eigenes Messformat) |
| Vernier LabQuest® Mini / LabQuest Stream® | USB / Bluetooth | – | geplant, Protokoll nicht offen dokumentiert |
| LD Didactic CASSY | seriell / USB | – | geplant: über den Treibermechanismus anbindbar, siehe [TREIBER.md](TREIBER.md) |

Spektrometer werden derzeit nicht unterstützt.

## Betriebssysteme

| | USB | Bluetooth |
|---|---|---|
| Linux | hidraw bzw. ldusb, udev-Regel nötig | BlueZ |
| Windows 10/11 | ohne Treiberinstallation (HID) | WinRT |
| macOS | ohne Treiberinstallation (HID) | CoreBluetooth (Bluetooth-Freigabe erteilen) |
| Android 8+ | USB-OTG | ja (Berechtigung „Geräte in der Nähe“) |
| Browser | WebHID (Chrome, Edge, ChromeOS) | Web Bluetooth (Chrome, Edge, ChromeOS, Android-Chrome) |
