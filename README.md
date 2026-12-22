# Messbar

Offene Messwerterfassung für den naturwissenschaftlichen Unterricht:
Sensoren und Messinterfaces anschließen, live messen, als Tabelle
exportieren – am PC, auf dem Raspberry Pi, im Browser und auf dem Tablet.

Messbar ist ein eigenständiges, herstellerunabhängiges Projekt. Ziel ist,
dass Schulen vorhandene Messgeräte weiter nutzen können, auch wenn es für
die mitgelieferte Software keine Updates mehr gibt.

| | |
|---|---|
| **Messen** | Live-Werte in großen Kacheln · Diagramm je Kanal · Messintervall wählbar · mehrere Kanäle gleichzeitig |
| **Versuche** | Katalog mit rund 70 Versuchen: auswählen, Gerät anschließen, messen. Einstellungen macht Messbar |
| **Dateien** | Projektdateien anderer Messprogramme öffnen: Diagramme, Tabelle, CSV |
| **Export** | CSV für Tabellenkalkulation (deutsch: Semikolon/Dezimalkomma, oder international) |
| **Geräte** | USB und Bluetooth LE, siehe [Kompatibilität](docs/KOMPATIBILITAET.md) · Demo-Gerät ohne Hardware |
| **Plattformen** | Linux (x86_64, arm64/Raspberry Pi), Windows, macOS, Android 8+, Browser (Chrome/Edge/Chromebook) |

## Drei Wege zum Messen

1. **Messstation** – das Programm `messbar` läuft am Rechner, an dem die
   Geräte stecken, und öffnet die Oberfläche im Browser. Mit
   `messbar serve --listen 0.0.0.0:8080` können auch Tablets, Handys oder
   der Beamer-Rechner im selben Netz zusehen und mitmessen.
2. **Direkt im Browser** – die statische Seite
   (<https://tna76874.github.io/messbar/>)
   verbindet sich über WebHID bzw. Web Bluetooth direkt mit dem Gerät. Nichts
   installieren; ideal für Chromebooks. Braucht Chrome oder Edge.
3. **Android-App** – dieselbe Oberfläche, Geräte per USB-OTG-Adapter oder
   Bluetooth. Die APK liegt bei den
   [Releases](https://github.com/tna76874/messbar/releases); mit
   [Obtainium](https://obtainium.imranr.dev/) und der Repo-URL
   `https://github.com/tna76874/messbar` bleibt die App aktuell.

Alle drei nutzen denselben Protokoll-Code in Rust; die Oberfläche ist für
alle Wege dieselbe.

## Schnellstart

```sh
make demo        # ohne Messgerät ausprobieren
make run         # mit angeschlossenen Geräten
make list        # Geräte auflisten
```

Ohne Rust/Node auf dem Rechner: `./dmake build` baut alles in einem Container
(Docker oder Podman).

### Versuche

*Versuche* führt in drei Schritten durch eine Messung und zeigt für das
gewählte Messgerät eine Zeichnung, welcher Stecker wohin gehört. Messbar
enthält dazu eigene Anleitungen, aber keine Beispieldateien anderer Hersteller
und keine Links darauf. Wer eine Sammlung von Beispielmessungen hat, nimmt sie
unten auf der Seite mit *Katalog laden* auf (eine `.mbkatalog`-Datei, Aufbau in
`web/src/katalog/paket.ts`).

### Speichern

*Speichern* legt eine Messung mit Namen und Uhrzeit unter *Gespeichert* ab.
Dort lassen sich auch geöffnete Projektdateien und Kataloge finden, umbenennen,
löschen und *Als Datei* weitergeben (`.messbar`, JSON).

* **Messstation und Android-App:** auf dem Gerät, das misst. Alle verbundenen
  Browser sehen dieselbe Liste. Ordner: `~/.local/share/messbar` (Linux),
  `~/Library/Application Support/messbar` (macOS), `%APPDATA%\messbar`
  (Windows) oder `messbar serve --daten <ORDNER>`.
* **Statische Seite:** in der Datenbank des Browsers.

Ist die Station mit `--listen 0.0.0.0:…` im Netz freigegeben, brauchen andere
Geräte einen **Zugangscode**. Er steht im Startfenster und auf der Seite *Messen*
unter *Andere Geräte* und gilt bis zum Beenden. Mit `--zugangscode CODE` bleibt er
immer gleich, `--ohne-zugangscode` schaltet ihn ab. Wer den Code hat, darf alles:
messen, Gespeichertes ansehen und löschen. Die Verbindung selbst ist nicht
verschlüsselt (HTTP); wer das Netz abhört, kann auch den Code mitlesen.

### Mehrere Stationen im Verbund

Mehrere Rechner mit Messbar im selben Netz messen auf Wunsch gemeinsam:

1. Auf der ersten Station *Verbund → Verbund gründen*. Es erscheint ein
   sechsstelliger Code.
2. Auf jeder weiteren *Verbund → Einem Verbund beitreten*, Station auswählen,
   Code eingeben. Mit Kamera geht es schneller: *QR-Code scannen*, oder auf
   Android den QR-Code mit der Kamera-App scannen, sie öffnet Messbar.

Danach zeigt jede Station alle Geräte und kann die gemeinsame Messung starten,
stoppen, speichern und als CSV ausgeben. Eine Hauptstation gibt es nicht: Fällt
eine aus, messen die übrigen weiter. Kommt sie zurück, holt sie Fehlendes nach.
Alles unter *Gespeichert* gleichen die Stationen untereinander ab.

* **Zugang:** Die Stationen reden verschlüsselt miteinander (TCP-Port 47810,
  Suche über UDP-Port 47810; beide nur offen, solange es einen Verbund gibt). Die
  Firewall muss sie zulassen. Die Oberfläche muss dafür *nicht* im Netz
  freigegeben sein. Ist sie es doch (`--listen 0.0.0.0:…`), kommt jeder mit dem
  Zugangscode auch an die Geräte und das Gespeicherte des ganzen Verbunds.
* **Findet die Suche nichts**, blockiert das Netz sie vermutlich: Adresse von Hand
  eingeben. Trennt ein Gäste-WLAN alle Geräte voneinander, geht kein Verbund.
* **Ausschließen:** „Aus der Liste nehmen“ räumt nur auf. Wer einmal dabei war,
  kennt den Schlüssel; im Zweifel überall verlassen und neu gründen.
* **Ohne Bildschirm** (z. B. Raspberry Pi): mit `--fernverwaltung` lässt sich der
  Verbund auch von einem anderen Rechner aus verwalten, `--station NAME` gibt
  der Station einen Namen.

### Kommandozeile

```sh
messbar list
messbar record gdx-usb:/dev/hidraw3 --period-ms 100 --duration 30 --de -o messung.csv
messbar --demo serve --listen 0.0.0.0:8080
```

### Linux: Gerätezugriff

Damit normale Benutzer auf USB-Geräte zugreifen dürfen, einmal die udev-Regel
installieren und die Geräte neu einstecken:

```sh
make install-udev
```

Bluetooth benötigt BlueZ (auf allen gängigen Distributionen vorhanden).

### Wenn ein Gerät nicht funktioniert

Eine Diagnose-Aufzeichnung hilft, den Fehler ohne das Gerät zu finden. Sie
enthält nur die Daten zwischen Programm und Gerät sowie Fehlermeldungen.

* **Oberfläche** (Station, Android-App, Browser): unten links *Diagnose* →
  *Rohdaten aufzeichnen* einschalten, **dann** verbinden und den Fehler
  nachstellen, anschließend *Diagnose speichern*.
* **Kommandozeile:** `--trace` vor den Befehl setzen, z. B.
  `messbar --trace diagnose.txt record <gerät> --duration 10`.

Die Datei (`messbar-diagnose-….txt`) zusammen mit einer kurzen Beschreibung
in einem Issue anhängen.

## Aufbau

```
crates/
  messbar-proto    Geräteprotokolle, rein (ohne Ein-/Ausgabe), gut testbar
  messbar-core     Gerätemodell, Treiber-Schnittstelle, Aufzeichnung, CSV, Simulator
  messbar-drivers  USB-HID, Linux-ldusb, Bluetooth LE, „externe“ Geräte (Android)
  messbar-import   Liest Projektdateien anderer Messprogramme
  messbar-server   Programm `messbar`: Messstation (HTTP + WebSocket) und CLI
  messbar-wasm     Protokoll-Sitzungen für den Browser (WebAssembly)
  messbar-android  JNI-Brücke für die Android-App
web/                Oberfläche (TypeScript, ohne Framework)
android/            Android-App (Kotlin, WebView)
```

Details: [docs/ARCHITEKTUR.md](docs/ARCHITEKTUR.md) ·
neue Geräte anbinden: [docs/TREIBER.md](docs/TREIBER.md) ·
Protokollnotizen: [docs/PROTOKOLLE.md](docs/PROTOKOLLE.md)

## Entwicklung

```sh
make test        # Rust (fmt, clippy, Tests) + Oberfläche
make e2e         # Oberfläche in Chromium durchklicken lassen (Bildschirmfotos in target/e2e)
make live        # gebauten Stand ansehen: http://127.0.0.1:8090
make dev         # Oberfläche mit Live-Neuladen (Station muss laufen)
make pages       # statische Seite bauen
make android     # APK (oder ./dmake android)
make keystore    # einmalig: Signierschlüssel für Releases (oder ./dmake keystore)
```

Releases: Ein Tag `v*` baut über GitHub Actions alle Pakete (Linux,
Windows, macOS, Android) und veröffentlicht die statische Seite.

```sh
make push                 # nur den Branch pushen, CI prüft
make bump [BUMP=minor]    # Version erhöhen, Commit und Tag lokal
make release              # Branch und Tag pushen → Release wird gebaut
make retag                # Tag auf den aktuellen Commit setzen, neu bauen
```

## Android

Release-APKs müssen immer mit demselben Schlüssel signiert sein, sonst lässt
sich die installierte App (auch über Obtainium) nicht aktualisieren. Einmalig:

```sh
make keystore    # oder ./dmake keystore (ohne JDK auf dem Rechner)
```

Das legt `~/.config/messbar/messbar-release.jks` samt Passwortdatei an und
zeigt die vier GitHub-Secrets (`ANDROID_KEYSTORE_BASE64`,
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`)
mit fertigen `gh secret set`-Befehlen. Schlüssel und Passwort gut sichern.
Ohne die Secrets bricht der Android-Teil des Releases ab.

## Status

Frühe Entwicklungsphase. Protokolle und Gerätelogik sind anhand offener
Referenzen umgesetzt und mit simulierten Geräten getestet; Rückmeldungen mit
echter Hardware sind sehr willkommen (Gerät, Betriebssystem, Ausgabe von
`RUST_LOG=debug messbar list`).

## Lizenz

MIT oder Apache-2.0, nach Wahl. Hinweise zu Fremdquellen:
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
