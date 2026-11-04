# Lumiflow

Éclairage d'ambiance (« ambilight ») pour **Linux sous Wayland** et **bandes LED en réseau**.
Lumiflow regarde les bords de ton écran et envoie les couleurs correspondantes à ta bande, en temps réel.

*English: [README.md](README.md)*

- Fonctionne sous **Wayland** (KDE Plasma, GNOME...) via le portail de partage d'écran standard. Pas de root, pas d'X11.
- Une fenêtre simple : choisis ton type de bande, entre son adresse IP, appuie sur le bouton.
- Aperçu en direct de ce qu'affiche la bande, avec un halo flouté qui suit l'écran.
- Trois modes (Réactif, Équilibré, Doux), luminosité, intensité des couleurs, répartition des LED par côté.
- Interface en français et en anglais.
- **Pilotes** modulaires : facile d'ajouter de nouvelles marques.

## Bandes prises en charge

| Pilote | Protocole | État |
|---|---|---|
| **Govee** | Contrôle LAN, mode segments « razer » (UDP 4003) | Testé sur une Gaming Light Strip G1 (28 couleurs max). Les autres modèles peuvent différer. |
| **WLED** | DDP (UDP 4048) | Écrit d'après la spécification, testé unitairement, **pas encore sur du vrai matériel**. |
| **E1.31 / sACN** | Unicast, 170 LED par univers | Idem. |
| **Art-Net** | ArtDmx unicast | Idem. |

Aucun lien avec Govee, WLED ou les autres marques citées. Si tu testes un pilote sur du vrai matériel,
ouvre un ticket pour nous dire comment ça s'est passé.

## Installation

Il faut Python 3.9+, GStreamer avec le plugin PipeWire et PyGObject (déjà présents sur Bazzite, Fedora KDE, Ubuntu, Arch...).

```bash
bash install.sh
```

Tout est installé dans ton dossier personnel (`~/.local`), une entrée **Lumiflow** apparaît dans le menu des
applications. `bash uninstall.sh` supprime tout. Pour voir ce qui manque : `lumiflow doctor`.

## Utilisation

1. Ouvre **Lumiflow**, va dans **Bande LED**, choisis le type et entre l'adresse IP.
   Pour Govee, active d'abord le « Contrôle LAN » dans l'appli Govee Home.
2. Vérifie la répartition avec **Test arc-en-ciel** (1re LED blanche, puis rouge → violet) et **Test des côtés**.
3. Dans **Synchro**, appuie sur le bouton. La première fois, ton bureau demande quel écran partager :
   choisis ton moniteur. Lumiflow s'en souvient.

Les réglages sont dans `~/.config/lumiflow/`.

## Licence

MIT, voir [LICENSE](LICENSE).
