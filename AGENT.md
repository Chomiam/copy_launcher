# Guide Agent & Architecture — Copy Launcher (`AGENT.md`)

Ce document constitue la référence technique pour tout développeur ou agent IA intervenant sur **Copy Launcher**. Il décrit l'état actuel du projet, les pièges critiques identifiés sur le terrain sous Linux/GTK4/Proton, ainsi que les règles d'architecture modulaire à respecter impérativement.

---

## 1. État actuel & vue d'ensemble du projet

### Objectif
**Copy Launcher** est un lanceur graphique Linux écrit en **Rust + GTK4 (`gtk-rs`)** dédié aux jeux Windows (`.exe`) exécutés via **Proton** ou **Wine**, avec **un préfixe totalement isolé par jeu**.

Ses fonctionnalités principales couvrent :
- la création et la gestion d'un préfixe Proton (`compatdata/pfx`) ou Wine (`wine_prefix`) dédié par jeu, avec sélection fine de la version de Proton et journalisation complète des lancements (`logs/<clé>.log`) ;
- la détection automatique des bibliothèques **Steam** (multi-racines + `libraryfolders.vdf`), **Heroic Games Launcher** (natif + Flatpak + `~/Games/Heroic`) et **Faugus Launcher** (natif + Flatpak) ;
- la recherche, le téléchargement et le lancement simultané de trainers **FLiNG** (`flingtrainer.com` / `flingtrainer.us`) dans le même préfixe que le jeu ;
- l'installation et l'exécution de **WeMod / Wand** (préparation automatique `.NET Framework 4.8`, polices Windows, `mscoree.dll` natif, `DWriteCore.dll`, et partage de la session utilisateur entre toutes les installations) ;
- la synchronisation bidirectionnelle des sauvegardes (**pull** au lancement, **push** à la fermeture) avec le préfixe Steam officiel du jeu (détection auto UE4/UE5 & `Saved Games`, recherche **PCGamingWiki**, ou sélection manuelle) ;
- la récupération et l'affichage des métadonnées / jaquettes des jeux, ainsi que la vérification et l'installation des mises à jour publiées sur GitHub (`papycopy/copy_launcher`).

### Prérequis techniques & compilation
- **Langage & Édition** : Rust `edition = "2024"` — nécessite une toolchain **Rust `stable` >= 1.89** (requise à la fois pour l'édition 2024 et pour `std::fs::File::try_lock` utilisé par le verrou d'instance unique).
- **Interface graphique** : `gtk4 = { version = "0.9", features = ["v4_10"] }` (nécessite les en-têtes système `libgtk-4-dev` / `gtk4-devel` / `libgtk-4-devel` >= 4.10 et `pkg-config`).
- **Dépendances Cargo volontairement frugales** : uniquement `gtk4`, `serde`, `serde_json` et `anyhow`. Les transferts réseau et extractions s'appuient sur les outils système (`curl`, `unzip`, `7z`/`unrar`/`bsdtar`) afin de maintenir un temps de compilation court et un binaire release compact (~1 Mo avec `opt-level = "z"`, `lto = "fat"`, `strip = true`).
- **Identifiant d'application Freedesktop / Wayland** : `fr.julien68.CopyLauncher`.

### Gestion des données (`AppRoot` vs Configuration globale)
Le projet distingue strictement **deux emplacements** :

1. **La racine de données (`config::AppRoot`)** — contient `games.json`, `prefixes/`, `trainers/`, `wemod/`, `logs/`, `metadata/` (ainsi que `bin/` et `LISEZMO.txt` en édition portable). Détectée dans cet ordre de priorité :
   1. Variable d'environnement `COPY_LAUNCHER_HOME=<chemin>` ;
   2. Dossier personnalisé choisi via **📁 Données** (ou `--move-data-root`), lu depuis `~/.config/copy_launcher/config.json` ;
   3. Dossier de l'exécutable ou son parent s'il contient déjà `games.json` ou `prefixes/` (mode portable `cl_dist_<version>/`) ;
   4. `~/.copy_launcher` par défaut (avec reprise transparente de l'ancien emplacement `~/.local/share/copy_launcher` s'il contient déjà des données).
2. **Le dossier de configuration hors-racine (`$XDG_CONFIG_HOME/copy_launcher`, défaut `~/.config/copy_launcher`)** — ne se déplace **pas** avec la racine de données :
   - `config.json` : mémorise le chemin `data_root` choisi par l'utilisateur ;
   - `wemod_login/` : conserve la session de compte WeMod partagée entre tous les jeux et toutes les racines de données (installée ou portable).

### Cartographie des modules et fichiers clés

| Fichier / Dossier | Rôle et responsabilités |
| :--- | :--- |
| `src/main.rs` | Point d'entrée, routeur des commandes CLI (`--help`, `--check-deps`, `--install-deps`, `--scan`, `--sync-check`, `--find-trainer`, `--data-root`, `--move-data-root`, `--check-update`, lancement direct `<jeu.exe>`), et verrou d'instance unique GUI (`File::try_lock`). |
| `src/config.rs` | Modèles persistés (`AppRoot`, `Game`, `GameList`), calcul sans collision des clés de jeu (`game_key`, `resolve_game_key`), renommage groupé (`rename_game_data`), déplacement inter-systèmes de fichiers (`EXDEV`), purge et écriture atomique JSON. |
| `src/deps.rs` | Lecture de `/etc/os-release`, détection du gestionnaire de paquets réel (`pacman`, `apt`, `dnf`, `zypper`, `apk`, `eopkg`), vérification des paquets installés et installation privilégiée (`pkexec` / `sudo`). |
| `src/library.rs` | Scan des jeux Windows `.exe` installés dans Steam (`appmanifest_*.acf`), Heroic et Faugus, heuristique `best_exe`, et détection informative des dépôts Steam Linux natifs (`scan_steam_linux_native`). |
| `src/prefix.rs` | Découverte multi-racines de Steam (`steam_roots`, `steam_libraries`) et Proton (`find_proton`, `list_proton`, `looks_like_proton`), propagation de l'environnement X11/Wayland, détection `.NET 2.0` (`*mscoree=b`), lancement isolé en groupe de processus, suivi via `/proc` et journaux `logs/<jeu>.log`. |
| `src/sync.rs` | Résolution du préfixe Steam (`compatdata/<appid>/pfx`), détection automatique des sauvegardes, extraction depuis l'API MediaWiki de **PCGamingWiki**, adaptation `steamuser` ↔ utilisateur Wine, et synchronisation `sync_pull` / `sync_push`. |
| `src/trainer.rs` | Recherche multi-variantes sur FLiNG, contournement propre des redirections/cookies par utilisateur, filtrage des faux positifs (challenges HTML, installateurs WeMod), extraction multi-formats (`.zip`, `.7z`, `.rar`) et exécution dans le préfixe du jeu. |
| `src/wemod/` | Sous-modules compacts (~60–350 lignes max chacun, taillés pour les modèles IA locaux à petite fenêtre de contexte) : `mod.rs` (chemins & ré-exports), `install.rs` (installation/désinstallation en 1 passe), `download.rs` (transferts `curl` annulables, `RELEASES`, `unzip`, `DWriteCore.dll`), `session.rs` (partage rapide de `wemod_login`), `dotnet.rs` (`PrefixHealth`, `.NET 4.8`, polices, `mscoree.dll` sur la pile sans allocation tas) et `launch.rs` (orchestration WeMod + jeu et générations de surveillance). |
| `src/metadata.rs` | Logique métier pure (sans GTK, sans clé API) de récupération des métadonnées et jaquettes via **Steam Store API** (fr) et fallback **GOG Catalog API** (fr-FR), avec cache local atomique dans `<root>/metadata/<clé>.{json,jpg}`. |
| `src/update.rs` | Interrogation de l'API GitHub Releases (`papycopy/copy_launcher`), comparaison sémantique des versions (`is_newer`), sélection du bon artefact selon le mode d'installation / la distribution et logique de téléchargement / mise à jour. |
| `src/ui.rs` | Fenêtre principale GTK4, barre d'outils, liste des jeux, actions de lancement/arrêt, dialogues de recherche de jeux, de trainers FLiNG, de dépendances, de gestion du dossier de données et d'options par jeu. |
| `src/ui_grid.rs` | Vue **Grille de jaquettes** (`FlowBox`) : affiches verticales haute définition `600x900` (avec repli `header.jpg` ou monogramme dégradé), badges flottants (`● EN COURS`, Metacritic, `⚡ FLiNG`), clic jaquette vers `ℹ Infos` et barre d'actions épurée (`▶` vert, `⚡` bleu, `■` rouge, flèche `▾`). |
| `src/ui_metadata.rs` | Widgets GTK4 pour les jaquettes et métadonnées : vignette `92x43` dans la liste, affiche verticale `600x900` asynchrone, sous-titre synthétique, fenêtre détaillée « `ℹ Infos` » et récupération non bloquante avec déduplication. |
| `src/ui_update.rs` | Interface GTK4 de notification de nouvelle version, commandes copiables par distribution et flux graphique de mise à jour assistée. |
| `src/ui_wemod.rs` | Thème CSS moderne GTK4 (`CssProvider`), bannière d'installation automatique de WeMod, popup d'installation WeMod avec barre de progression temps réel (`Mo / Mo` et `%`) et section de gestion/désinstallation WeMod intégrée à « Dépendances ». |
| `build_pkg.py` | Empaqueteur **Python 3 pur** (zéro dépendance externe : construit directement les structures binaires `ar`/`deb`, `zip`/`eopkg` et `lead+header+cpio.gz`/`rpm` avec `FIXED_MTIME`) générant les paquets dans `dist/`. |
| `.github/workflows/ci.yml` | Intégration continue sur `push` (`main`/`master`) et `pull_request` : `cargo test --locked`, `cargo build --release --locked`, `python3 build_pkg.py` et validation structurelle des paquets `.deb`, `.eopkg`, `.rpm`. |
| `.github/workflows/release.yml` | Publication automatisée sur tag `v*` (ou `workflow_dispatch`) : vérifie la cohérence tag Git ↔ `Cargo.toml`, génère les **5 formats officiels** (`.eopkg`, `.deb`, `.rpm`, `-dist.tar.gz`, `-x86_64`) + `SHA256SUMS`, et crée la GitHub Release. |

---

## 2. Erreurs critiques à éviter (leçons apprises sur cette base de code)

Chaque règle ci-dessous correspond à un bug réel déjà rencontré et corrigé sur Copy Launcher. **Ne jamais réintroduire ces anti-patterns.**

### 2.1 Ne jamais bloquer le thread principal GTK4
- **Interdit** : appeler `curl`, extraire une archive, installer `.NET 4.8`, scanner des disques lents ou attendre la fin d'un processus directement dans un callback GTK (`connect_clicked`, `connect_activate`, etc.). Cela fige toute la fenêtre et déclenche l'alerte « L'application ne répond pas » sous GNOME/KDE Wayland.
- **Obligatoire** : exécuter le travail bloquant dans `std::thread::spawn`, transmettre le résultat via `std::sync::mpsc::channel`, et scruter le récepteur sur le thread UI avec `gtk4::glib::timeout_add_local` (en affichant un retour visuel comme `BusyWin` ou un bouton désactivé `⏳ …`).
- **Corollaire portails XDG (`gtk4::UriLauncher`)** : ne jamais fermer immédiatement la fenêtre parente juste après `launcher.launch(...)` — sous Wayland/XDG Desktop Portal, détruire la fenêtre parente annule la requête d'ouverture du navigateur. Toujours fermer la fenêtre **dans le callback de fin** de `launch()`.

### 2.2 Ne jamais supposer que Steam réside uniquement dans `~/.local/share/Steam`
- **Piège** : sur Debian, Ubuntu, Linux Mint et Zorin OS, le paquet `.deb` officiel installe Steam dans `~/.steam/debian-installation` (avec des liens dans `~/.steam/steam` et `~/.steam/root`). D'autres utilisateurs utilisent Flatpak (`~/.var/app/com.valvesoftware.Steam/...`), Snap (`~/snap/steam/common/...`) ou des bibliothèques sur disques externes déclarées dans `libraryfolders.vdf`.
- **Obligatoire** : toujours passer par `prefix::steam_roots()` et `prefix::steam_libraries()` (qui dédupliquent par `canonicalize()`).
- **Faux binaires `proton`** : ne jamais exécuter aveuglément le premier exécutable nommé `proton` dans le `PATH` (le profiler Python **Triton** installe un script `~/.local/bin/proton` qui plante en `ModuleNotFoundError`). Toujours valider avec `prefix::looks_like_proton()`.

### 2.3 Distinguer les jeux Steam Linux natifs (ELF) des jeux Windows sous Proton
- **Piège** : un jeu présent dans `steamapps/common/` via un `appmanifest_*.acf` peut avoir été téléchargé par Steam sous forme de **binaire Linux natif** (aucun `.exe`). Copy Launcher et les trainers FLiNG/WeMod ciblent exclusivement les exécutables Windows PE (`.exe`).
- **Bonne pratique** : conserver la séparation entre `library::scan_all()` (jeux Windows `.exe`) et `library::scan_steam_linux_native()` (affichés à titre pédagogique pour expliquer comment forcer Proton dans *Propriétés → Compatibilité* dans Steam). De plus, toujours prévenir l'utilisateur (`prefix::is_steam_game` + `!prefix::steam_client_running()`) si un jeu Steam est lancé alors que le client Steam Linux (`steam` / `steamwebhelper`, et non `steam.exe`) est fermé, car `SteamAPI_Init` peut figer le jeu avant l'écran titre.

### 2.4 Ne jamais appeler `fs::remove_dir_all` sur un fichier ordinaire ou un lien symbolique
- **Piège** : sous Linux, `std::fs::remove_dir_all(path)` renvoie une erreur `ENOTDIR` si `path` est un fichier régulier ou un lien symbolique.
- **Obligatoire** : inspecter systématiquement `std::fs::symlink_metadata(p)` (sans suivre la cible du lien !) et appeler `remove_dir_all` **uniquement** si `file_type().is_dir()`, sinon `std::fs::remove_file` (voir `remove_tree` dans `src/config.rs` et `clear_dir_entries` dans `src/trainer.rs`).
- **Cas particulier Proton + `.NET 4.8`** : Proton remplace les fake-DLL de `drive_c/windows/Microsoft.NET` par des liens symboliques vers `files/lib/wine`. Avant de lancer un installateur MSI comme `ndp48`, ces liens doivent être matérialisés en fichiers réels (`materialize_dotnet_symlinks`), faute de quoi l'extraction du cabinet MSI échoue avec le code 67 (`FDICopy failed`).

### 2.5 Ne jamais découper une chaîne UTF-8 avec un index calculé sur `.to_lowercase()`
- **Piège mortel (`panic`)** : en Unicode, certains caractères changent de longueur en octets lors du passage en minuscule (par exemple `İ` `U+0130` occupe **2 octets** en UTF-8, mais `"İ".to_lowercase()` produit `"i\u{307}"` sur **3 octets**). Chercher un motif dans `text.to_lowercase()` puis découper `&text[idx..]` décale tous les offsets et provoque un **crash immédiat** (`byte index is not a char boundary`) sur du wikitext multilingue (PCGamingWiki) ou des titres de jeux internationaux.
- **Obligatoire** : pour rechercher un marqueur ASCII de manière insensible à la casse (`%LOCALAPPDATA%`, balises HTML, etc.), comparer directement les tranches d'octets sur la chaîne originale avec `eq_ignore_ascii_case` tout en vérifiant `text.is_char_boundary(pos)` (cf. `extract_windows_paths` dans `src/sync.rs`).

### 2.6 Écritures atomiques obligatoires pour la configuration et les mises à jour
- **Interdit** : `std::fs::write("games.json", ...)` direct ou téléchargement `curl -o /chemin/binaire_actif` (troncature JSON en cas de coupure/crash, ou erreur Linux `ETXTBSY` *Text file busy* sur un exécutable en cours d'exécution).
- **Obligatoire** : écrire dans un fichier temporaire caché **dans le même dossier parent** (`.<nom>.tmp.<pid>`), appliquer les permissions éventuelles (`0o755` pour un exécutable), puis remplacer la cible de façon atomique via `std::fs::rename(&tmp, &dest)` (sous Linux, `rename` sur le même système de fichiers remplace même l'inode d'un binaire en cours d'exécution sans `ETXTBSY`). En cas d'échec, supprimer le fichier `.tmp`.

### 2.7 Aucun chemin fixe prévisible dans `/tmp`
- **Interdit** : `/tmp/copy_launcher_cookies.txt` ou `/tmp/update.deb` en dur — sur un système multi-utilisateur, un fichier appartenant à un autre UID bloque l'écriture ou ouvre une vulnérabilité par lien symbolique (`fs.protected_symlinks`).
- **Obligatoire** : privilégier `$XDG_RUNTIME_DIR` (`/run/user/<uid>`, permissions `0700` garanties par systemd/pam), ou `config::config_dir()` (`~/.config/copy_launcher/`), ou un sous-dossier temporaire unique incluant `std::process::id()`.

### 2.8 Élévation de privilèges (`pkexec` vs `sudo`) et détection des paquets système
- **Élévation GUI vs CLI** : lorsqu'une action est déclenchée depuis l'interface GTK4, aucun TTY interactif n'est attaché (`!std::io::stdin().is_terminal()`). `sudo` échoue alors immédiatement faute de pouvoir demander le mot de passe. Il faut **privilégier `pkexec`** (dialogue graphique Polkit) lorsqu'aucun terminal interactif n'est détecté, et n'essayer `sudo` hors TTY qu'avec l'option non-interactive `sudo -n`.
- **Vérification des paquets** : ne pas confondre la présence d'une commande dans `PATH` (`deps::have`) avec l'installation d'un paquet système (ex. `libgtk-4-dev`, `base-devel`, `gtk4-devel` n'exposent aucun binaire homonyme). Toujours interroger le gestionnaire de paquets (`dpkg-query -W`, `rpm -q`, `pacman -Qi/-Qg`, `apk info -e`, `eopkg list-installed`).

### 2.9 Gestion des processus enfants (zombies, groupes Proton) & cohérence Wayland
- **Zombies `<defunct>`** : tout `Command::spawn()` dont le `Child` est lâché sans `wait()` laisse un processus zombie jusqu'à la fermeture du lanceur. Toujours utiliser un helper qui appelle `child.wait()` dans un thread dédié (`spawn_and_reap` dans `src/prefix.rs`).
- **Suivi des jeux Proton & bootstrappers** : le PID retourné par `proton run` est celui d'un wrapper Python éphémère, et certains jeux (`Control.exe`) sont des bootstrappers `.NET 2.0` qui lancent ensuite `Control_DX12.exe` puis quittent. Ne jamais se fier au seul PID initial pour l'anti-double lancement, la fermeture de WeMod ou le `sync_push` des sauvegardes : toujours utiliser `prefix::game_process_running(prefix_dir, exe)` qui inspecte `/proc/<pid>/environ` (`STEAM_COMPAT_DATA_PATH` / `WINEPREFIX`) et `/proc/<pid>/maps`.
- **Icône et regroupement de fenêtres sous Wayland** : `application_id` dans `gtk4::Application` (`fr.julien68.CopyLauncher`), `StartupWMClass` dans `copy_launcher.desktop` et `<id>` dans `fr.julien68.CopyLauncher.metainfo.xml` doivent rester **strictement identiques**.

---

## 3. Bonnes pratiques d'architecture Rust & découpage modulaire

### 3.1 Règle de taille des fichiers (stop aux monolithes)
- **Taille cible** : **300 à 500 lignes** par fichier `.rs`.
- **Seuil d'alerte** : **600 lignes**. Au-delà, toute nouvelle fonctionnalité doit être extraite dans un module dédié plutôt qu'ajoutée à la fin du fichier existant.
- **État des lieux et trajectoire de découpe** :
  - `src/ui.rs` a historiquement dépassé **3 300 lignes** en accumulant tous les dialogues GTK4. L'extraction des nouvelles fonctionnalités dans `src/ui_metadata.rs` et `src/ui_update.rs` applique désormais cette règle : **aucun nouveau dialogue ne doit être ajouté dans `src/ui.rs`**.
  - Lors des prochains refactorings de l'interface, poursuivre la migration progressive de `src/ui.rs` vers une arborescence `src/ui/` claire :
    - `src/ui/mod.rs` (squelette `ApplicationWindow`, barre supérieure, état partagé `Rows`/`Running`)
    - `src/ui/widgets.rs` (`BusyWin`, helpers presse-papier, filtres `FileDialog`)
    - `src/ui/game_row.rs` (rendu d'une ligne de jeu, menu `⚙ Options`, édition `✎`)
    - `src/ui/search_dialog.rs` (scan Steam / Heroic / Faugus)
    - `src/ui/trainer_dialog.rs` (recherche manuelle d'articles FLiNG)
    - `src/ui/sync_dialog.rs` (configuration de la synchro Steam / PCGamingWiki)
    - `src/ui/data_dialog.rs` (déplacement de `AppRoot` et double confirmation de purge)
    - `src/ui/deps_dialog.rs` (diagnostic et installation des dépendances)
    - `src/ui/metadata.rs` & `src/ui/update.rs` (intégration des modules `ui_metadata` et `ui_update`)
  - Surveiller également `src/prefix.rs` (~1 130 lignes → séparable en découverte Steam/Proton, lancement/environnement et inspection `/proc`), `src/wemod.rs` (~880 lignes → séparable en installation/session et préparation `.NET`) et `src/trainer.rs` (~730 lignes).

### 3.2 Séparation stricte Logique métier / I/O vs Présentation GTK4
- **Principe fondamental** : un module métier (`config.rs`, `deps.rs`, `library.rs`, `prefix.rs`, `sync.rs`, `trainer.rs`, `wemod.rs`, `metadata.rs`, `update.rs`) **ne doit jamais importer `gtk4`**.
- **Pourquoi ?**
  1. Toute la logique métier (parsing VDF/JSON/HTML, comparaison de versions, résolution de chemins, écritures atomiques, cache de métadonnées) peut être testée unitairement via `cargo test` sur un runner CI **headless** (sans serveur Wayland ni X11).
  2. La même fonction métier sert à la fois au mode **CLI** (`main.rs`) et à l'interface **GTK4** (`ui*.rs`), sans duplication de logique.
  3. Les modules `ui*.rs` se limitent à construire les widgets, lancer les appels métier dans un thread d'arrière-plan, et afficher les résultats (`Result<T, anyhow::Error>`) à l'écran.

### 3.3 Qualité Rust, gestion d'erreurs et compatibilité des données
- **Erreurs explicites (`anyhow::Context`)** : proscrire `.unwrap()` / `.expect()` hors des tests unitaires. Enrichir chaque opération fichier/réseau/processus avec `.with_context(|| format!("... {}", path.display()))` en français clair, directement exploitable dans la barre d'état GTK ou les logs.
- **Rétrocompatibilité JSON (`games.json`, `config.json`)** : tout nouveau champ ajouté à `config::Game` ou `Settings` **doit** porter `#[serde(default, skip_serializing_if = "...")]` afin que les fichiers `games.json` existants des utilisateurs se chargent sans erreur et restent concis.
- **Tests unitaires ciblés** : accompagner chaque règle délicate (encodage d'URL, chemins Unicode, résolution de clés `Game.exe`, comparaison de versions `is_newer`, renommage de préfixes) d'un bloc `#[cfg(test)] mod tests` utilisant un dossier temporaire isolé par PID et nettoyé en fin de test.

### 3.4 Checklist de vérification avant commit ou publication de release
Avant de valider un changement ou de pousser un tag `vX.Y.Z` :

```sh
# 1. Tests unitaires (sans affichage graphique requis)
cargo test --locked

# 2. Analyse statique
cargo clippy --all-targets

# 3. Compilation optimisée release
cargo build --release --locked

# 4. Génération et vérification des paquets Linux (.deb, .eopkg, .rpm)
python3 build_pkg.py
```

Lors d'une montée de version (`X.Y.Z`) :
1. Mettre à jour `version = "X.Y.Z"` dans `Cargo.toml` puis régénérer `Cargo.lock` (`cargo build --release`) ;
2. Ajouter l'entrée `<release version="X.Y.Z" date="YYYY-MM-DD"/>` en tête de `<releases>` dans `fr.julien68.CopyLauncher.metainfo.xml` ;
3. Mettre à jour si nécessaire les exemples de version dans `README.md` ;
4. Créer et pousser le tag annoté `vX.Y.Z` : le workflow `.github/workflows/release.yml` vérifiera automatiquement la correspondance `vX.Y.Z` ↔ `Cargo.toml`, exécutera les tests, construira les **5 artefacts officiels** (`copy_launcher-X.Y.Z-1-1-x86_64.eopkg`, `copy_launcher_X.Y.Z-1_amd64.deb`, `copy_launcher-X.Y.Z-1.x86_64.rpm`, `copy_launcher-X.Y.Z-dist.tar.gz`, `copy_launcher-X.Y.Z-x86_64`) ainsi que `SHA256SUMS`, et publiera la GitHub Release.
