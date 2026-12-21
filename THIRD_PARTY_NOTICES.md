# Hinweise zu Fremdquellen

Messbar enthält keinen fremden Quellcode. Die Umsetzung der Geräteprotokolle
stützt sich auf öffentlich verfügbare, unter der BSD-3-Clause-Lizenz
veröffentlichte Referenzimplementierungen und SDKs des Geräteherstellers
(Copyright © 2010, 2019 Vernier Software & Technology). Daraus übernommen
wurden ausschließlich Fakten zur Kommunikation (Befehlsnummern, Paketaufbau,
USB-/Bluetooth-Kennungen, Umrechnungsfaktoren).

Messbar ist ein unabhängiges Projekt und steht in keiner Verbindung zu
Geräteherstellern. Produkt- und Markennamen gehören ihren jeweiligen
Inhabern und werden nur zur Beschreibung der Kompatibilität genannt.

Abhängigkeiten (Rust-Crates, npm-Pakete) stehen unter ihren eigenen
Lizenzen; siehe `Cargo.lock` bzw. `web/package.json`.
