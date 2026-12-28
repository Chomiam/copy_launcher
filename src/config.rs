// ============================================================================
// config.rs — chemin du programme, persistance des jeux (JSON)
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Version du lanceur — alignée sur Cargo.toml automatiquement.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Dossier de données par défaut : dossier caché du dossier personnel.
pub const DEFAULT_DIR_NAME: &str = ".copy_launcher";

/// Racine du programme : où vivent les préfixes, trainers, wemod et games.json.
#[derive(Debug, Clone)]
pub struct AppRoot(pub PathBuf);

impl AppRoot {
    pub fn prefixes(&self) -> PathBuf { self.0.join("prefixes") }
    pub fn games_file(&self) -> PathBuf { self.0.join("games.json") }
    /// Dossier des journaux de lancement des jeux.
    pub fn logs_dir(&self) -> PathBuf { self.0.join("logs") }
    /// Fichier de log d'un jeu (même référence que son préfixe : la clé de
    /// l'exe, ex. logs/<key>.log).
    pub fn game_log(&self, exe: &Path) -> PathBuf {
        let name = self.resolve_game_key(exe);
        self.logs_dir().join(format!("{}.log", name))
    }
    /// préfixe d'un jeu donné (sous-dossier nommé d'après l'exe, désambiguïsé
    /// avec le dossier parent si le nom du binaire est générique comme Game.exe)
    pub fn game_prefix(&self, exe: &Path) -> PathBuf {
        let name = self.resolve_game_key(exe);
        self.prefixes().join(name)
    }
    /// Clé effective d'un jeu dans cette racine de données : conserve l'ancien
    /// dossier `<stem>` s'il existe déjà sur le disque (rétrocompatibilité),
    /// sinon utilise `game_key(exe)` qui évite les collisions sur `Game.exe`…
    pub fn resolve_game_key(&self, exe: &Path) -> String {
        let legacy = slug(&exe.file_stem().unwrap_or_default().to_string_lossy());
        if !legacy.is_empty()
            && (self.prefixes().join(&legacy).exists()
                || self.0.join("trainers").join(&legacy).exists())
        {
            let candidate = game_key(exe);
            if candidate != legacy && !self.prefixes().join(&candidate).exists() {
                return legacy;
            }
        }
        game_key(exe)
    }
    /// Renomme les dossiers dérivés de l'ancien exe (préfixe, trainers, log)
    /// vers ceux du nouveau exe : changer d'exécutable pour un même jeu
    /// (Control.exe → Control_DX11.exe) ne doit pas orpheliner les
    /// sauvegardes et les trainers. Les cibles déjà existantes ne sont pas
    /// écrasées (les deux dossiers sont alors conservés). Retourne le détail
    /// des renommages effectués (vide si rien à faire).
    pub fn rename_game_data(&self, old_exe: &Path, new_exe: &Path) -> Vec<String> {
        let mut done = Vec::new();
        let old_name = self.resolve_game_key(old_exe);
        let new_name = game_key(new_exe);
        if old_name.is_empty() || old_name == new_name {
            return done;
        }
        let moves = [
            (
                self.prefixes().join(&old_name),
                self.prefixes().join(&new_name),
                "préfixe",
            ),
            (
                self.0.join("trainers").join(&old_name),
                self.0.join("trainers").join(&new_name),
                "trainers",
            ),
            (
                self.logs_dir().join(format!("{old_name}.log")),
                self.logs_dir().join(format!("{new_name}.log")),
                "log",
            ),
            (
                self.0.join("metadata").join(format!("{old_name}.json")),
                self.0.join("metadata").join(format!("{new_name}.json")),
                "métadonnées",
            ),
            (
                self.0.join("metadata").join(format!("{old_name}.jpg")),
                self.0.join("metadata").join(format!("{new_name}.jpg")),
                "jaquette",
            ),
            (
                self.0.join("metadata").join(format!("{old_name}_poster.jpg")),
                self.0.join("metadata").join(format!("{new_name}_poster.jpg")),
                "affiche",
            ),
        ];
        for (src, dst, label) in moves {
            if !src.exists() || dst.exists() {
                continue; // source absente ou cible déjà prise : on ne touche à rien
            }
            match move_entry(&src, &dst) {
                Ok(()) => done.push(format!("{label} {old_name} → {new_name}")),
                Err(e) => done.push(format!("{label} {old_name} → {new_name} : échec ({e})")),
            }
        }
        done
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        std::fs::create_dir_all(self.0.join("prefixes"))
            .context("création du dossier prefixes/")?;
        std::fs::create_dir_all(self.0.join("trainers"))
            .context("création du dossier trainers/")?;
        Ok(())
    }
}

/// Slug lisible pour un nom de jeu (sans accents/symboles spéciaux, sans espaces)
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    // normalisation tirets multiples
    while out.contains("--") { out = out.replace("--", "-"); }
    out.trim_matches('-').to_string()
}

/// Vrai si le nom du binaire est générique et risquerait d'entrer en collision
/// entre plusieurs jeux différents (Unreal/Unity/launchers génériques).
fn is_generic_exe_stem(stem: &str) -> bool {
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "game"
            | "launcher"
            | "start"
            | "play"
            | "client"
            | "main"
            | "app"
            | "shipping"
            | "win64-shipping"
            | "boot"
            | "run"
    )
}

/// Clé de dossier (préfixe, trainers, log) dérivée du chemin de l'exécutable :
/// garde le nom court `<stem>` pour les binaires spécifiques (`Control.exe` →
/// `Control`), mais préfixe avec le dossier du jeu lorsque le binaire porte un
/// nom générique (`.../CyberGame/Binaries/Win64/Game.exe` → `CyberGame-Game`).
pub fn game_key(exe: &Path) -> String {
    let stem = slug(&exe.file_stem().unwrap_or_default().to_string_lossy());
    if stem.is_empty() || !is_generic_exe_stem(&stem) {
        return stem;
    }
    const GENERIC_DIRS: [&str; 10] = [
        "bin", "binaries", "win64", "win32", "x64", "x86", "x86_64", "release", "game", "common",
    ];
    for anc in exe.ancestors().skip(1) {
        let Some(name) = anc.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            break;
        };
        let s = slug(&name);
        if s.is_empty() {
            continue;
        }
        if GENERIC_DIRS.iter().any(|g| s.eq_ignore_ascii_case(g)) {
            continue;
        }
        return format!("{}-{}", s, stem);
    }
    stem
}

/// Écriture atomique d'un fichier texte via un fichier temporaire voisin + rename
/// (évite toute troncature/corruption JSON en cas de crash ou coupure).
fn atomic_write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("création de {}", parent.display()))?;
    }
    let fname = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data".to_string());
    let tmp = path.with_file_name(format!(".{}.tmp.{}", fname, std::process::id()));
    std::fs::write(&tmp, content)
        .with_context(|| format!("écriture temporaire de {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| {
        let _ = std::fs::remove_file(&tmp);
        format!("remplacement atomique de {}", path.display())
    })
}

// ----------------------------------------------------------------------------
// Préférences : dossier de données choisi par l'utilisateur (fenêtre « Données »)
// ----------------------------------------------------------------------------
// Stocké HORS de la racine de données, sinon il se déplacerait avec elle :
//   $XDG_CONFIG_HOME/copy_launcher/config.json (défaut ~/.config/copy_launcher)
/// Mode d'affichage de la bibliothèque de jeux (Grille de jaquettes ou Liste détaillée).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    Grid,
    List,
}

/// Densité / taille des jaquettes en mode Grille (respecte toujours le ratio 2:3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GridScale {
    Compact,
    #[default]
    Normal,
    Large,
}

impl GridScale {
    /// Largeur exacte de la carte en pixels (la hauteur d'affiche vaut `w * 3 / 2`).
    pub fn poster_width(self) -> i32 {
        match self {
            GridScale::Compact => 144,
            GridScale::Normal => 176,
            GridScale::Large => 214,
        }
    }

    pub fn poster_height(self) -> i32 {
        (self.poster_width() * 3) / 2
    }
}

/// Ordre de tri de la bibliothèque dans l'interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Added,
    Alpha,
    RunningFirst,
    Metacritic,
}

impl SortOrder {
    pub fn to_index(self) -> u32 {
        match self {
            SortOrder::Added => 0,
            SortOrder::Alpha => 1,
            SortOrder::RunningFirst => 2,
            SortOrder::Metacritic => 3,
        }
    }

    pub fn from_index(idx: u32) -> Self {
        match idx {
            1 => SortOrder::Alpha,
            2 => SortOrder::RunningFirst,
            3 => SortOrder::Metacritic,
            _ => SortOrder::Added,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_root: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view_mode: Option<ViewMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grid_scale: Option<GridScale>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sort_order: Option<SortOrder>,
}

/// Lit le mode d'affichage sauvegardé par l'utilisateur (par défaut : Grille).
pub fn load_view_mode() -> ViewMode {
    load_settings().view_mode.unwrap_or_default()
}

/// Enregistre le mode d'affichage choisi (Grille ou Liste).
pub fn save_view_mode(mode: ViewMode) {
    let mut s = load_settings();
    s.view_mode = Some(mode);
    let _ = save_settings(&s);
}

pub fn load_grid_scale() -> GridScale {
    load_settings().grid_scale.unwrap_or_default()
}

pub fn save_grid_scale(scale: GridScale) {
    let mut s = load_settings();
    s.grid_scale = Some(scale);
    let _ = save_settings(&s);
}

pub fn load_sort_order() -> SortOrder {
    load_settings().sort_order.unwrap_or_default()
}

pub fn save_sort_order(order: SortOrder) {
    let mut s = load_settings();
    s.sort_order = Some(order);
    let _ = save_settings(&s);
}

/// Dossier de configuration de Copy Launcher, hors racine de données :
/// $XDG_CONFIG_HOME/copy_launcher (défaut ~/.config/copy_launcher).
/// Contient config.json (préférences) et wemod_login/ (session WeMod
/// partagée par toutes les racines de données).
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("copy_launcher"))
}

fn settings_path() -> Option<PathBuf> {
    Some(config_dir()?.join("config.json"))
}

/// Chemin du fichier de préférences (affiché par `--data-root`).
pub fn settings_file() -> Option<PathBuf> { settings_path() }

fn load_settings() -> Settings {
    let Some(p) = settings_path() else { return Settings::default() };
    let Ok(raw) = std::fs::read_to_string(&p) else { return Settings::default() };
    serde_json::from_str::<Settings>(&raw).unwrap_or_default()
}

fn save_settings(s: &Settings) -> Result<()> {
    let p = settings_path().context("fichier de préférences introuvable (HOME non défini ?)")?;
    let raw = serde_json::to_string_pretty(s).context("sérialisation des préférences")?;
    atomic_write(&p, &raw)
}

/// Oublie le dossier choisi : au prochain lancement, détection auto
/// (~/.copy_launcher ou dossier portable). Conserve les autres préférences UI.
pub fn clear_preference() -> Result<()> {
    let mut s = load_settings();
    s.data_root = None;
    if s.view_mode.is_none() && s.grid_scale.is_none() && s.sort_order.is_none() {
        if let Some(p) = settings_path()
            && p.exists()
        {
            std::fs::remove_file(&p)
                .with_context(|| format!("suppression de {}", p.display()))?;
        }
        Ok(())
    } else {
        save_settings(&s)
    }
}

impl AppRoot {
    /// Détection, par ordre de priorité :
    /// 1. variable COPY_LAUNCHER_HOME ;
    /// 2. dossier choisi dans l'interface (« 📁 Données »), persisté dans
    ///    ~/.config/copy_launcher/config.json ;
    /// 3. dossier de l'exe ou son parent s'ils contiennent games.json/prefixes
    ///    (distribution portable copy_launcher-dist/ avec bin/ à côté) ;
    /// 4. ~/.copy_launcher (dossier caché du dossier personnel) — ou l'ancien
    ///    emplacement ~/.local/share/copy_launcher s'il contient déjà des données.
    pub fn detect() -> Result<AppRoot> {
        if let Some(dir) = std::env::var("COPY_LAUNCHER_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
        {
            return Ok(AppRoot(dir));
        }
        if let Some(dir) = load_settings().data_root {
            return Ok(AppRoot(dir));
        }
        // à partir de l'emplacement de l'exe : dossier de l'exe ET son parent
        // (le dossier distribué copy_launcher-dist/ contient games.json et
        // prefixes/ à côté du sous-dossier bin/ où vit le binaire).
        if let Ok(exe) = std::env::current_exe() {
            if let Some(pdir) = exe.parent() {
                for cand in [pdir.to_path_buf(), pdir.parent().map(|p| p.to_path_buf()).unwrap_or_default()] {
                    if !cand.as_os_str().is_empty()
                        && (cand.join("games.json").exists() || cand.join("prefixes").exists())
                    {
                        return Ok(AppRoot(cand));
                    }
                }
            }
        }
        // fallback : dossier caché du dossier personnel (~/.copy_launcher)
        let home = std::env::var("HOME").context("HOME non défini")?;
        let default_dir = PathBuf::from(&home).join(DEFAULT_DIR_NAME);
        if !default_dir.exists() {
            // reprise de l'ancien emplacement par défaut s'il contient des données
            let legacy = PathBuf::from(&home).join(".local/share/copy_launcher");
            let has_data = legacy.join("games.json").is_file()
                || std::fs::read_dir(legacy.join("prefixes"))
                    .map(|mut d| d.next().is_some())
                    .unwrap_or(false);
            if has_data {
                return Ok(AppRoot(legacy));
            }
        }
        Ok(AppRoot(default_dir))
    }

    /// Purge toutes les données du lanceur dans ce dossier : liste des jeux
    /// (games.json), préfixes Proton/Wine (prefixes/), trainers (trainers/),
    /// WeMod (wemod/) et journaux de lancement (logs/). Le programme (bin/) et
    /// les fichiers annexes (LISEZMO.txt…) sont conservés. Retourne les noms
    /// des entrées supprimées.
    pub fn purge_data(&self) -> Result<Vec<String>> {
        const DATA_ENTRIES: [&str; 6] = [
            "games.json",
            "prefixes",
            "trainers",
            "wemod",
            "logs",
            "metadata",
        ];
        let exe = std::env::current_exe()
            .ok()
            .and_then(|e| e.canonicalize().ok());
        let mut removed = Vec::new();
        for name in DATA_ENTRIES {
            let p = self.0.join(name);
            if p.symlink_metadata().is_err() {
                continue;
            }
            if let Some(exe) = &exe {
                if exe.starts_with(&p) {
                    anyhow::bail!(
                        "refus de supprimer {} : le programme s'y trouve",
                        p.display()
                    );
                }
            }
            remove_tree(&p).with_context(|| format!("suppression de {}", p.display()))?;
            removed.push(name.to_string());
        }
        self.ensure_dirs()?;
        Ok(removed)
    }

    /// Change le dossier de données : enregistre le choix (persistant, effet au
    /// prochain lancement) et, si `move_data`, déplace tout le contenu de
    /// l'ancien dossier (games.json, prefixes/, trainers/, wemod/, bin/,
    /// LISEZMO.txt…) vers le nouveau. Retourne les noms des éléments déplacés.
    pub fn relocate(&self, new_root: &Path, move_data: bool) -> Result<Vec<String>> {
        let old = &self.0;
        let new_abs = if new_root.is_absolute() {
            new_root.to_path_buf()
        } else {
            std::env::current_dir()?.join(new_root)
        };
        // comparaison sur les chemins canoniques quand ils existent
        let old_c = old.canonicalize().unwrap_or_else(|_| old.clone());
        let new_c = new_abs.canonicalize().unwrap_or_else(|_| new_abs.clone());
        if old_c == new_c {
            anyhow::bail!("C'est déjà le dossier de données actuel.");
        }
        if new_c.starts_with(&old_c) || old_c.starts_with(&new_c) {
            anyhow::bail!("Le nouveau dossier doit être en dehors du dossier de données actuel.");
        }
        let mut moved = Vec::new();
        if move_data && old.exists() {
            let entries: Vec<_> = std::fs::read_dir(old)
                .context("lecture du dossier de données")?
                .collect::<std::io::Result<Vec<_>>>()?;
            // conflits vérifiés avant de déplacer quoi que ce soit
            for e in &entries {
                let dst = new_abs.join(e.file_name());
                if dst.symlink_metadata().is_ok() {
                    anyhow::bail!(
                        "« {} » existe déjà dans {} — choisis un dossier vide.",
                        e.file_name().to_string_lossy(),
                        new_abs.display()
                    );
                }
            }
            std::fs::create_dir_all(&new_abs)
                .with_context(|| format!("création de {}", new_abs.display()))?;
            for e in entries {
                let src = e.path();
                let dst = new_abs.join(e.file_name());
                move_entry(&src, &dst)
                    .with_context(|| format!("déplacement de {}", src.display()))?;
                moved.push(e.file_name().to_string_lossy().into_owned());
            }
        } else {
            std::fs::create_dir_all(&new_abs)
                .with_context(|| format!("création de {}", new_abs.display()))?;
        }
        let nr = AppRoot(new_abs);
        nr.ensure_dirs()?;
        let mut s = load_settings();
        s.data_root = Some(nr.0.clone());
        save_settings(&s)?;
        Ok(moved)
    }
}

/// Déplace un fichier/dossier : rename direct si même système de fichiers,
/// sinon copie récursive (liens symboliques recréés tels quels) puis
/// suppression de la source.
fn move_entry(src: &Path, dst: &Path) -> Result<()> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) /* EXDEV (Linux) */ => {
            copy_tree(src, dst)?;
            remove_tree(src)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// Copie récursive en préservant les liens symboliques (les préfixes Wine en
/// contiennent : dosdevices, liens WeMod login…).
fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    let md = std::fs::symlink_metadata(src)?;
    let ft = md.file_type();
    if ft.is_symlink() {
        let target = std::fs::read_link(src)?;
        std::os::unix::fs::symlink(&target, dst)
            .with_context(|| format!("recréation du lien {}", dst.display()))?;
    } else if ft.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        }
    } else {
        std::fs::copy(src, dst).with_context(|| format!("copie de {}", src.display()))?;
    }
    Ok(())
}

fn remove_tree(p: &Path) -> Result<()> {
    let ft = std::fs::symlink_metadata(p)?.file_type();
    if ft.is_dir() {
        std::fs::remove_dir_all(p)?;
    } else {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

// ============================================================================
// Jeux persistés
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Game {
    pub name: String,
    pub exe: PathBuf,
    /// Proton forcé pour ce jeu (chemin complet) ; None = détection auto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proton: Option<String>,
    /// Synchronise les sauvegardes avec le préfixe Steam du jeu (pull au
    /// lancement, push à la fermeture). Désactivé par défaut.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sync_steam: bool,
    /// Dossiers de sauvegarde synchronisés (chemins relatifs au préfixe, ex.
    /// « drive_c/users/steamuser/AppData/Local/Greylock/Saved/SaveGames »).
    /// Vide = détection automatique au lancement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub save_paths: Vec<String>,
    /// Options de lancement : arguments ajoutés à la ligne de commande du jeu
    /// au lancement (ex. « -windowed -nosplash »). Vide = aucun argument.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub launch_options: String,
}

fn is_false(b: &bool) -> bool { !b }

impl Game {
    /// Jeu avec un nom d'affichage explicite (ex. nom trouvé dans
    /// Steam/Heroic/Faugus) plutôt que le nom du binaire.
    pub fn with_name(name: impl Into<String>, exe: impl AsRef<Path>) -> Self {
        Game { name: name.into(), exe: exe.as_ref().to_path_buf(), proton: None, sync_steam: false, save_paths: Vec::new(), launch_options: String::new() }
    }

    pub fn new(exe: impl AsRef<Path>) -> Self {
        let exe = exe.as_ref().to_path_buf();
        let name = exe.file_stem().unwrap_or_default().to_string_lossy().to_string();
        Game { name, exe, proton: None, sync_steam: false, save_paths: Vec::new(), launch_options: String::new() }
    }

    /// Arguments de lancement (champ « options de lancement »), découpés en
    /// arguments distincts : les espaces séparent les arguments, les
    /// guillemets doubles ou simples protègent les valeurs contenant des
    /// espaces (« -name "Mon Jeu" » → ["-name", "Mon Jeu"]).
    pub fn launch_args(&self) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut started = false;
        let mut quote: Option<char> = None;
        for ch in self.launch_options.chars() {
            match quote {
                Some(q) => {
                    if ch == q { quote = None; } else { cur.push(ch); }
                }
                None => {
                    if ch == '"' || ch == '\'' {
                        quote = Some(ch);
                        started = true;
                    } else if ch.is_whitespace() {
                        if started {
                            args.push(std::mem::take(&mut cur));
                            started = false;
                        }
                    } else {
                        cur.push(ch);
                        started = true;
                    }
                }
            }
        }
        if started || !cur.is_empty() {
            args.push(cur);
        }
        args
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameList {
    #[serde(default)] // tolère un fichier vide `{}` ou sans la clé « games »
    pub games: Vec<Game>,
}

impl GameList {
    /// charge games.json (silence si absent) et dédoublonne
    pub fn load(root: &AppRoot) -> Result<GameList> {
        let f = root.games_file();
        if !f.exists() {
            return Ok(GameList::default());
        }
        let raw = std::fs::read_to_string(&f).context("lecture de games.json")?;
        let parsed = serde_json::from_str::<GameList>(&raw)
            .context("parsing de games.json (JSON invalide ?)")?;
        Ok(parsed)
    }

    pub fn save(&self, root: &AppRoot) -> Result<()> {
        let raw = serde_json::to_string_pretty(self).context("sérialisation games.json")?;
        atomic_write(&root.games_file(), &raw).context("écriture de games.json")
    }

    /// ajoute un jeu s'il n'existe pas déjà (compare chemin exe)
    pub fn ensure_game(&mut self, exe: &Path) -> Result<usize> {
        if let Some(pos) = self.games.iter().position(|g| g.exe == *exe) {
            return Ok(pos);
        }
        let game = Game::new(exe);
        self.games.push(game);
        Ok(self.games.len() - 1)
    }

    pub fn remove(&mut self, idx: usize) -> Option<Game> {
        if idx < self.games.len() { Some(self.games.remove(idx)) } else { None }
    }

    /// chemin canonique (résout les chemins absolus relatives)
    #[allow(dead_code)]
    fn same_path(a: &Path, b: &Path) -> bool {
        a.canonicalize().ok().is_some_and(|c| c == b.canonicalize().unwrap_or(b.to_path_buf()))
    }

    /// petit helper de compat : upsert persiste via la racine fournie
    pub fn upsert(&mut self, exe: &Path, root: &AppRoot) -> Result<()> {
        self.ensure_game(exe)?;
        self.save(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> AppRoot {
        let dir = std::env::temp_dir().join(format!(
            "cl_rename_test_{}_{:?}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        AppRoot(dir)
    }

    /// Changer d'exe (Control.exe → Control_DX11.exe) renomme préfixe,
    /// trainers et log en conservant leur contenu.
    #[test]
    fn rename_game_data_moves_prefix_trainers_log() {
        let root = temp_root("move");
        std::fs::create_dir_all(root.prefixes().join("Control")).unwrap();
        std::fs::create_dir_all(root.0.join("trainers").join("Control")).unwrap();
        std::fs::create_dir_all(root.logs_dir()).unwrap();
        std::fs::write(
            root.prefixes().join("Control").join("marker.txt"),
            b"save",
        )
        .unwrap();
        std::fs::write(root.0.join("trainers").join("Control").join("t.exe"), b"t").unwrap();
        std::fs::write(root.logs_dir().join("Control.log"), b"log").unwrap();
        let done = root.rename_game_data(
            Path::new("/games/Control.exe"),
            Path::new("/games/Control_DX11.exe"),
        );
        assert_eq!(done.len(), 3, "{:?}", done);
        assert!(root
            .prefixes()
            .join("Control_DX11")
            .join("marker.txt")
            .is_file());
        assert!(root.0.join("trainers").join("Control_DX11").join("t.exe").is_file());
        assert!(root.logs_dir().join("Control_DX11.log").is_file());
        assert!(!root.prefixes().join("Control").exists());
        assert!(!root.0.join("trainers").join("Control").exists());
        std::fs::remove_dir_all(&root.0).ok();
    }

    /// Cible déjà existante : les deux dossiers sont conservés, rien n'écrasé.
    #[test]
    fn rename_game_data_keeps_existing_target() {
        let root = temp_root("keep");
        std::fs::create_dir_all(root.prefixes().join("Control")).unwrap();
        std::fs::create_dir_all(root.prefixes().join("Control_DX11")).unwrap();
        std::fs::write(root.prefixes().join("Control").join("a.txt"), b"a").unwrap();
        std::fs::write(root.prefixes().join("Control_DX11").join("b.txt"), b"b").unwrap();
        let done = root.rename_game_data(
            Path::new("/g/Control.exe"),
            Path::new("/g/Control_DX11.exe"),
        );
        assert!(done.is_empty(), "{:?}", done);
        assert!(root.prefixes().join("Control").join("a.txt").is_file());
        assert!(root.prefixes().join("Control_DX11").join("b.txt").is_file());
        std::fs::remove_dir_all(&root.0).ok();
    }

    /// Même slug (ou exe vide) : aucun renommage.
    #[test]
    fn rename_game_data_same_slug_noop() {
        let root = temp_root("noop");
        std::fs::create_dir_all(root.prefixes().join("Control")).unwrap();
        let done = root.rename_game_data(
            Path::new("/g/Control.exe"),
            Path::new("/other/Control.exe"),
        );
        assert!(done.is_empty(), "{:?}", done);
        assert!(root.prefixes().join("Control").is_dir());
        std::fs::remove_dir_all(&root.0).ok();
    }

    /// Deux jeux distincts ayant un exécutable générique (Game.exe) obtiennent
    /// des clés de préfixe distinctes basées sur le dossier du jeu.
    #[test]
    fn generic_exe_names_do_not_collide() {
        let k1 = game_key(Path::new("/games/AlphaQuest/Binaries/Win64/Game.exe"));
        let k2 = game_key(Path::new("/games/BetaRunner/bin/Game.exe"));
        assert_eq!(k1, "AlphaQuest-Game");
        assert_eq!(k2, "BetaRunner-Game");
        assert_ne!(k1, k2);
        // Un nom d'exe spécifique reste court et inchangé
        assert_eq!(game_key(Path::new("/games/Control/Control_DX12.exe")), "Control_DX12");
    }
}
