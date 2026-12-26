// ============================================================================
// sync.rs — synchronisation des sauvegardes entre le préfixe de copy_launcher
//   et le préfixe Steam du même jeu (pull au lancement, push à la fermeture).
//   Détection des saves en 3 niveaux :
//     1. auto  : motifs courants (UE « Saved/SaveGames », « Saved Games ») ;
//     2. wiki  : PCGamingWiki (section « Save game data location ») ;
//     3. manuel : l'utilisateur cible le dossier (sélecteur de fichier).
// ============================================================================

use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- VDF (Steam)

/// Valeur d'une clé VDF sur une ligne `"clé"  "valeur"`.
fn vdf_line_value(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let idx = line.find(&pat)? + pat.len();
    let rest = &line[idx..];
    let start = rest.find('"')? + 1;
    let rest2 = &rest[start..];
    let end = rest2.find('"')?;
    Some(rest2[..end].to_string())
}

/// Valeur d'une clé VDF dans tout le fichier (première occurrence).
fn vdf_field(txt: &str, key: &str) -> Option<String> {
    txt.lines().find_map(|l| vdf_line_value(l, key))
}

// ------------------------------------------------- résolution préfixe Steam

/// Préfixe Steam (`compatdata/<appid>/pfx`) correspondant au jeu d'un exe,
/// retrouvé via les appmanifest de la bibliothèque Steam (installdir).
/// None si l'exe n'appartient pas à une bibliothèque Steam.
pub fn resolve_steam_prefix(exe: &Path) -> Option<PathBuf> {
    // remonter jusqu'au dossier « steamapps »
    let mut steamapps: Option<PathBuf> = None;
    for anc in exe.ancestors() {
        if anc.file_name().map(|f| f == "steamapps").unwrap_or(false) {
            steamapps = Some(anc.to_path_buf());
            break;
        }
    }
    let steamapps = steamapps?;
    let rd = std::fs::read_dir(&steamapps).ok()?;
    for e in rd.flatten() {
        let fname = e.file_name().to_string_lossy().to_string();
        if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") { continue; }
        let txt = match std::fs::read_to_string(e.path()) { Ok(t) => t, Err(_) => continue };
        let installdir = match vdf_field(&txt, "installdir") { Some(s) => s, None => continue };
        let appid = match vdf_field(&txt, "appid") { Some(s) => s, None => continue };
        let gdir = steamapps.join("common").join(&installdir);
        // l'exe est-il dans le dossier d'installation de ce manifest ?
        if exe.starts_with(&gdir) {
            let pfx = steamapps.join("compatdata").join(&appid).join("pfx");
            if pfx.exists() { return Some(pfx); }
        }
    }
    None
}

/// Préfixe-effectif d'un jeu copy_launcher : compatdata/pfx (Proton) sinon
/// wine_prefix (Wine).
pub fn effective_pfx(prefix_dir: &Path) -> PathBuf {
    let p = prefix_dir.join("compatdata").join("pfx");
    if p.exists() { p } else { prefix_dir.join("wine_prefix") }
}

// ------------------------------------------------- détection auto (niveau 1)

fn push_unique(v: &mut Vec<String>, s: String) {
    if !s.is_empty() && !v.contains(&s) { v.push(s); }
}

/// Dossiers de sauvegarde détectés automatiquement dans un préfixe (chemins
/// relatifs au préfixe). Motifs à haute confiance uniquement (pas de faux
/// positifs qui synchroniseraient des dossiers bidons) :
///   - UE4/UE5 : AppData/Local/<Projet>/Saved/SaveGames
///   - Saved Games/<dossier>
pub fn detect_save_folders(pfx: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let users = pfx.join("drive_c").join("users");
    let Ok(rd) = std::fs::read_dir(&users) else { return out };
    for u in rd.flatten() {
        let udir = u.path();
        // UE4/UE5 : AppData/Local/<Projet>/Saved/SaveGames
        let local = udir.join("AppData").join("Local");
        if let Ok(rd) = std::fs::read_dir(&local) {
            for proj in rd.flatten() {
                let sg = proj.path().join("Saved").join("SaveGames");
                if sg.is_dir() {
                    if let Ok(rel) = sg.strip_prefix(pfx) {
                        push_unique(&mut out, rel.to_string_lossy().into_owned());
                    }
                }
            }
        }
        // Saved Games/<dossier>
        let saved = udir.join("Saved Games");
        if let Ok(rd) = std::fs::read_dir(&saved) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    if let Ok(rel) = e.path().strip_prefix(pfx) {
                        push_unique(&mut out, rel.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    out
}

// ------------------------------------------------- conversion chemin Windows

/// Convertit un chemin Windows (variante PCGamingWiki `%LOCALAPPDATA%\…`) en
/// chemin relatif à un préfixe Proton. None si ce n'est pas un chemin de
/// dossier convertible (registre, chemin d'installation, etc.).
pub fn convert_windows_path(s: &str) -> Option<String> {
    let s = s.trim().replace('\\', "/");
    let low = s.to_lowercase();
    let user = "drive_c/users/steamuser";
    let (plen, base): (usize, &str) = if low.starts_with("%localappdata%") {
        ("%localappdata%".len(), "AppData/Local")
    } else if low.starts_with("%appdata%") {
        ("%appdata%".len(), "AppData/Roaming")
    } else if low.starts_with("%userprofile%") {
        ("%userprofile%".len(), "")
    } else {
        return None;
    };
    let rest = s[plen..].trim_start_matches('/');
    if rest.is_empty() { return None; }
    Some(if base.is_empty() {
        format!("{}/{}", user, rest)
    } else {
        format!("{}/{}/{}", user, base, rest)
    })
}

// ------------------------------------------------- PCGamingWiki (niveau 2)

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' || b == b'~' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Extrait la section « Save game data location » d'un wikitext PCGamingWiki.
fn extract_section(wikitext: &str, needle: &str) -> String {
    let mut in_sec = false;
    let mut out = String::new();
    let needle = needle.to_lowercase();
    for line in wikitext.lines() {
        let t = line.trim();
        let eq = t.chars().take_while(|&c| c == '=').count();
        if eq >= 2 && t.ends_with("==") {
            let title = t.trim_matches('=').trim().to_lowercase();
            if eq == 2 {
                if title.contains(&needle) { in_sec = true; continue; }
                if in_sec { break; } // section suivante de niveau 2 : on s'arrête
            }
        }
        if in_sec { out.push_str(line); out.push('\n'); }
    }
    out
}

/// Tous les chemins Windows `%LOCALAPPDATA%` / `%APPDATA%` / `%USERPROFILE%`
/// présents dans un texte (best effort, jusqu'au premier espace ou `|`).
fn extract_windows_paths(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let markers = ["%LOCALAPPDATA%", "%APPDATA%", "%USERPROFILE%"];
    let low = text.to_lowercase();
    for m in markers {
        let mut start = 0;
        while start < low.len() {
            match low[start..].find(m) {
                Some(idx) => {
                    let abs = start + idx;
                    let rest = &text[abs..];
                    let end = rest
                        .find(|c: char| c.is_whitespace() || c == '|')
                        .unwrap_or(rest.len());
                    let path = rest[..end].to_string();
                    if !out.contains(&path) { out.push(path); }
                    start = abs + m.len();
                }
                None => break,
            }
        }
    }
    out
}

/// Récupère les chemins de sauvegarde d'un jeu depuis PCGamingWiki (meilleur
/// effort : liste vide si la page est absente, le réseau échoue, ou rien de
/// convertible). L'UI replie alors sur le sélecteur manuel.
pub fn fetch_wiki_save_paths(game_name: &str) -> Vec<String> {
    let title = game_name.replace(' ', "_");
    let url = format!(
        "https://pcgamingwiki.com/api.php?action=parse&page={}&prop=wikitext&format=json",
        url_encode(&title)
    );
    let stdout = match std::process::Command::new("curl")
        .args(["-sL", "--max-time", "15", "-A", "copy_launcher", &url])
        .output()
    {
        Ok(o) if o.status.success() => o.stdout,
        _ => return Vec::new(),
    };
    let txt = String::from_utf8_lossy(&stdout).into_owned();
    let v: serde_json::Value = match serde_json::from_str(&txt) { Ok(v) => v, Err(_) => return Vec::new() };
    let wikitext = match v["parse"]["wikitext"]["*"].as_str() { Some(s) => s, None => return Vec::new() };
    let section = extract_section(wikitext, "save game data location");
    let mut paths: Vec<String> = Vec::new();
    for p in extract_windows_paths(&section) {
        if let Some(rel) = convert_windows_path(&p) {
            push_unique(&mut paths, rel);
        }
    }
    paths
}

// ------------------------------------------------- copie / synchronisation

/// Copie récursive (merge : écrase les fichiers homonymes, ne supprime pas
/// les extras — plus sûr pour des sauvegardes).
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let ft = e.file_type()?;
        let target = dst.join(e.file_name());
        if ft.is_dir() {
            copy_dir_all(&e.path(), &target)?;
        } else if ft.is_file() {
            std::fs::copy(e.path(), &target)?;
        }
    }
    Ok(())
}

/// Pull : préfixe Steam → préfixe lanceur (avant lancement).
pub fn sync_pull(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = steam_pfx.join(f);
        if src.is_dir() {
            let _ = copy_dir_all(&src, &launcher_pfx.join(f));
        }
    }
}

/// Push : préfixe lanceur → préfixe Steam (après fermeture du jeu).
pub fn sync_push(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = launcher_pfx.join(f);
        if src.is_dir() {
            let _ = copy_dir_all(&src, &steam_pfx.join(f));
        }
    }
}