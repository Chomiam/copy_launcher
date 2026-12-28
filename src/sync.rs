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
/// Utilise une comparaison ASCII directe pour éviter tout décalage d'index UTF-8.
pub fn convert_windows_path(s: &str) -> Option<String> {
    let s = s.trim().replace('\\', "/");
    let user = "drive_c/users/steamuser";
    const PREFIXES: [(&str, &str); 3] = [
        ("%localappdata%", "AppData/Local"),
        ("%appdata%", "AppData/Roaming"),
        ("%userprofile%", ""),
    ];
    let (plen, base) = PREFIXES.iter().find_map(|&(pfx, mapped)| {
        s.get(..pfx.len())
            .filter(|head| head.eq_ignore_ascii_case(pfx))
            .map(|_| (pfx.len(), mapped))
    })?;
    let rest = s[plen..].trim_start_matches('/');
    if rest.is_empty() {
        return None;
    }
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
/// Recherche ASCII insensible à la casse directement sur les octets de `text`
/// pour ne jamais paniquer si `to_lowercase()` changeait la longueur UTF-8.
fn extract_windows_paths(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let markers = ["%localappdata%", "%appdata%", "%userprofile%"];
    let bytes = text.as_bytes();
    for m in markers {
        let mlen = m.len();
        if bytes.len() < mlen {
            continue;
        }
        let mut pos = 0;
        while pos + mlen <= bytes.len() {
            if bytes[pos..pos + mlen].eq_ignore_ascii_case(m.as_bytes())
                && text.is_char_boundary(pos)
            {
                let rest = &text[pos..];
                let end = rest
                    .find(|c: char| c.is_whitespace() || c == '|' || c == '<' || c == '{' || c == '}')
                    .unwrap_or(rest.len());
                let path = rest[..end].trim_end_matches(['\'', '"', ',', ';']).to_string();
                if !path.is_empty() && !out.contains(&path) {
                    out.push(path);
                }
                pos += mlen;
            } else {
                pos += 1;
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

/// Vrai pour un pseudo-dossier système créé par `wineboot` dans `drive_c/users/`
/// qui ne correspond pas au profil réel du joueur (`Default` trie avant `axel`
/// en ASCII : `D` < `a` !).
fn is_wine_system_profile(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "public" | "default" | "default user" | "all users" | "root"
    )
}

/// Résout un chemin relatif de sauvegarde (`drive_c/users/<user>/...`) dans un
/// préfixe donné : si le préfixe est un préfixe Wine pur (où l'utilisateur est
/// `$USER` et non `steamuser`), remplace automatiquement l'utilisateur absent
/// par le dossier utilisateur réel du préfixe (en privilégiant `$USER`/`$LOGNAME`
/// et en excluant `Public`, `Default`, `Default User`, `All Users`, `root`).
fn resolve_save_path_in_pfx(pfx: &Path, rel: &str) -> PathBuf {
    let direct = pfx.join(rel);
    if direct.exists() {
        return direct;
    }
    if let Some(after_users) = rel.strip_prefix("drive_c/users/")
        && let Some((_orig_user, tail)) = after_users.split_once('/')
    {
        let users_dir = pfx.join("drive_c/users");
        if let Ok(rd) = std::fs::read_dir(&users_dir) {
            let mut real_users: Vec<(String, PathBuf)> = rd
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    // Ignorer les liens symboliques vers Public/Default et les non-dossiers
                    let md = std::fs::symlink_metadata(&p).ok()?;
                    if !md.file_type().is_dir() {
                        return None;
                    }
                    let name = p.file_name()?.to_string_lossy().into_owned();
                    if is_wine_system_profile(&name) {
                        return None;
                    }
                    Some((name, p))
                })
                .collect();

            let host_user = std::env::var("USER")
                .or_else(|_| std::env::var("LOGNAME"))
                .ok()
                .filter(|u| !u.trim().is_empty());

            real_users.sort_by(|(a, _), (b, _)| {
                let rank = |name: &str| -> u8 {
                    if host_user
                        .as_deref()
                        .is_some_and(|hu| name.eq_ignore_ascii_case(hu))
                    {
                        0
                    } else if name.eq_ignore_ascii_case("steamuser") {
                        1
                    } else {
                        2
                    }
                };
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()))
            });

            if let Some((_, u)) = real_users.into_iter().next() {
                return u.join(tail);
            }
        }
    }
    direct
}

/// Pull : préfixe Steam → préfixe lanceur (avant lancement).
pub fn sync_pull(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = resolve_save_path_in_pfx(steam_pfx, f);
        if src.is_dir() {
            let dst = resolve_save_path_in_pfx(launcher_pfx, f);
            let _ = copy_dir_all(&src, &dst);
        }
    }
}

/// Push : préfixe lanceur → préfixe Steam (après fermeture du jeu).
pub fn sync_push(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = resolve_save_path_in_pfx(launcher_pfx, f);
        if src.is_dir() {
            let dst = resolve_save_path_in_pfx(steam_pfx, f);
            let _ = copy_dir_all(&src, &dst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_windows_paths_handles_unicode_expansion_without_panic() {
        // 'İ' (U+0130, 2 octets) devient "i\u{307}" (3 octets) avec .to_lowercase()
        let wiki = "İstanbul İİİ note | %LOCALAPPDATA%\\Remedy\\Control\\Saves | fin";
        let paths = extract_windows_paths(wiki);
        assert_eq!(paths, vec!["%LOCALAPPDATA%\\Remedy\\Control\\Saves"]);
        assert_eq!(
            convert_windows_path(&paths[0]).as_deref(),
            Some("drive_c/users/steamuser/AppData/Local/Remedy/Control/Saves")
        );
    }

    #[test]
    fn resolve_save_path_maps_steamuser_to_wine_user() {
        let pfx = std::env::temp_dir().join(format!("cl_sync_pfx_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pfx);
        // `Default` et `All Users` sont créés par wineboot et trient avant `zoe`/`axel` en ASCII ('D' < 'a')
        for sys in ["Public", "Default", "Default User", "All Users", "root"] {
            std::fs::create_dir_all(pfx.join("drive_c/users").join(sys)).unwrap();
        }
        std::fs::create_dir_all(pfx.join("drive_c/users/zoe/AppData/Local")).unwrap();

        let mapped = resolve_save_path_in_pfx(
            &pfx,
            "drive_c/users/steamuser/AppData/Local/MyGame/Saved",
        );
        assert_eq!(
            mapped,
            pfx.join("drive_c/users/zoe/AppData/Local/MyGame/Saved")
        );
        let _ = std::fs::remove_dir_all(&pfx);
    }
}
