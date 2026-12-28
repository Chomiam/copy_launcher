// ============================================================================
// prefix.rs — création du préfixe par jeu + lancement Proton/Wine
//   Layout : prefixes/<jeu>/  (wineprefix + wine32/win64 si besoin)
//   Lancement : proton run <exe>  ou  WINEPREFIX=... wine <exe>
// ============================================================================

use std::path::{Path, PathBuf};
use std::process::Command;
use anyhow::{Context, Result};
#[cfg(unix)]
use std::os::unix::process::CommandExt;


/// Traduit un chemin potentiellement enregistré depuis un conteneur Flatpak ou
/// une distribution atomique/immuable (`ostree` : Bazzite, Silverblue, Kinoite,
/// Bluefin, Aurora, SteamOS, MicroOS) vers un chemin réellement accessible sur l'hôte :
/// - `/run/host/<chemin>` → `/<chemin>` (montage hôte vu depuis un sandbox Flatpak) ;
/// - `/var/home/<user>/...` ↔ `/home/<user>/...` (équivalence ostree) ;
/// Conserve le chemin logique tel quel dès qu'il existe déjà.
pub fn resolve_host_path(raw: &Path) -> PathBuf {
    if raw.exists() {
        return raw.to_path_buf();
    }
    if let Ok(rel) = raw.strip_prefix("/run/host") {
        let host_p = Path::new("/").join(rel);
        if host_p.exists() {
            return host_p;
        }
        if let Ok(vh) = host_p.strip_prefix("/var/home") {
            let alt = Path::new("/home").join(vh);
            if alt.exists() {
                return alt;
            }
        }
    }
    if let Ok(rel) = raw.strip_prefix("/var/home") {
        let alt = Path::new("/home").join(rel);
        if alt.exists() {
            return alt;
        }
    } else if let Ok(rel) = raw.strip_prefix("/home") {
        let alt = Path::new("/var/home").join(rel);
        if alt.exists() {
            return alt;
        }
    }
    raw.to_path_buf()
}

/// Dossiers personnels logiques de l'utilisateur courant : `$HOME` en priorité
/// (préserve l'écriture familière `/home/<user>` ou `/var/home/<user>`), suivi
/// de sa variante atomique `/var/home/<user>` ou `/home/<user>` si distincte.
pub fn user_homes() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            homes.push(p);
        }
    };
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let h = PathBuf::from(&home);
        push(h.clone());
        if let Ok(rel) = h.strip_prefix("/home") {
            push(Path::new("/var/home").join(rel));
        } else if let Ok(rel) = h.strip_prefix("/var/home") {
            push(Path::new("/home").join(rel));
        }
    }
    if let Ok(user) = std::env::var("USER").or_else(|_| std::env::var("LOGNAME"))
        && !user.trim().is_empty()
    {
        push(PathBuf::from("/home").join(&user));
        push(PathBuf::from("/var/home").join(&user));
    }
    homes
}

/// Points de montage de disques secondaires / cartes SD utilisés sur les
/// distributions classiques ET atomiques/immuables :
/// - `/var/mnt/*` (montages déclaratifs Fedora Atomic / Silverblue / Bazzite)
/// - `/run/media/<user>/*`, `/run/media/system/*`, `/run/media/mmcblk*` (SteamOS / Bazzite / udisks2)
/// - `/mnt/*`, `/media/<user>/*` (Debian / Ubuntu / Arch / Solus)
pub fn mounted_game_volumes() -> Vec<PathBuf> {
    let mut vols: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push_vol = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            vols.push(p);
        }
    };

    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty());

    let mut roots: Vec<PathBuf> = vec![
        PathBuf::from("/var/mnt"),
        PathBuf::from("/mnt"),
        PathBuf::from("/run/media/system"),
    ];
    if let Some(ref u) = user {
        roots.push(PathBuf::from("/run/media").join(u));
        roots.push(PathBuf::from("/media").join(u));
    }
    roots.push(PathBuf::from("/run/media"));
    roots.push(PathBuf::from("/media"));

    for r in roots {
        let Ok(rd) = std::fs::read_dir(&r) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            // Si on parcourt `/run/media` ou `/media` et que `p` est un dossier d'utilisateur
            // (ex. `/run/media/deck`), descendre aussi d'un cran vers les volumes montés.
            if (r == Path::new("/run/media") || r == Path::new("/media"))
                && !p.join("steamapps").is_dir()
                && !p.join("SteamLibrary").is_dir()
                && !p.join("Games").is_dir()
                && let Ok(sub) = std::fs::read_dir(&p)
            {
                for se in sub.flatten() {
                    push_vol(se.path());
                }
            }
            push_vol(p);
        }
    }
    vols
}

/// Racines d'installation Steam possibles sur Linux :
/// - standard (`~/.local/share/Steam`, `~/.steam/steam`, `~/.steam/root`),
/// - Debian/Ubuntu/Mint/Zorin (`~/.steam/debian-installation`),
/// - Flatpak (`~/.var/app/com.valvesoftware.Steam/data/Steam`, `.local/share/Steam`, `.steam/steam`),
/// - Snap (`~/snap/steam/common/.local/share/Steam`),
/// - distros atomiques (`/var/home/<user>/...`).
/// Dédupliquées par chemin canonique tout en conservant le chemin logique d'origine.
pub fn steam_roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            out.push(p);
        }
    };
    for h in user_homes() {
        for rel in [
            ".local/share/Steam",
            ".steam/steam",
            ".steam/debian-installation",
            ".steam/root",
            ".var/app/com.valvesoftware.Steam/data/Steam",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
            ".var/app/com.valvesoftware.Steam/.steam/steam",
            "snap/steam/common/.local/share/Steam",
            "snap/steam/common/.steam/steam",
        ] {
            push(h.join(rel));
        }
    }
    out
}

/// Toutes les bibliothèques Steam (dossiers contenant `steamapps/`), découvertes
/// depuis toutes les racines Steam, leurs fichiers `libraryfolders.vdf` (avec
/// traduction des chemins Flatpak/atomiques `/run/host/...` et `/var/home/...`),
/// ainsi que les volumes secondaires montés (`/var/mnt`, `/run/media`, `/mnt`).
/// Conserve les chemins logiques sans écraser `~/.steam/steam` par sa cible canonique.
pub fn steam_libraries() -> Vec<PathBuf> {
    let mut libs: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push_lib = |raw: PathBuf| {
        let p = resolve_host_path(&raw);
        if !p.join("steamapps").is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            libs.push(p);
        }
    };

    let roots = steam_roots();
    for root in &roots {
        push_lib(root.clone());
        for vdf_rel in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
            if let Ok(txt) = std::fs::read_to_string(root.join(vdf_rel)) {
                for line in txt.lines() {
                    if let Some(p) = extract_vdf_path(line) {
                        push_lib(PathBuf::from(p));
                    }
                }
            }
        }
    }

    // Disques secondaires / cartes microSD SteamOS & Bazzite (`/var/mnt/*`, `/run/media/*`…)
    for vol in mounted_game_volumes() {
        push_lib(vol.clone());
        push_lib(vol.join("SteamLibrary"));
        push_lib(vol.join("Steam"));
    }
    libs
}

fn extract_vdf_path(line: &str) -> Option<String> {
    let pat = "\"path\"";
    let idx = line.find(pat)? + pat.len();
    let rest = &line[idx..];
    let start = rest.find('"')? + 1;
    let rest2 = &rest[start..];
    let end = rest2.find('"')?;
    Some(rest2[..end].replace("\\\\", "\\"))
}

/// Chemin d'installation Steam à donner à Proton
/// (STEAM_COMPAT_CLIENT_INSTALL_PATH). Si Steam n'est pas installé, on donne
/// un dossier temporaire vide — proton a besoin de la variable pour fonctionner.
pub fn steam_install_path() -> PathBuf {
    if let Some(root) = steam_roots().into_iter().next() {
        return root;
    }
    let sys = PathBuf::from("/usr/share/steam");
    if sys.join("steamapps").is_dir() || sys.exists() {
        return sys;
    }
    if let Ok(home) = std::env::var("HOME") {
        let fp = PathBuf::from(&home).join(".var/lib/flatpak/exports");
        if fp.exists() {
            return fp;
        }
    }
    PathBuf::from("/tmp")
}

/// True si le fichier ressemble à un vrai lanceur Proton/Wine — et non à un
/// homonyme installé par pip (ex. le CLI « proton » du profiler Triton dans
/// ~/.local/bin, qui n'a rien à voir avec le Proton de Valve et meurt en
/// « ModuleNotFoundError: No module named 'triton' »).
fn looks_like_proton(p: &Path) -> bool {
    let meta = match p.metadata() { Ok(m) => m, Err(_) => return false };
    if !meta.is_file() { return false; }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 { return false; }
    }
    use std::io::Read;
    let mut buf = vec![0u8; 65536];
    let mut f = match std::fs::File::open(p) { Ok(f) => f, Err(_) => return false };
    let n = match f.read(&mut buf) { Ok(n) => n, Err(_) => return false };
    if buf.starts_with(b"\x7fELF") { return true; } // binaire compilé
    let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
    head.contains("steam_compat_data_path") || head.contains("wine")
}

/// Dossiers `compatibilitytools.d` possibles sur le système :
/// - variable officielle `STEAM_EXTRA_COMPAT_TOOLS_PATHS` (SteamOS / Bazzite / NixOS),
/// - toutes les racines Steam utilisateur (y compris Flatpak `data/Steam/compatibilitytools.d`),
/// - dossiers système des distros atomiques et gaming (`/usr/share/steam/compatibilitytools.d`,
///   `/usr/local/share/steam/compatibilitytools.d`, `/run/current-system/sw/share/steam/compatibilitytools.d`).
fn compat_tools_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            dirs.push(p);
        }
    };

    if let Ok(extra_env) = std::env::var("STEAM_EXTRA_COMPAT_TOOLS_PATHS") {
        for part in extra_env.split(':').filter(|s| !s.trim().is_empty()) {
            push(resolve_host_path(Path::new(part)));
        }
    }
    for root in steam_roots() {
        push(root.join("compatibilitytools.d"));
    }
    for h in user_homes() {
        push(h.join(".local/share/Steam/compatibilitytools.d"));
        push(h.join(".var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d"));
    }
    for sys in [
        "/usr/share/steam/compatibilitytools.d",
        "/usr/local/share/steam/compatibilitytools.d",
        "/run/current-system/sw/share/steam/compatibilitytools.d",
    ] {
        push(PathBuf::from(sys));
    }
    dirs
}

/// Retrouve le binaire Proton qui a déjà initialisé `prefix_dir` (ligne 2 de
/// `compatdata/config_info`, écrite par Proton : `<proton_dir>/files/share/fonts`
/// ou `<proton_dir>/dist/share/fonts`). Permet au mode « Proton : auto » de
/// conserver le même fork Proton sur un préfixe existant sans le corrompre.
fn proton_from_existing_prefix(prefix_dir: &Path) -> Option<PathBuf> {
    let info = std::fs::read_to_string(prefix_dir.join("compatdata/config_info")).ok()?;
    let fonts_line = info.lines().nth(1)?.trim();
    if fonts_line.is_empty() {
        return None;
    }
    let fonts_path = Path::new(fonts_line);
    // Remonte de `<proton_dir>/{files,dist}/share/fonts` vers `<proton_dir>/proton`
    for anc in fonts_path.ancestors().skip(1).take(4) {
        let cand = anc.join("proton");
        if looks_like_proton(&cand) {
            return Some(cand);
        }
    }
    None
}

/// Tous les dossiers `Proton*/proton` présents dans `<steamlib>/steamapps/common/`.
/// Triés pour privilégier Proton Experimental, puis les versions numérotées récentes.
fn steam_common_protons() -> Vec<PathBuf> {
    let mut found: Vec<(i32, String, PathBuf)> = Vec::new();
    for lib in steam_libraries() {
        let common = lib.join("steamapps/common");
        let Ok(rd) = std::fs::read_dir(&common) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let low = name.to_lowercase();
            if !low.starts_with("proton") {
                continue;
            }
            let p = e.path().join("proton");
            if looks_like_proton(&p) {
                let prio = if low.contains("experimental") {
                    0
                } else if low.contains("hotfix") {
                    1
                } else {
                    2
                };
                found.push((prio, low, p));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut out = Vec::new();
    for (_, _, p) in found {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Trouve le binaire `proton` (tools Steam puis PATH puis bibliothèques Steam).
/// Préserve strictement la priorité historique sur `Proton-CachyOS` (`slr` → `latest`/`new`
/// → datés en ordre croissant), puis `GE-Proton` / `UMU-Proton` avant `steamapps/common`.
pub fn find_proton() -> Option<PathBuf> {
    let mut cachyos_candidates: Vec<(u8, String, PathBuf)> = Vec::new();
    let mut other_ct_candidates: Vec<(u8, String, PathBuf)> = Vec::new();

    for ctdir in compat_tools_dirs() {
        if let Ok(tools) = std::fs::read_dir(&ctdir) {
            for t in tools.flatten() {
                let orig = t.file_name().to_string_lossy().to_string();
                let lower = orig.to_lowercase();
                let p = ctdir.join(&orig).join("proton");
                if !looks_like_proton(&p) {
                    continue;
                }
                if lower.contains("cachyos") {
                    let rank = if lower.contains("slr") {
                        0
                    } else if lower.contains("latest") || lower.contains("new") {
                        1
                    } else {
                        2
                    };
                    cachyos_candidates.push((rank, lower, p));
                } else {
                    let rank = if lower.contains("ge-proton")
                        || lower.contains("proton-ge")
                        || lower.contains("umu")
                    {
                        0
                    } else {
                        1
                    };
                    other_ct_candidates.push((rank, lower, p));
                }
            }
        }
    }
    // Comportement 100 % identique à l'historique pour Proton-CachyOS
    cachyos_candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if let Some((_, _, p)) = cachyos_candidates.into_iter().next() {
        return Some(p);
    }
    // Sinon GE-Proton / UMU / autres tools custom (plus récent d'abord)
    other_ct_candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    if let Some((_, _, p)) = other_ct_candidates.into_iter().next() {
        return Some(p);
    }
    // 1) dans le PATH — chaque entrée est validée : un `proton` qui n'est pas
    // un vrai lanceur Proton/Wine (homonyme pip/triton, script tiers…) doit
    // être ignoré au lieu de casser le lancement.
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            if dir.is_empty() { continue; }
            let p = Path::new(dir).join("proton");
            if looks_like_proton(&p) {
                return Some(p);
            }
        }
    }
    // 2) chemins système + toutes les installations Proton dans steamapps/common
    //    (couvre ~/.steam/debian-installation, ~/.local/share/Steam, Flatpak, Snap, disques externes)
    let usr_proton = PathBuf::from("/usr/bin/proton");
    if looks_like_proton(&usr_proton) {
        return Some(usr_proton);
    }
    if let Some(p) = steam_common_protons().into_iter().next() {
        return Some(p);
    }

    // 3) Proton via flatpak
    let flatpak = [
        PathBuf::from("/usr/bin/flatpak"),
    ];
    for f in &flatpak {
        if f.exists() {
            if Command::new(f)
                .arg("run")
                .arg("--command=proton")
                .arg("com.valvesoftware.Steam")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                return Some(PathBuf::from("/usr/bin/flatpak"));
            }
        }
    }
    None
}

/// Identifiant d'application Flatpak fournissant Wine, s'il y en a un installé.
fn find_wine_flatpak_app() -> Option<&'static str> {
    const FLATPAKS: [&str; 2] = ["org.winehq.Wine", "com.github.Matias_winehq"];
    if !Path::new("/usr/bin/flatpak").exists() {
        return None;
    }
    let out = Command::new("/usr/bin/flatpak")
        .args(["list", "--app", "--columns=application"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let apps = String::from_utf8_lossy(&out.stdout).to_lowercase();
    for app in FLATPAKS {
        let needle = app.to_lowercase();
        if apps.lines().any(|l| l.trim() == needle) || apps.contains(&needle) {
            return Some(app);
        }
    }
    None
}

/// Trouve wine : binaire natif (PATH ou /usr/bin/wine) OU via flatpak.
/// Sur Bazzite/SteamOS wine n'existe souvent que dans org.winehq.Wine ; le bin
/// retourné est alors /usr/bin/flatpak, et `run_prefixed` lui passe les args
/// `run <app_id> <exe>` (même logique que Proton flatpak).
pub fn find_wine() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            if dir.is_empty() {
                continue;
            }
            let cand = Path::new(dir).join("wine");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let usr_wine = PathBuf::from("/usr/bin/wine");
    if usr_wine.is_file() {
        return Some(usr_wine);
    }
    // flatpak : Bazzite/SteamOS peuvent n'avoir wine que via org.winehq.Wine
    if find_wine_flatpak_app().is_some() {
        return Some(PathBuf::from("/usr/bin/flatpak"));
    }
    None
}

/// Contexte Steam d'un exécutable : `(appid, Option<install_dir>, Option<steamapps_dir>)`.
/// Résolu depuis `steam_appid.txt` adjacent ou depuis `appmanifest_*.acf` dans `steamapps/`.
fn steam_game_context(exe: &Path) -> Option<(String, Option<PathBuf>, Option<PathBuf>)> {
    let manifest_ctx = || -> Option<(String, PathBuf, PathBuf)> {
        let steamapps = exe
            .ancestors()
            .find(|a| a.file_name().is_some_and(|f| f == "steamapps"))?
            .to_path_buf();
        let rd = std::fs::read_dir(&steamapps).ok()?;
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().into_owned();
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                continue;
            }
            let Ok(txt) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let Some(installdir) = vdf_kv(&txt, "installdir") else {
                continue;
            };
            let Some(appid) = vdf_kv(&txt, "appid") else {
                continue;
            };
            let gdir = steamapps.join("common").join(&installdir);
            if !appid.is_empty() && exe.starts_with(&gdir) {
                return Some((appid, gdir, steamapps));
            }
        }
        None
    };

    if let Some((appid, gdir, steamapps)) = manifest_ctx() {
        return Some((appid, Some(gdir), Some(steamapps)));
    }
    for anc in exe.ancestors().skip(1).take(3) {
        if let Ok(txt) = std::fs::read_to_string(anc.join("steam_appid.txt")) {
            let id = txt.trim();
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                return Some((id.to_string(), Some(anc.to_path_buf()), None));
            }
        }
    }
    None
}

fn vdf_kv(txt: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    txt.lines().find_map(|line| {
        let rest = &line[line.find(&pat)? + pat.len()..];
        let rest2 = &rest[rest.find('"')? + 1..];
        Some(rest2[..rest2.find('"')?].to_string())
    })
}

/// Jeu Steam ? Fichier `steam_appid.txt` à côté de l'exe, ou chemin sous
/// `steamapps/` (bibliothèque Steam).
pub fn is_steam_game(exe: &Path) -> bool {
    steam_game_context(exe).is_some() || exe.to_string_lossy().contains("/steamapps/")
}

/// AppID du jeu (`appmanifest_*.acf` de la bibliothèque Steam ou `steam_appid.txt`).
pub fn steam_appid(exe: &Path) -> Option<String> {
    steam_game_context(exe).map(|(id, _, _)| id)
}

/// Démarre le client Steam Linux en arrière-plan (`steam -silent`) s'il est installé.
pub fn start_steam_background() -> bool {
    Command::new("steam")
        .arg("-silent")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|mut child| {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        })
        .unwrap_or(false)
}

/// Le client Steam (natif Linux) est-il lancé ? Processus `steam` ou
/// `steamwebhelper` dans /proc. Le `steam.exe` de Proton (wine) ne compte pas :
/// son `comm` est « steam.exe », pas « steam ». Un jeu Steam lancé sans le
/// client peut se figer avant le menu principal (l'init SteamAPI attend le
/// client — vérifié sur Control).
pub fn steam_client_running() -> bool {
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in rd.flatten() {
        let pid = entry.file_name();
        let pid = pid.to_string_lossy();
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{}/comm", pid)) {
            let comm = comm.trim();
            if comm == "steam" || comm == "steamwebhelper" {
                return true;
            }
        }
    }
    false
}

/// Crée le préfixe d'un jeu (wine ou proton) sous root/prefixes/<jeu>/
pub fn create_prefix(prefix_dir: &Path, _exe: &Path) -> Result<()> {
    std::fs::create_dir_all(prefix_dir)?;

    // avec Proton : on prépare le dossier compatdata du style Steam
    if let Some(_proton) = find_proton() {
        let compat = prefix_dir.join("compatdata");
        if !compat.join("pfx").exists() {
            std::fs::create_dir_all(&compat)?;
            // proton setup le tout seul via `proton` (wrapper)
        }
    } else {
        // sans Proton : wineprefix classique
        let wine_prefix = prefix_dir.join("wine_prefix");
        if !wine_prefix.exists() {
            std::fs::create_dir_all(&wine_prefix)?;
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------
// Journaux de lancement (logs/<slug>.log) : un fichier par jeu, alimenté en
// ajoutant stdout/stderr du lanceur Proton/Wine/Wine + un en-tête décrivant
// l'environnement (version du lanceur, distribution + version, Proton utilisé).
// ----------------------------------------------------------------------------

/// Fichier de log d'un préfixe : `<racine>/prefixes/<slug>` → `<racine>/logs/<slug>.log`.
pub fn log_path_for_prefix(prefix_dir: &Path) -> Option<PathBuf> {
    let root = prefix_dir.parent()?.parent()?;
    let name = prefix_dir.file_name()?;
    Some(root.join("logs").join(format!("{}.log", name.to_string_lossy())))
}

/// Ajoute `text` à la fin du log du préfixe (crée le dossier logs/ au besoin).
pub fn append_log(prefix_dir: &Path, text: &str) {
    let Some(log) = log_path_for_prefix(prefix_dir) else { return };
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
        use std::io::Write;
        let _ = f.write_all(text.as_bytes());
        let _ = f.flush();
    }
}

/// Redirige stdout + stderr de `cmd` en ajout au log du préfixe. Retourne false
/// si le fichier n'a pas pu être ouvert (le processus tourne alors sans log).
pub fn redirect_to_log(cmd: &mut Command, prefix_dir: &Path) -> bool {
    let Some(log) = log_path_for_prefix(prefix_dir) else { return false };
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) else {
        return false;
    };
    let Ok(f2) = f.try_clone() else { return false };
    cmd.stdout(std::process::Stdio::from(f));
    cmd.stderr(std::process::Stdio::from(f2));
    true
}

/// Description de la distribution et de sa version, lue dans /etc/os-release.
pub fn distro_info() -> String {
    let raw = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let get = |key: &str| -> Option<String> {
        raw.lines().find_map(|l| {
            l.strip_prefix(&format!("{}=", key))
                .map(|v| v.trim().trim_matches('"').to_string())
        })
    };
    let pretty = get("PRETTY_NAME");
    let id = get("ID");
    let ver = get("VERSION_ID").or_else(|| get("VERSION"));
    let mut parts: Vec<String> = Vec::new();
    if let Some(p) = pretty {
        parts.push(p);
    } else if let Some(i) = &id {
        parts.push(i.clone());
    }
    if let Some(v) = ver {
        if !parts.iter().any(|p| p.contains(&v)) {
            parts.push(format!("version {}", v));
        }
    }
    if let Some(i) = id {
        if !parts.iter().any(|p| p.to_lowercase().contains(&i.to_lowercase())) {
            parts.push(format!("id {}", i));
        }
    }
    if let Ok(k) = std::fs::read_to_string("/proc/sys/kernel/osrelease") {
        let k = k.trim();
        if !k.is_empty() {
            parts.push(format!("noyau {}", k));
        }
    }
    if parts.is_empty() {
        "distribution inconnue".to_string()
    } else {
        parts.join(" — ")
    }
}

/// Version d'un Proton (fichier `version` du dossier du tool, sinon nom du dossier).
fn proton_version(proton: &Path) -> String {
    if proton.to_str() == Some("/usr/bin/flatpak") {
        return "Proton via flatpak (com.valvesoftware.Steam)".to_string();
    }
    if let Some(dir) = proton.parent() {
        if let Ok(txt) = std::fs::read_to_string(dir.join("version")) {
            if let Some(line) = txt.lines().map(str::trim).find(|l| !l.is_empty()) {
                return line.to_string();
            }
        }
        if let Some(name) = dir.file_name() {
            return name.to_string_lossy().into_owned();
        }
    }
    proton.display().to_string()
}

/// En-tête écrit dans le log à chaque lancement : date, version du lanceur,
/// distribution et version du système, moteur (Proton/Wine) et chemins.
pub fn log_header(exe: &Path, prefix_dir: &Path, proton: Option<&Path>, wine: Option<&Path>, args: &[String]) -> String {
    let now = Command::new("date")
        .arg("+%Y-%m-%d %H:%M:%S %Z")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let mut s = String::new();
    s.push_str("\n============================================================\n");
    s.push_str(&format!("Lancement       : {}\n", now));
    s.push_str(&format!("Copy Launcher   : version {}\n", crate::config::VERSION));
    s.push_str(&format!("Distribution    : {}\n", distro_info()));
    s.push_str(&format!("Jeu             : {}\n", exe.display()));
    s.push_str(&format!("Préfixe         : {}\n", prefix_dir.display()));
    if let Some(p) = proton {
        s.push_str(&format!("Proton          : {} ({})\n", proton_version(p), p.display()));
    } else if let Some(w) = wine {
        s.push_str(&format!("Wine            : {} ({})\n", w.display(), "aucun Proton trouvé"));
    } else {
        s.push_str("Moteur          : aucun Proton ni Wine trouvé\n");
    }
    if !args.is_empty() {
        s.push_str(&format!("Options lancement: {}\n", args.join(" ")));
    }
    s.push_str("============================================================\n");
    s
}

/// Lance un jeu avec son préfixe dédié (Proton prioritaire, sinon Wine).
/// Retourne le pid du processus enfant.
pub fn launch(root: &crate::config::AppRoot, game: &crate::config::Game) -> Result<u32> {
    let prefix_dir = root.game_prefix(&game.exe);
    // Refuse un second lancement du même jeu (processus déjà présent dans son préfixe).
    if game_process_running(&prefix_dir, &game.exe) {
        anyhow::bail!(
            "« {} » est déjà lancé — ferme-le (ou bouton « Arrêter ») avant de le relancer.",
            game.name
        );
    }
    create_prefix(&prefix_dir, &game.exe)?;

    // --- Synchro des sauvegardes (option « Sync Steam », par jeu) ---
    // Pull Steam → lanceur avant de lancer ; push lanceur → Steam à la
    // fermeture (fil de veille qui attend la sortie du processus).
    let launcher_pfx = crate::sync::effective_pfx(&prefix_dir);
    let mut push_ctx: Option<(PathBuf, Vec<String>)> = None;
    if game.sync_steam {
        if let Some(steam_pfx) = crate::sync::resolve_steam_prefix(&game.exe) {
            let folders = if !game.save_paths.is_empty() {
                game.save_paths.clone()
            } else {
                crate::sync::detect_save_folders(&launcher_pfx)
            };
            if !folders.is_empty() {
                crate::sync::sync_pull(&steam_pfx, &launcher_pfx, &folders);
                push_ctx = Some((steam_pfx, folders));
            }
        }
    }

    let pid = run_prefixed(&prefix_dir, &game.exe, game.proton.as_deref().map(Path::new), &game.launch_args())?;

    // push des sauvegardes une fois le jeu fermé (processus proton/wine terminé)
    if let Some((steam_pfx, folders)) = push_ctx {
        let lpfx = launcher_pfx.clone();
        let pfx_watch = prefix_dir.clone();
        let exe_watch = game.exe.clone();
        std::thread::spawn(move || {
            // Le pid rendu par `proton run` est celui du wrapper : il peut
            // disparaître avant le jeu. On attend donc le processus réel du jeu.
            let mut appeared = false;
            for _ in 0..60 {
                if game_process_running(&pfx_watch, &exe_watch) {
                    appeared = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1000));
            }
            if appeared {
                while game_process_running(&pfx_watch, &exe_watch) {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                }
            } else if Path::new(&format!("/proc/{}", pid)).exists() {
                // repli : ancien comportement (wrapper encore vivant)
                while Path::new(&format!("/proc/{}", pid)).exists() {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                }
            }
            crate::sync::sync_push(&steam_pfx, &lpfx, &folders);
        });
    }

    Ok(pid)
}

/// Propage l'environnement graphique du poste (DISPLAY, XAUTHORITY,
/// XDG_RUNTIME_DIR, XDG_SESSION_TYPE, WAYLAND_DISPLAY) au processus enfant.
/// Sans XAUTHORITY, le serveur X11 refuse la connexion (« Authorization
/// required »). Sur un poste Wayland pur DISPLAY n'existe pas mais
/// WAYLAND_DISPLAY oui. On hérite du contexte réel du launcher et on ne force
/// un fallback :0 que s'il n'y a ni DISPLAY ni WAYLAND_DISPLAY dans l'env ET
/// qu'un serveur X11 tourne sur :0 — sinon on laisse l'enfant choisir.
fn inherit_display_env(cmd: &mut Command) {
    // --- display server réel ---
    // Priorité au contexte du parent (déjà exporté par le launcher GTK ou un
    // shell). Si absent des deux, fallback :0 seulement si un X11 tourne sur :0.
    let have_display = std::env::var("DISPLAY").is_ok();
    let have_wayland = std::env::var("WAYLAND_DISPLAY").is_ok();
    if !have_display && !have_wayland {
        // Aucune des deux variables : on teste si un Xorg écoute sur :0
        if xorg_listening_on(0) {
            cmd.env("DISPLAY", ":0");
        } else if let Some(uid) = user_uid() {
            // pas de serveur X11 sur :0 → dossier runtime utilisateur (/run/user/<uid>)
            let runtime_dir = PathBuf::from(format!("/run/user/{}", uid));
            if runtime_dir.is_dir() {
                cmd.env("XDG_RUNTIME_DIR", &runtime_dir);
            }
        }
    }

    // --- XAUTHORITY (X11) ---
    // Si non défini, on résout le fichier d'authentification du poste.
    if std::env::var("XAUTHORITY").is_err() {
        let mut found: Option<PathBuf> = None;
        if let Ok(home) = std::env::var("HOME") {
            for name in [".Xauthority", ".Xauthority-c"] {
                let p = PathBuf::from(&home).join(name);
                if p.exists() { found = Some(p); break; }
            }
        }
        // Fallback : chemin que Xorg utilise par défaut
        if found.is_none() {
            if let Some(uid) = user_uid() {
                let cand = PathBuf::from(format!("/home/user{}/.Xauthority", uid));
                if cand.exists() { found = Some(cand); }
            }
        }
        if let Some(p) = found {
            cmd.env("XAUTHORITY", &p);
        }
    }

    // --- XDG_RUNTIME_DIR (bus D-Bus, socket Wayland) ---
    if std::env::var("XDG_RUNTIME_DIR").is_err() {
        if let Some(uid) = user_uid() {
            let p = PathBuf::from(format!("/run/user/{}", uid));
            if p.exists() { cmd.env("XDG_RUNTIME_DIR", &p); }
        }
    }

    // --- XDG_SESSION_TYPE (x11 ou wayland) : indispensable pour que Wine
    // rattache la surface de rendu au bon contexte graphique et que le jeu
    // se rende sur la bonne fenêtre gérée par le compositing.
    if std::env::var("XDG_SESSION_TYPE").is_err() {
        let kind = if have_wayland && !have_display { "wayland" } else { "x11" };
        cmd.env("XDG_SESSION_TYPE", kind);
    }

    // --- WAYLAND_DISPLAY : si le parent en a un, on le propage (sinon rien).
    if std::env::var("WAYLAND_DISPLAY").is_err() {
        if let Some(wd) = find_wayland_display() {
            cmd.env("WAYLAND_DISPLAY", &wd);
        }
    }
}

/// Détecte si un serveur Xorg écoute sur le display donné (:0).
fn xorg_listening_on(display: u32) -> bool {
    Path::new(&format!("/tmp/.X{}-lock", display)).is_file()
}

/// Cherche un socket Wayland accessible (WAYLAND_DISPLAY typiquement wayland-0).
fn find_wayland_display() -> Option<String> {
    let uid = user_uid()?;
    for name in ["wayland-0", "wayland-1"] {
        let p = PathBuf::from(format!("/run/user/{}/{}", uid, name));
        if p.exists() { return Some(name.to_string()); }
    }
    None
}

/// UID de l'utilisateur courant (lu depuis /proc/self/status sans sous-shell).
fn user_uid() -> Option<u32> {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(first) = rest.split_whitespace().next() {
                    if let Ok(uid) = first.parse::<u32>() {
                        return Some(uid);
                    }
                }
            }
        }
    }
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().ok())
}

/// Récolte le processus enfant en arrière-plan dès qu'il se termine pour éviter
/// l'accumulation de processus zombies (`<defunct>`).
fn spawn_and_reap(mut cmd: Command, ctx: &'static str) -> Result<u32> {
    let mut child = cmd.spawn().context(ctx)?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

/// Construit la valeur finale de WINEDLLOVERRIDES sans écraser celle de l'utilisateur.
fn compose_dll_overrides(for_proton: bool, old_clr: bool) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let inherited = std::env::var("WINEDLLOVERRIDES")
        .ok()
        .map(|s| s.trim().trim_end_matches(';').to_string())
        .filter(|s| !s.is_empty());
    if let Some(inh) = inherited {
        parts.push(inh);
        if for_proton {
            parts.push("d3d11=n;d3d9=n;d3d10core=n;dxgi=n".to_string());
        }
    }
    if old_clr {
        parts.push("*mscoree=b".to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(";"))
    }
}

/// Injecte l'environnement Steam (`SteamAppId`, `SteamGameId`, `STEAM_COMPAT_APP_ID`,
/// chemins de bibliothèque) et crée `steam_appid.txt` s'il manque à côté du jeu :
/// indispensable pour que `SteamAPI_Init()` réussisse hors lancement Steam direct
/// et pour éviter que `SteamAPI_RestartAppIfNecessary` ne déporte le jeu hors du
/// préfixe isolé de Copy Launcher.
fn apply_steam_app_env(cmd: &mut Command, exe: &Path, for_proton: bool) {
    let Some((appid, install_dir, steamapps_dir)) = steam_game_context(exe) else {
        return;
    };
    cmd.env("SteamAppId", &appid);
    cmd.env("SteamGameId", &appid);
    cmd.env("STEAM_COMPAT_APP_ID", &appid);
    if for_proton {
        if let Some(ref gdir) = install_dir {
            cmd.env("STEAM_COMPAT_INSTALL_PATH", gdir);
        }
        if let Some(ref sapps) = steamapps_dir {
            cmd.env("STEAM_COMPAT_LIBRARY_PATHS", sapps);
        }
    }
    if let Some(exe_dir) = exe.parent() {
        let appid_file = exe_dir.join("steam_appid.txt");
        if !appid_file.exists() {
            let _ = std::fs::write(&appid_file, format!("{appid}\n"));
        }
    }
}

/// Vrai si l'exécutable nécessite Wine Mono (`*mscoree=b`) plutôt que le CLR
/// `.NET Framework 4.8` natif installé pour WeMod :
/// 1) exécutable ciblant le vieux CLR `.NET 1.x / 2.0`, OU
/// 2) jeu FNA / XNA / Mono embarquant sa propre `mscorlib.dll` / `monoconfig` /
///    `Mono.Posix.dll` (ex. Chasm, Celeste, Terraria, Stardew Valley Legacy),
///    qui plante sous `mscoree.dll` natif `.NET 4.8`.
fn exe_needs_wine_mono(exe: &Path) -> bool {
    if let Some(dir) = exe.parent() {
        let has_mono_runtime = dir.join("monoconfig").is_file()
            || dir.join("monomachineconfig").is_file()
            || dir.join("Mono.Posix.dll").is_file()
            || (dir.join("FNA.dll").is_file() && dir.join("mscorlib.dll").is_file());
        if has_mono_runtime {
            return true;
        }
    }
    exe_targets_old_clr(exe)
}
/// Historique : enableDummyCompositionSwapchain=0 poussé → aucune fenêtre créée ;
/// =1 poussé → présent fullscreen natif figé sur X11 → écran noir. Le présent
/// borderless rendu était le présent de DXVK sans conf (dxgi natif) : c'est lui
/// qui rend bien sous X11. Donc on ne pousse AUCUN dxvk.conf au jeu — le seul
/// cas d'écriture est un `DXVK_CONFIG_FILE` hérité qu'on veut rendre persistant,
/// et sinon rien (le préfixe garde dxvk.conf par défaut, jamais poussé).
/// Écrit le `dxvk.conf` d'un préfixe (DXVK_CONFIG_FILE lu par dxgi/d3d11/vkd3d).
fn write_prefix_dxvk_conf(prefix_dir: &Path) -> Option<PathBuf> {
    let path = prefix_dir.join("dxvk.conf");
    // déjà écrit avec le DXVK hérité → on ne réécrit pas
    if path.exists() {
        return Some(path);
    }
    // DXVK_CONFIG_FILE hérité (ex. MangoHud ou session graphique) : on le rend
    // persistant pour le préfixe, sans le forcer ni l'écraser.
    let inherited = std::env::var("DXVK_CONFIG_FILE").ok()?;
    let content = std::fs::read_to_string(&inherited).ok()?;
    std::fs::write(&path, &content).ok()?;
    Some(path)
}

/// Lance un executable dans le préfixe d'un jeu (Proton prioritaire, sinon Wine),
/// avec les variables d'environnement complètes. Utilisé pour le jeu ET pour
/// le trainer : même WINEPREFIX, donc pas de conflit de lock pfx.lock quand
/// les deux tournent en parallèle. `args` : options de lancement du jeu
/// (champ « options de lancement »), vides pour un trainer/WeMod.
pub fn run_prefixed(prefix_dir: &Path, exe: &Path, proton_choice: Option<&Path>, args: &[String]) -> Result<u32> {
    let dxvk_conf = write_prefix_dxvk_conf(prefix_dir);
    let needs_mono = exe_needs_wine_mono(exe);

    // --- avec Proton ---
    // Proton forcé (menu par jeu) s'il est valide ; sinon, en mode Auto, on
    // réutilise en priorité le Proton qui a déjà créé ce préfixe (évite de
    // migrer/corrompre un préfixe existant lors d'un changement d'outil global),
    // puis détection auto `find_proton()`.
    let proton = proton_choice
        .filter(|p| looks_like_proton(p))
        .map(|p| p.to_path_buf())
        .or_else(|| proton_from_existing_prefix(prefix_dir))
        .or_else(find_proton);
    if let Some(proton) = proton {
        let mut cmd = Command::new(&proton);
        if proton.to_str() == Some("/usr/bin/flatpak") {
            // Proton hébergé par Steam en flatpak
            cmd.arg("run")
                .arg("--command=proton")
                .arg("com.valvesoftware.Steam");
        }
        cmd.arg("run").arg(exe);
        // options de lancement saisies par jeu (ajoutées à la ligne de commande)
        cmd.args(args);
        // cwd = dossier de l'exe : les jeux cherchent .\data\ etc. relatifs a leur
        // repertoire (sinon: "Cannot find the .\data\ directory!").
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        let compat = prefix_dir.join("compatdata");
        cmd.env("STEAM_COMPAT_DATA_PATH", &compat);
        cmd.env("WINEPREFIX", compat.join("pfx"));
        cmd.env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam_install_path());
        apply_steam_app_env(&mut cmd, exe, true);
        // MangoHud hérité du launcher peut suspendre le rendu : on le coupe.
        cmd.env("MANGOHUD", "0");
        if let Some(ref c) = dxvk_conf {
            cmd.env("DXVK_CONFIG_FILE", c);
        }
        if needs_mono {
            // Évite que l'assistant manette Xalia (.NET 4.8) de Proton ne charge la
            // mscorlib.dll Mono locale du jeu avec *mscoree=b et ne plante.
            cmd.env("PROTON_USE_XALIA", "0");
        }
        if let Some(ov) = compose_dll_overrides(true, needs_mono) {
            cmd.env("WINEDLLOVERRIDES", ov);
        }
        // X11/Wayland : propagate DISPLAY, XAUTHORITY, XDG_RUNTIME_DIR, session
        inherit_display_env(&mut cmd);
        // log du jeu : en-tête (version du lanceur, distribution, Proton) puis
        // stdout/stderr du processus Proton/Wine redirigés vers logs/<jeu>.log.
        append_log(prefix_dir, &log_header(exe, prefix_dir, Some(&proton), None, args));
        redirect_to_log(&mut cmd, prefix_dir);
        // groupe de processus dédié : permet l'arrêt forcé de tout l'arbre
        // (proton → wine → jeu) via kill -<pid>.
        #[cfg(unix)]
        cmd.process_group(0);
        return spawn_and_reap(cmd, "spawn proton run");
    }

    // --- avec Wine ---
    if let Some(wine) = find_wine() {
        let mut cmd = Command::new(&wine);
        if wine.to_str() == Some("/usr/bin/flatpak") {
            // Wine hébergé par flatpak (Bazzite / SteamOS)
            let app_id = find_wine_flatpak_app().unwrap_or("org.winehq.Wine");
            cmd.arg("run")
                .arg(app_id)
                .arg(exe);
        } else {
            cmd.arg(exe);
        }
        // options de lancement saisies par jeu (ajoutées à la ligne de commande)
        cmd.args(args);
        // cwd = dossier de l'exe (idem que la branche Proton).
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        // même préfixe que le jeu : compatdata/pfx s'il existe, sinon wine_prefix
        let wineprefix = if prefix_dir.join("compatdata").exists() {
            prefix_dir.join("compatdata").join("pfx")
        } else {
            prefix_dir.join("wine_prefix")
        };
        cmd.env("WINEPREFIX", &wineprefix);
        apply_steam_app_env(&mut cmd, exe, false);
        if let Some(ref c) = dxvk_conf {
            cmd.env("DXVK_CONFIG_FILE", c);
        }
        if let Some(ov) = compose_dll_overrides(false, needs_mono) {
            cmd.env("WINEDLLOVERRIDES", ov);
        }
        inherit_display_env(&mut cmd);
        append_log(prefix_dir, &log_header(exe, prefix_dir, None, Some(&wine), args));
        redirect_to_log(&mut cmd, prefix_dir);
        #[cfg(unix)]
        cmd.process_group(0);
        return spawn_and_reap(cmd, "spawn wine");
    }

    anyhow::bail!(
        "Ni Proton ni Wine trouvés — installez les dépendances (bouton 'Dépendances')."
    )
}

/// Vrai si l'exécutable cible l'ancien CLR .NET (2.0/1.x) : le mscoree natif
/// de .NET Framework 4.8 (forcé dans les préfixes pour WeMod/AuxiliaryService)
/// ne sait pas exécuter ces applis et elles plantent au démarrage
/// (stack overflow). On leur passe alors `*mscoree=b` (Wine Mono) via
/// WINEDLLOVERRIDES, à ce lancement seulement.
fn exe_targets_old_clr(exe: &Path) -> bool {
    use std::io::Read;
    let mut f = match std::fs::File::open(exe) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut buf = vec![0u8; 2 * 1024 * 1024];
    let n = match f.read(&mut buf) {
        Ok(n) => n,
        Err(_) => return false,
    };
    let data = &buf[..n];
    [&b"v2.0.50727"[..], &b"v1.1.4322"[..], &b"v1.0.3705"[..]]
        .iter()
        .any(|tag| data.windows(tag.len()).any(|w| w == *tag))
}

/// Tous les Proton valides trouvés (tools Steam d'abord, puis PATH, puis
/// toutes les bibliothèques Steam) — pour le menu de sélection par jeu.
pub fn list_proton() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if looks_like_proton(&p) {
            let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
            if !out.iter().any(|x| x.canonicalize().unwrap_or_else(|_| x.clone()) == canon) {
                out.push(p);
            }
        }
    };
    for ctdir in compat_tools_dirs() {
        if let Ok(tools) = std::fs::read_dir(&ctdir) {
            let mut names: Vec<String> = tools
                .flatten()
                .map(|t| t.file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            for n in names {
                add(ctdir.join(n).join("proton"));
            }
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            if dir.is_empty() {
                continue;
            }
            add(Path::new(dir).join("proton"));
        }
    }
    add(PathBuf::from("/usr/bin/proton"));
    for p in steam_common_protons() {
        add(p);
    }
    out
}

/// Arrêt forcé d'un lancement : le processus a été démarré dans son propre
/// groupe (process_group), on tue donc tout l'arbre proton → wine → jeu.
pub fn stop(pid: u32) {
    let grp = format!("-{}", pid);
    let _ = Command::new("kill").arg("-TERM").arg(&grp).status();
    std::thread::sleep(std::time::Duration::from_millis(400));
    let _ = Command::new("kill").arg("-KILL").arg(&grp).status();
    let _ = Command::new("kill").arg("-KILL").arg(pid.to_string()).status();
}

/// Vrai si le process `pid` appartient bien au préfixe `prefix_dir` (variables
/// d'environnement WINEPREFIX ou STEAM_COMPAT_DATA_PATH). Wine place parfois
/// chaque processus dans sa propre session : on identifie par préfixe plutôt
/// que par groupe de processus.
fn proc_matches_prefix(pid: u32, prefix_dir: &Path) -> bool {
    let env = match std::fs::read(format!("/proc/{}/environ", pid)) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let compat = prefix_dir.join("compatdata");
    let compat_n = compat.to_string_lossy().trim_end_matches('/').to_string();
    let pfx1 = prefix_dir.join("compatdata/pfx").to_string_lossy().trim_end_matches('/').to_string();
    let pfx2 = prefix_dir.join("wine_prefix").to_string_lossy().trim_end_matches('/').to_string();
    for kv in env.split(|&b| b == 0) {
        let s = String::from_utf8_lossy(kv);
        if let Some(v) = s.strip_prefix("STEAM_COMPAT_DATA_PATH=") {
            if v.trim_end_matches('/') == compat_n {
                return true;
            }
        }
        if let Some(v) = s.strip_prefix("WINEPREFIX=") {
            let t = v.trim_end_matches('/');
            if t == pfx1 || t == pfx2 {
                return true;
            }
        }
    }
    false
}

/// Ligne de commande d'un processus (NUL remplacés par des espaces).
fn proc_cmdline(pid: u32) -> String {
    let b = std::fs::read(format!("/proc/{}/cmdline", pid)).unwrap_or_default();
    let mut s = String::from_utf8_lossy(&b).replace('\0', " ");
    s.make_ascii_lowercase();
    s
}

/// Vrai si le processus a un exécutable (mappé) dans le dossier `dir` (chemin
/// unix minuscule terminé par « / »). Les jeux Wine changent leur cmdline en
/// nom nu ("./Jeu.exe") mais /proc/<pid>/maps garde le chemin absolu.
fn pid_maps_dir(pid: u32, dir: &str) -> bool {
    let b = match std::fs::read(format!("/proc/{}/maps", pid)) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let s = String::from_utf8_lossy(&b).to_lowercase();
    s.lines().any(|l| {
        if let Some(path) = l.split_whitespace().last() {
            path.starts_with(dir) && path.ends_with(".exe")
        } else {
            false
        }
    })
}

/// Vrai si le processus du jeu `exe` tourne dans le préfixe donné.
/// On match le nom de l'exécutable (comm ou cmdline) ET l'appartenance au
/// préfixe : le pid rendu par `proton run` n'est pas fiable (le wrapper rend
/// la main tout de suite, et chaque processus Wine a sa propre session).
pub fn game_process_running(prefix_dir: &Path, exe: &Path) -> bool {
    let exe_name = exe
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if exe_name.is_empty() {
        return false;
    }
    // Dossier du jeu : un bootstrapper (Control.exe) lance un exe voisin
    // (Control_DX12.exe) dont la cmdline peut être relative ("./Control_DX12.exe")
    // → on regarde aussi dans /proc/<pid>/maps l'image mappée dans ce dossier.
    let dir_unix = exe
        .parent()
        .map(|d| format!("{}/", d.to_string_lossy().trim_end_matches('/')).to_lowercase());
    let exe_dir_key = exe.parent().map(|d| {
        let unix = d.to_string_lossy().replace('/', "\\");
        format!("z:{}\\", unix.trim_end_matches('\\')).to_lowercase()
    });
    let me = std::process::id();
    let rd = match std::fs::read_dir("/proc") {
        Ok(r) => r,
        Err(_) => return false,
    };
    for e in rd.flatten() {
        let pid_s = e.file_name().to_string_lossy().into_owned();
        if !pid_s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let pid: u32 = match pid_s.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };
        if pid == me {
            continue;
        }
        let comm = std::fs::read_to_string(e.path().join("comm"))
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let comm_match = !comm.is_empty()
            && (comm == exe_name
                || (comm.len() >= 15 && exe_name.starts_with(&comm)));
        // Jeux à bootstrapper qui lancent un exe voisin (Control.exe →
        // Control_DX12.exe / Control_DX11.exe, launchers du même dossier) :
        // on considère aussi comme « le jeu » tout exe du dossier du jeu.
        let c = proc_cmdline(pid);
        let cmd_match = !comm_match && !c.is_empty() && c.contains(&exe_name);
        let dir_match = exe_dir_key
            .as_ref()
            .map(|k| !c.is_empty() && c.contains(k.as_str()))
            .unwrap_or(false);
        if comm_match || cmd_match || dir_match {
            if proc_matches_prefix(pid, prefix_dir) {
                return true;
            }
            continue;
        }
        if let Some(ref dir) = dir_unix {
            if proc_matches_prefix(pid, prefix_dir) && pid_maps_dir(pid, dir) {
                return true;
            }
        }
    }
    false
}

/// Tue les processus d'un préfixe (tous, ou seulement ceux dont la ligne de
/// commande contient `needle`). Complément fiable à `wineserver -k`, qui ne
/// voit pas toujours les processus Electron/Wine détachés.
pub fn stop_in_prefix(prefix_dir: &Path, needle: Option<&str>) {
    let needle = needle.map(|n| n.to_lowercase());
    let me = std::process::id();
    let mut pids: Vec<u32> = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let pid_s = e.file_name().to_string_lossy().into_owned();
            if !pid_s.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let pid: u32 = match pid_s.parse() {
                Ok(p) => p,
                Err(_) => continue,
            };
            if pid == me {
                continue;
            }
            if !proc_matches_prefix(pid, prefix_dir) {
                continue;
            }
            if let Some(ref n) = needle {
                if !proc_cmdline(pid).contains(n) {
                    continue;
                }
            }
            pids.push(pid);
        }
    }
    for pid in &pids {
        let _ = Command::new("kill").arg("-TERM").arg(pid.to_string()).status();
    }
    if !pids.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    for pid in &pids {
        let _ = Command::new("kill").arg("-KILL").arg(pid.to_string()).status();
    }
}

/// Chemin du wineserver correspondant au Proton choisi (ou détecté).
fn wineserver_for(proton_choice: Option<&Path>) -> Option<PathBuf> {
    let proton = proton_choice
        .filter(|p| looks_like_proton(p))
        .map(|p| p.to_path_buf())
        .or_else(find_proton)?;
    let ws = proton.parent()?.join("files/bin/wineserver");
    if ws.is_file() {
        Some(ws)
    } else {
        None
    }
}

/// Arrête tous les processus du préfixe d'un jeu : `wineserver -k` (voit les
/// processus Wine) + balayage /proc par préfixe (rattrape les processus
/// détachés qu'un kill de groupe de processus ne touche pas).
pub fn stop_prefix(prefix_dir: &Path, proton_choice: Option<&Path>) {
    if let Some(ws) = wineserver_for(proton_choice) {
        let pfx = if prefix_dir.join("compatdata/pfx").exists() {
            prefix_dir.join("compatdata/pfx")
        } else {
            prefix_dir.join("wine_prefix")
        };
        let _ = Command::new(ws)
            .arg("-k")
            .env("WINEPREFIX", &pfx)
            .status();
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    stop_in_prefix(prefix_dir, None);
}
