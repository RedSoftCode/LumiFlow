#!/usr/bin/env bash
# Removes Lumiflow. Your settings (~/.config/lumiflow) are kept unless you pass --purge.
set -euo pipefail
rm -rf "$HOME/.local/share/lumiflow"
rm -f "$HOME/.local/bin/lumiflow" \
      "$HOME/.local/share/applications/lumiflow.desktop" \
      "$HOME/.local/share/icons/hicolor/scalable/apps/lumiflow.svg" \
      "$HOME/.local/share/icons/hicolor/256x256/apps/lumiflow.png" \
      "$HOME/.local/share/icons/hicolor/scalable/apps/lumiflow-ring.svg" \
      "$HOME/.local/share/icons/hicolor/256x256/apps/lumiflow-ring.png"
[ "${1:-}" = "--purge" ] && rm -rf "$HOME/.config/lumiflow"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
echo "Lumiflow removed."
