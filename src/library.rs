// ============================================================================
// library.rs — détection des jeux installés via d'autres launchers :
//   Steam (bibliothèques + appmanifest), Heroic Games Launcher (système et
//   flatpak), Faugus Launcher (système et flatpak).
//   Utilisé par le bouton « Rechercher un jeu » de l'interface.
// ============================================================================

use std::path::{Path, PathBuf};
use serde_json::Value;

/// Un jeu trouvé dans un launcher externe.
#[derive(Debug, Clone)]
pub struct FoundGame {
    /// « Steam », « Heroic » ou « Faugus »
    pub source: &'static str,
    pub name: String,
    pub exe: PathBuf,
}

/// Scanne les trois launchers, déduplique par chemin d'exe, trie par source.
pub fn scan_all() -> Vec<FoundGame> {
    let mut v = Vec::new();
    v.extend(scan_steam());
    v.extend(scan_heroic());
    v.extend(scan_heroic_folders());
    v.extend(scan_faugus());
    let mut seen: Vec<PathBuf> = Vec::new();
    v.retain(|g| {
        if seen.contains(&g.exe) { false } else { seen.push(g.exe.clone()); true }
    });
    let order = |s: &str| match s { "Steam" => 0, "Heroic" => 1, _ => 2 };
    v.sort_by(|a, b| {
        order(a.source).cmp(&order(b.source))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    v
}

fn home() -> Option<PathBuf> {
    std::env::var("HOME").ok().map(PathBuf::from)
}

// ------------------------------------------------------------------ Steam --

/// Valeur d'une clé VDF sur une seule ligne : `"clé"\t\t"valeur"`.
fn vdf_value(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let idx = line.find(&pat)? + pat.len();
    let rest = &line[idx..];
    let start = rest.find('"')? + 1;
    let rest2 = &rest[start..];
    let end = rest2.find('"')?;
    Some(rest2[..end].to_string())
}

/// Noms d'applications Steam qui ne sont pas des jeux.
fn is_steam_junk(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("steamworks")
        || n.starts_with("proton")
        || n.contains("steam linux runtime")
        || n.contains("steam client")
}

/// Jeu Steam installé en version Linux native (sans exécutable Windows `.exe`),
/// affiché à titre informatif dans la recherche afin d'expliquer pourquoi il
/// faut activer Proton dans Steam pour utiliser des trainers Windows.
#[derive(Debug, Clone)]
pub struct NativeLinuxSteamGame {
    pub name: String,
    pub dir: PathBuf,
}

fn scan_steam() -> Vec<FoundGame> {
    let mut out = Vec::new();
    for lib in crate::prefix::steam_libraries() {
        let steamapps = lib.join("steamapps");
        let Ok(rd) = std::fs::read_dir(&steamapps) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") { continue; }
            let Ok(txt) = std::fs::read_to_string(e.path()) else { continue };
            let name = txt.lines().filter_map(|l| vdf_value(l, "name")).next()
                .unwrap_or_default().trim().to_string();
            let installdir = txt.lines().filter_map(|l| vdf_value(l, "installdir")).next().unwrap_or_default();
            if name.is_empty() || installdir.is_empty() || is_steam_junk(&name) { continue; }
            let gdir = steamapps.join("common").join(&installdir);
            if let Some(exe) = best_exe(&gdir, &name) {
                out.push(FoundGame { source: "Steam", name, exe });
            }
        }
    }
    out
}

/// Détecte les jeux Steam présents dans `steamapps/` qui ont été téléchargés
/// sous forme de dépôt Linux natif (ELF, sans aucun `.exe` Windows).
pub fn scan_steam_linux_native() -> Vec<NativeLinuxSteamGame> {
    let mut out = Vec::new();
    let mut seen_dirs: Vec<PathBuf> = Vec::new();
    for lib in crate::prefix::steam_libraries() {
        let steamapps = lib.join("steamapps");
        let Ok(rd) = std::fs::read_dir(&steamapps) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") { continue; }
            let Ok(txt) = std::fs::read_to_string(e.path()) else { continue };
            let name = txt.lines().filter_map(|l| vdf_value(l, "name")).next()
                .unwrap_or_default().trim().to_string();
            let installdir = txt.lines().filter_map(|l| vdf_value(l, "installdir")).next().unwrap_or_default();
            if name.is_empty() || installdir.is_empty() || is_steam_junk(&name) { continue; }
            let gdir = steamapps.join("common").join(&installdir);
            if !gdir.is_dir() || best_exe(&gdir, &name).is_some() {
                continue;
            }
            // Vérifie que le dossier contient bien des fichiers installés (pas un dossier vide)
            let has_files = std::fs::read_dir(&gdir)
                .map(|mut d| d.next().is_some())
                .unwrap_or(false);
            if has_files && !seen_dirs.contains(&gdir) {
                seen_dirs.push(gdir.clone());
                out.push(NativeLinuxSteamGame { name, dir: gdir });
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

// ------------------------------------------------------------------ Heroic --

fn scan_heroic() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let Some(h) = home() else { return out };
    let roots = [
        h.join(".config/heroic"),
        h.join(".var/app/com.heroicgameslauncher.hfg/config/heroic"),
    ];
    for root in roots {
        if !root.is_dir() { continue; }
        for sub in ["legendaryConfig", "gog_store", "sideload_apps"] {
            let dir = root.join(sub);
            if !dir.is_dir() { continue; }
            let mut files = Vec::new();
            json_files(&dir, 4, &mut files);
            for f in files {
                let Ok(txt) = std::fs::read_to_string(&f) else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&txt) else { continue };
                out.extend(heroic_games_from_json(&v, &f));
            }
        }
    }
    out
}

/// Collecte les fichiers *.json sous un dossier (récursif, profondeur bornée).
fn json_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth == 0 { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            json_files(&p, depth - 1, out);
        } else if p.extension().map(|x| x == "json").unwrap_or(false) {
            out.push(p);
        }
    }
}

/// Un fichier JSON Heroic peut décrire UN jeu ou une LISTE de jeux
/// (ex. gog_store/installed.json = {"installed": [...]}).
fn heroic_games_from_json(v: &Value, file: &Path) -> Vec<FoundGame> {
    let mut out = Vec::new();
    match v {
        Value::Array(items) => {
            for it in items {
                if let Some(fg) = heroic_game_from_json(it, file) { out.push(fg); }
            }
        }
        Value::Object(m) => {
            if let Some(items) = m.get("installed").and_then(|x| x.as_array()) {
                for it in items {
                    if let Some(fg) = heroic_game_from_json(it, file) { out.push(fg); }
                }
            } else if let Some(fg) = heroic_game_from_json(v, file) {
                out.push(fg);
            }
        }
        _ => {}
    }
    out
}

/// Le schéma des JSON Heroic variant selon les versions : on collecte les
/// paires (clé, valeur texte), on prend un nom connu et un chemin existant.
fn heroic_game_from_json(v: &Value, file: &Path) -> Option<FoundGame> {
    let mut name: Option<String> = None;
    let mut paths: Vec<String> = Vec::new();
    collect_strings(v, &mut |k, s| {
        let kl = k.to_lowercase();
        if name.is_none()
            && (kl == "appname" || kl == "title" || kl == "name" || kl == "game_name" || kl == "displayname")
        {
            if !s.trim().is_empty() { name = Some(s.trim().to_string()); }
        }
        if s.starts_with('/') { paths.push(s.to_string()); }
    });
    let name = name.or_else(|| {
        file.file_stem().map(|f| f.to_string_lossy().into_owned())
    })?;
    for p in &paths {
        let pb = Path::new(p);
        if pb.is_dir() {
            if let Some(exe) = best_exe(pb, &name) {
                return Some(FoundGame { source: "Heroic", name, exe });
            }
        } else if pb.is_file()
            && pb.extension().map(|x| x.to_string_lossy().eq_ignore_ascii_case("exe")).unwrap_or(false)
        {
            return Some(FoundGame { source: "Heroic", name, exe: pb.to_path_buf() });
        }
    }
    None
}

fn collect_strings(v: &Value, f: &mut dyn FnMut(&str, &str)) {
    match v {
        Value::Object(m) => {
            for (k, val) in m {
                match val {
                    Value::String(s) => f(k, s),
                    other => collect_strings(other, f),
                }
            }
        }
        Value::Array(a) => { for x in a { collect_strings(x, f); } }
        _ => {}
    }
}

/// Jeux Heroic installés sur le disque mais absents de l'index legendary
/// (`install_info` vide) : le dossier d'installation par défaut de Heroic,
/// ~/Games/Heroic (partagé entre version système et flatpak).
fn scan_heroic_folders() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let Some(home) = std::env::var("HOME").map(PathBuf::from).ok() else { return out };
    let root = home.join("Games").join("Heroic");
    let Ok(rd) = std::fs::read_dir(&root) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() { continue; }
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // « Prefixes » (préfixes wine), téléchargements et dossiers cachés
        // ne sont pas des jeux
        let n = name.to_lowercase();
        if n == "prefixes" || n == "downloads" || n == "shortcuts" || n.starts_with('.') {
            continue;
        }
        if let Some(exe) = best_exe(&p, &name) {
            out.push(FoundGame { source: "Heroic", name, exe });
        }
    }
    out
}

// ------------------------------------------------------------------ Faugus --

fn scan_faugus() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let Some(h) = home() else { return out };
    let files = [
        // installation système
        h.join(".config/faugus-launcher/games.json"),
        h.join(".local/share/faugus-launcher/games.json"),
        // flatpak (io.github.Faugus.faugus-launcher)
        h.join(".var/app/io.github.Faugus.faugus-launcher/data/faugus-launcher/games.json"),
        h.join(".var/app/io.github.Faugus.faugus-launcher/config/faugus-launcher/games.json"),
    ];
    for f in files {
        let Ok(txt) = std::fs::read_to_string(&f) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&txt) else { continue };
        let items: Vec<Value> = match &v {
            Value::Array(a) => a.clone(),
            Value::Object(m) => m.get("games").and_then(|g| g.as_array()).cloned().unwrap_or_default(),
            _ => continue,
        };
        for it in items {
            let title = it.get("title").and_then(|t| t.as_str()).unwrap_or("").trim();
            let path = it.get("path").and_then(|p| p.as_str()).unwrap_or("");
            let hidden = it.get("hidden").and_then(|x| x.as_bool()).unwrap_or(false);
            if title.is_empty() || path.is_empty() || hidden { continue; }
            let pb = Path::new(path);
            let exe = if pb.is_dir() {
                best_exe(pb, title)
            } else if pb.is_file() {
                Some(pb.to_path_buf())
            } else {
                None
            };
            if let Some(exe) = exe {
                out.push(FoundGame { source: "Faugus", name: title.to_string(), exe });
            }
        }
    }
    out
}

// ------------------------------------------------------------------- commun --

/// Noms d'exécutables qui ne sont pas le jeu lui-même.
fn is_junk_exe(p: &Path) -> bool {
    let n = p.file_name()
        .map(|f| f.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    ["unins", "vcredist", "dxsetup", "crash", "redist", "dotnet", "windowsdesktop", "workshop"]
        .iter().any(|x| n.contains(x))
}

fn is_exe_file(p: &Path) -> bool {
    p.is_file()
        && p.extension()
            .map(|x| x.to_string_lossy().eq_ignore_ascii_case("exe"))
            .unwrap_or(false)
}

/// Collecte les .exe sous un dossier jusqu'à la profondeur donnée
/// (0 = dossier lui-même). Les exés profonds (bin/x64/…) sont trouvés ainsi ;
/// le tri garde la préférence pour les exés de premier niveau.
fn collect_exes_depth(dir: &Path, depth: u32, max: u32, out: &mut Vec<(bool, u64, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < max {
                collect_exes_depth(&p, depth + 1, max, out);
            }
        } else if is_exe_file(&p) && !is_junk_exe(&p) {
            out.push((depth == 0, size_of(&p), p));
        }
    }
}

fn size_of(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// Normalise un nom pour comparaison : minuscules, sans caractères non
/// alphanumériques (« Cyberpunk 2077 » → « cyberpunk2077 »).
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Meilleur .exe d'un dossier de jeu (profondeur 2 maximum) :
/// 1. un exe dont le nom correspond au jeu (ex. Cyberpunk 2077 →
///    bin/x64/Cyberpunk2077.exe plutôt que REDprelauncher.exe),
/// 2. sinon le plus gros : le vrai binaire, pas le stub de lancement.
fn best_exe(dir: &Path, game: &str) -> Option<PathBuf> {
    let gnorm = norm(game);
    let mut candidates: Vec<(bool, u64, PathBuf)> = Vec::new(); // (top-level, taille, chemin)
    collect_exes_depth(dir, 0, 3, &mut candidates);
    if candidates.is_empty() { return None; }
    // correspondance nom du jeu ↔ nom de l'exe (limite de 4 caractères sur
    // l'exe pour éviter les faux positifs « Mode » ↔ « X-Mode »)
    let mut matched: Vec<(bool, u64, PathBuf)> = candidates.iter()
        .filter(|(_, _, p)| {
            let stem = norm(&p.file_stem().unwrap_or_default().to_string_lossy());
            stem.len() >= 3 && (stem == gnorm || gnorm.contains(&stem) || stem.contains(&gnorm))
        })
        .cloned()
        .collect();
    if !matched.is_empty() {
        // top-level d'abord, puis le plus gros
        matched.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        return Some(matched.remove(0).2);
    }
    // sinon le plus gros (top-level d'abord)
    let mut all = candidates;
    all.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    all.into_iter().next().map(|(_, _, p)| p)
}
