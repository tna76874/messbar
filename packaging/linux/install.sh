#!/usr/bin/env bash
# Installs messbar for the current user (start menu entry) and, with
# administrator rights, the udev rule for device access.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
install -Dm755 "$here/messbar" "$HOME/.local/bin/messbar"
install -Dm644 "$here/messbar.desktop" "$HOME/.local/share/applications/messbar.desktop"
install -Dm644 "$here/messbar.svg" "$HOME/.local/share/icons/hicolor/scalable/apps/messbar.svg"
echo "✓ Installiert nach ~/.local/bin/messbar (Startmenü: Messbar)"
if [ ! -f /etc/udev/rules.d/60-messbar.rules ]; then
  echo "→ udev-Regel für den Gerätezugriff installieren (Admin-Passwort):"
  sudo install -m644 "$here/60-messbar.rules" /etc/udev/rules.d/60-messbar.rules
  sudo udevadm control --reload && sudo udevadm trigger
  echo "✓ Geräte einmal aus- und wieder einstecken."
fi
