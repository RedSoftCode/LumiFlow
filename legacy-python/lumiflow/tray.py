"""Notification-area (system tray) icon with a menu, so Lumiflow can keep running in the
background when its window is closed. Needs Qt (installed together with pywebview[qt])."""
import os
import threading

from . import config
from .server import engine

ICON = os.path.join(os.path.dirname(os.path.abspath(__file__)), "web", "icon.png")

TEXT = {
    "en": {"open": "Open Lumiflow", "start": "Start sync", "stop": "Stop sync", "quit": "Quit",
           "bg": "Lumiflow keeps running in the notification area."},
    "fr": {"open": "Ouvrir Lumiflow", "start": "Démarrer la synchro", "stop": "Arrêter la synchro",
           "quit": "Quitter", "bg": "Lumiflow continue en arrière-plan, dans la zone de notification."},
}


def _lang():
    lang = config.load().get("lang") or os.environ.get("LANG", "en")
    return "fr" if lang.lower().startswith("fr") else "en"


class Tray:
    """Create it from the GUI thread, after the QApplication exists."""

    def __init__(self, win, request_quit):
        from qtpy.QtGui import QIcon
        from qtpy.QtWidgets import QMenu, QSystemTrayIcon
        self.win, self.request_quit = win, request_quit
        self.told = False
        self.icon = QSystemTrayIcon(QIcon(ICON))
        self.icon.setToolTip("Lumiflow")
        self.menu = QMenu()
        self.menu.addAction(self.t("open"), self.show_window)
        self.toggle = self.menu.addAction(self.t("start"), self.toggle_sync)
        self.menu.addSeparator()
        self.menu.addAction(self.t("quit"), self.request_quit)
        self.menu.aboutToShow.connect(self.refresh)
        self.icon.setContextMenu(self.menu)
        self.icon.activated.connect(self.on_activated)
        self.icon.show()
        self._QSystemTrayIcon = QSystemTrayIcon

    @staticmethod
    def available():
        from qtpy.QtWidgets import QSystemTrayIcon
        return QSystemTrayIcon.isSystemTrayAvailable()

    def t(self, key):
        return TEXT[_lang()][key]

    def refresh(self):
        self.toggle.setText(self.t("stop") if engine.running() else self.t("start"))

    def show_window(self):
        self.win.show()

    def toggle_sync(self):
        def work():  # stopping can take a moment: keep the menu responsive
            if engine.running():
                engine.stop()
            elif config.load().get("ip"):
                engine.start("sync")
            else:
                self.win.show()
        threading.Thread(target=work, daemon=True).start()

    def on_activated(self, reason):
        if reason == self._QSystemTrayIcon.ActivationReason.Trigger:  # left click
            self.win.show()

    def hidden_notice(self):
        if not self.told:
            self.told = True
            self.icon.showMessage("Lumiflow", self.t("bg"), self._QSystemTrayIcon.MessageIcon.Information, 4000)
