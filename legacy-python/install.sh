#!/usr/bin/env bash
# Lumiflow installer / Installateur Lumiflow
# Works on Fedora/Bazzite/Silverblue, Ubuntu/Debian/Mint, Arch/Manjaro, openSUSE.
# No root needed for Lumiflow itself (everything goes in your home folder); a password is only
# asked if some system components are missing.
#   bash install.sh            install or update
#   bash install.sh --check    only show what would be done
set -uo pipefail

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP="$HOME/.local/share/lumiflow"
BIN="$HOME/.local/bin/lumiflow"
VENV="$APP/venv"
DRY=0; [ "${1:-}" = "--check" ] && DRY=1

case "${LC_ALL:-${LANG:-en}}" in fr*) FR=1 ;; *) FR=0 ;; esac
tr() { if [ "$FR" = 1 ]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }
title() { printf '\n\033[1;35m== %s\033[0m\n' "$1"; }
ok()    { printf '  \033[32m✔\033[0m %s\n' "$1"; }
warn()  { printf '  \033[33m!\033[0m %s\n' "$1"; }
fail()  { printf '  \033[31m✘\033[0m %s\n' "$1"; }
ask()   { local a; read -r -p "  $1 " a </dev/tty || a=""; case "${a:-}" in ""|[YyOo]*) return 0 ;; *) return 1 ;; esac; }

printf '\n\033[1m   Lumiflow  -  %s\033[0m\n' "$(tr "Installation" "Installation")"
[ "$DRY" = 1 ] && warn "$(tr "Mode vérification : rien ne sera modifié." "Check mode: nothing will be changed.")"

# ---------------------------------------------------------------- 1. system
title "1/5  $(tr "Vérification de ton système" "Checking your system")"
PY=/usr/bin/python3; [ -x "$PY" ] || PY="$(command -v python3 || true)"
if [ -z "$PY" ]; then
  fail "$(tr "Python 3 est introuvable. Installe-le avec le gestionnaire de logiciels de ta distribution, puis relance." "Python 3 not found. Install it with your distribution's software manager, then run this again.")"
  exit 1
fi
if ! "$PY" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 9) else 1)'; then
  fail "$(tr "Python 3.9 ou plus récent est nécessaire." "Python 3.9 or newer is required.")"; exit 1
fi
ok "Python $("$PY" -c 'import sys; print("%d.%d" % sys.version_info[:2])')"
ARCH="$(uname -m)"
case "$ARCH" in x86_64|aarch64) ok "$ARCH" ;; *) warn "$(tr "Processeur $ARCH non testé." "Processor $ARCH is untested.")" ;; esac
case "${XDG_SESSION_TYPE:-}" in
  wayland) ok "$(tr "Session Wayland" "Wayland session")" ;;
  x11) warn "$(tr "Session X11 : le partage d'écran passe aussi par le portail, mais Lumiflow est surtout testé sous Wayland." "X11 session: screen sharing also uses the portal, but Lumiflow is mostly tested on Wayland.")" ;;
esac

# ---------------------------------------------------------------- 2. packages
title "2/5  $(tr "Composants du système" "System components")"
PM=""; PKGS=""; CHECK=""; INSTALL=""
if [ -f /run/ostree-booted ]; then
  PM="ostree"
elif command -v apt-get >/dev/null; then
  PM="apt"; CHECK="dpkg -s"; INSTALL="sudo apt-get install -y"
  PKGS="python3-venv python3-gi gir1.2-gstreamer-1.0 gir1.2-gst-plugins-base-1.0 gstreamer1.0-pipewire gstreamer1.0-plugins-base gstreamer1.0-plugins-good libxcb-cursor0 libegl1 libgl1 libxkbcommon-x11-0 libnss3 libxcomposite1 libxdamage1 libxrandr2 libxtst2 libdbus-1-3"
elif command -v dnf >/dev/null; then
  PM="dnf"; CHECK="rpm -q"; INSTALL="sudo dnf install -y"
  PKGS="python3 python3-gobject gstreamer1-plugins-base gstreamer1-plugins-good pipewire-gstreamer xcb-util-cursor mesa-libEGL libxkbcommon-x11 nss"
elif command -v pacman >/dev/null; then
  PM="pacman"; CHECK="pacman -Q"; INSTALL="sudo pacman -S --needed --noconfirm"
  PKGS="python python-gobject gst-plugins-base gst-plugins-good gst-plugin-pipewire xcb-util-cursor libxkbcommon-x11 nss"
elif command -v zypper >/dev/null; then
  PM="zypper"; CHECK="rpm -q"; INSTALL="sudo zypper install -y"
  PKGS="python3 python3-gobject python3-gobject-Gdk gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugin-pipewire libxcb-cursor0 libxkbcommon-x11-0 mozilla-nss"
fi
MISSING=""
if [ "$PM" = "ostree" ]; then
  ok "$(tr "Système immuable (Bazzite, Silverblue...) : les composants sont déjà inclus, rien à installer." "Immutable system (Bazzite, Silverblue...): the components are already included, nothing to install.")"
elif [ -n "$PM" ]; then
  for p in $PKGS; do $CHECK "$p" >/dev/null 2>&1 || MISSING="$MISSING $p"; done
  if [ -z "$MISSING" ]; then
    ok "$(tr "Tous les composants nécessaires sont déjà présents." "All required components are already present.")"
  else
    warn "$(tr "Composants manquants :" "Missing components:")$MISSING"
    if [ "$DRY" = 1 ]; then
      echo "  $INSTALL$MISSING"
    elif ask "$(tr "Les installer maintenant ? Ton mot de passe sera demandé. [O/n]" "Install them now? Your password will be asked. [Y/n]")"; then
      if [ "$PM" = apt ]; then sudo apt-get update >/dev/null 2>&1 || true; fi
      # shellcheck disable=SC2086
      if $INSTALL $MISSING; then ok "$(tr "Composants installés." "Components installed.")"
      else
        warn "$(tr "Installation en bloc impossible, essai paquet par paquet..." "Bulk install failed, trying one package at a time...")"
        for p in $MISSING; do $INSTALL "$p" >/dev/null 2>&1 || warn "$(tr "ignoré :" "skipped:") $p"; done
      fi
    else
      warn "$(tr "Ignoré. Si quelque chose ne marche pas, relance l'installateur et accepte." "Skipped. If something does not work, run the installer again and accept.")"
    fi
  fi
else
  warn "$(tr "Distribution non reconnue. Il te faut : Python 3 (avec venv), PyGObject, GStreamer avec le plugin PipeWire." "Unknown distribution. You need: Python 3 (with venv), PyGObject, GStreamer with the PipeWire plugin.")"
fi

[ "$DRY" = 1 ] && { title "$(tr "Fin de la vérification" "End of the check")"; exit 0; }

# ---------------------------------------------------------------- 3. files
title "3/5  $(tr "Installation de Lumiflow" "Installing Lumiflow")"
mkdir -p "$APP" "$HOME/.local/bin" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/scalable/apps" "$HOME/.local/share/icons/hicolor/256x256/apps"
rm -rf "$APP/src"; mkdir -p "$APP/src"
cp -r "$SRC/lumiflow" "$APP/src/"
find "$APP/src" -name '__pycache__' -prune -exec rm -rf {} + 2>/dev/null
ok "$(tr "Programme copié dans" "Program copied to") $APP"

# Private Python environment. It must use the SAME Python as the system: the system's
# GObject/GStreamer bindings (screen capture) are compiled for that exact version.
want="$("$PY" -c 'import sys; print(sys.version_info[:2])')"
if [ -x "$VENV/bin/python" ] && [ "$("$VENV/bin/python" -c 'import sys; print(sys.version_info[:2])' 2>/dev/null)" != "$want" ]; then rm -rf "$VENV"; fi
if [ -f "$VENV/pyvenv.cfg" ] && grep -q "include-system-site-packages = true" "$VENV/pyvenv.cfg"; then rm -rf "$VENV"; fi
if [ ! -x "$VENV/bin/python" ]; then
  if ! "$PY" -m venv "$VENV" 2>/dev/null; then
    fail "$(tr "Impossible de créer l'environnement Python (paquet python3-venv manquant ?)." "Could not create the Python environment (missing python3-venv package?).")"
    exit 1
  fi
fi
SITE="$("$VENV/bin/python" -c 'import sysconfig; print(sysconfig.get_paths()["purelib"])')"
rm -f "$SITE/lumiflow-system.pth" "$SITE/gi"
GI="$("$PY" -c 'import gi, os; print(os.path.dirname(gi.__file__))' 2>/dev/null || true)"
if [ -n "$GI" ] && [ -d "$GI" ]; then
  ln -s "$GI" "$SITE/gi"; ok "$(tr "Capture d'écran du système trouvée." "System screen-capture support found.")"
else
  fail "$(tr "PyGObject (python3-gobject) est introuvable : la capture d'écran ne marchera pas." "PyGObject (python3-gobject) not found: screen capture will not work.")"
fi

printf '  %s\n' "$(tr "Téléchargement de la fenêtre d'application (environ 150 Mo, une minute ou deux)..." "Downloading the application window (about 150 MB, a minute or two)...")"
if "$VENV/bin/python" -m pip install --quiet --disable-pip-version-check --upgrade "pywebview[qt]" 2>&1 | tail -n 5 \
   && "$VENV/bin/python" -c "import webview, qtpy" 2>/dev/null; then
  ok "$(tr "Fenêtre d'application installée." "Application window installed.")"
else
  warn "$(tr "Fenêtre d'application non installée (connexion internet ?). Lumiflow s'ouvrira dans une fenêtre Chrome/Chromium à la place." "Application window not installed (internet connection?). Lumiflow will open in a Chrome/Chromium window instead.")"
fi

# ---------------------------------------------------------------- 4. shortcuts
title "4/5  $(tr "Raccourcis" "Shortcuts")"
cat > "$BIN" <<LAUNCHER
#!/usr/bin/env bash
export PYTHONPATH="$APP/src\${PYTHONPATH:+:\$PYTHONPATH}"
exec "$VENV/bin/python" -m lumiflow "\$@"
LAUNCHER
chmod +x "$BIN"
# New file names on purpose: desktops cache icons by name, an updated file would keep the old picture.
rm -f "$HOME/.local/share/icons/hicolor/scalable/apps/lumiflow.svg" "$HOME/.local/share/icons/hicolor/256x256/apps/lumiflow.png"
ICON="$HOME/.local/share/icons/hicolor/scalable/apps/lumiflow-ring.svg"
cp "$SRC/packaging/lumiflow.svg" "$ICON"
cp "$SRC/lumiflow/web/icon.png" "$HOME/.local/share/icons/hicolor/256x256/apps/lumiflow-ring.png"
sed -e "s|@BIN@|$BIN|" -e "s|@ICON@|$ICON|" "$SRC/packaging/lumiflow.desktop" > "$HOME/.local/share/applications/lumiflow.desktop"
chmod +x "$HOME/.local/share/applications/lumiflow.desktop"
touch "$HOME/.local/share/icons/hicolor" "$HOME/.local/share/applications"
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$HOME/.local/share/icons/hicolor" 2>/dev/null
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" 2>/dev/null
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 --noincremental >/dev/null 2>&1
ok "$(tr "Entrée « Lumiflow » ajoutée au menu des applications." "“Lumiflow” added to your applications menu.")"

# ---------------------------------------------------------------- 5. check
title "5/5  $(tr "Vérification finale" "Final check")"
"$BIN" doctor
printf '\n\033[1;32m%s\033[0m\n' "$(tr "Terminé ! Ouvre « Lumiflow » depuis le menu des applications." "Done! Open “Lumiflow” from your applications menu.")"
case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) printf '%s\n' "$(tr "(Pour l'ouvrir au terminal, ajoute ~/.local/bin à ton PATH.)" "(To start it from a terminal, add ~/.local/bin to your PATH.)")" ;; esac
