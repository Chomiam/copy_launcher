# Copy Launcher

Lanceur de jeux Windows (`.exe`) pour Linux, en GTK4 (gtk-rs) :

- un préfixe Proton/Wine **indépendant par jeu** ;
- scan des bibliothèques Steam, Heroic et Faugus ;
- téléchargement automatique des trainers FLiNG (flingtrainer.us) ;
- installation de WeMod (login partagé entre les jeux et entre les dossiers de
  données : session conservée dans `~/.config/copy_launcher/wemod_login`) ;
- synchronisation des sauvegardes avec le préfixe Steam du jeu ;
- **journal de lancement par jeu** (menu **⚙ Options → 📜 Log**) : sortie Proton/Wine,
  version de Copy Launcher, distribution + version et Proton utilisé, avec bouton pour
  copier le tout dans le presse-papier ;
- **un seul lancement à la fois par jeu** (refus si le jeu tourne déjà dans son préfixe) ;
- **options de lancement par jeu** (menu **⚙ Options → 🎛 Options de lancement**) :
  arguments passés au jeu au lancement (ex. : `-windowed -nosplash`), conservés
  dans `games.json` et repris par le bouton Lancer, WeMod et le CLI ;
- **barre d'activité** (progression indéterminée + spinner) pendant le premier lancement
  de WeMod (préparation .NET du préfixe, plusieurs minutes) ;
- **popup de nouvelle version** avec commandes copiables pour mettre à jour via eopkg,
  deb et rpm ;
- **jeux à lanceur .NET 2.0 / bootstrapper** (ex. Control) : le bootstrapper s'exécute
  avec Wine Mono le temps du lancement, et le vrai jeu lancé depuis le même dossier
  (`Control_DX12.exe`…) est suivi correctement (WeMod reste ouvert jusqu'à la fin,
  anti-double lancement fiable) ;
- **icône ✎ devant chaque jeu** : modifier manuellement le titre du jeu et/ou le
  chemin de l'exécutable (enregistrés dans `games.json`) ;
- **purge complète depuis 📁 Données** : supprime toutes les données du lanceur
  (`games.json`, `prefixes/`, `trainers/`, `wemod/`, `logs/`) après deux
  confirmations successives, puis relance Copy Launcher ;
- **dossier de données configurable** : par défaut `~/.copy_launcher` (dossier caché du dossier personnel), déplaçable depuis l'interface.

## Dossier de données

Contient `games.json`, `prefixes/`, `trainers/`, `wemod/`, `logs/` (un journal de lancement par jeu) et `bin/`, `LISEZMO.txt` dans la distribution portable.

Ordre de détection au lancement :

1. `COPY_LAUNCHER_HOME=<chemin>` (variable d'environnement, prioritaire) ;
2. dossier choisi dans l'interface (**📁 Données**), enregistré dans `~/.config/copy_launcher/config.json` ;
3. dossier du programme ou son parent s'il contient `games.json` / `prefixes/` (distribution portable `copy_launcher-dist/`) ;
4. `~/.copy_launcher` (défaut) — ou l'ancien emplacement `~/.local/share/copy_launcher` s'il contient déjà des données.

Le bouton **📁 Données** de la barre du haut ouvre une fenêtre pour choisir un autre
dossier et déplacer les données existantes (`games.json`, `prefixes/`, `trainers/`,
`wemod/`, `bin/`, `LISEZMO.txt`…). Le choix est enregistré et prend effet au
prochain lancement (« Réinitialiser » revient à la détection auto).

La **session WeMod** (connexion au compte) est commune à tous les dossiers de
données : elle est conservée dans `~/.config/copy_launcher/wemod_login` (à côté
de `config.json`, hors racine de données), donc changer de dossier de données ou
alterner entre l'installation et la distribution portable ne déconnecte plus WeMod.
À la fermeture du jeu, WeMod reste ~6 s ouvert pour enregistrer son état (compte,
réglages) avant d'être fermé.

En ligne de commande :

```sh
copy_launcher --data-root                      # affiche le dossier de données courant
copy_launcher --move-data-root ~/Jeux/cl      # déplace les données vers un autre dossier
copy_launcher --check-update                   # vérifie s'il existe une nouvelle version sur GitHub
```

## Installation

Solus :

```sh
sudo eopkg -y install https://github.com/papycopy/copy_launcher/releases/download/v1.1.16/copy_launcher-1.1.16-1-1-x86_64.eopkg
```

Debian/Ubuntu :

```sh
curl -fsSL -O https://github.com/papycopy/copy_launcher/releases/download/v1.1.16/copy_launcher_1.1.16-1_amd64.deb
sudo apt install ./copy_launcher_1.1.16-1_amd64.deb
```

Fedora/RHEL/openSUSE :

```sh
sudo dnf -y install https://github.com/papycopy/copy_launcher/releases/download/v1.1.16/copy_launcher-1.1.16-1.x86_64.rpm
```

Dépendance : GTK4 (`libgtk-4` sur Solus, `libgtk-4-1` sur Debian, `gtk4` sur Fedora).

## Utilisation

```sh
copy_launcher                  # interface GTK
copy_launcher <jeu.exe>        # lance directement un jeu avec son préfixe dédié
copy_launcher --check-deps     # vérifie les dépendances (distribution détectée)
copy_launcher --scan           # liste les jeux trouvés dans Steam/Heroic/Faugus
copy_launcher --install-deps   # installe les dépendances manquantes
copy_launcher --help
```

## Compilation et paquets

Dépendances de compilation : Rust (cargo), GTK4 de développement (sur Solus :
`sudo eopkg install libgtk-4-devel`).

```sh
cargo build --release
python3 build_pkg.py           # construit dist/*.deb, dist/*.eopkg et dist/*.rpm
```

`build_pkg.py` n'a besoin que de Python 3 (le `.deb` est écrit en Python pur,
sans `dpkg-deb` ; le `.rpm` sans `rpmbuild`). Le binaire doit être compilé avant.

## Licence

GPL-3.0-or-later (voir `LICENSE`).

## remerciements

Un grand merci a Linuxon (julien684) pour sa contribution et Qwen4 🤖

![screen](Capture.png)
