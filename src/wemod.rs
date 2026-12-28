// ============================================================================
// wemod.rs — WeMod (trainer / mod manager Windows) : installation et lancement
//   avec un jeu, dans son préfixe Proton (même préfixe que le jeu).
//   Données : <racine du programme>/wemod/{wemod_bin/, login/}
// ============================================================================

use std::path::{Path, PathBuf};
use std::process::Command;
use anyhow::{Context, Result};

/// Racine des données WeMod : <programme>/wemod/
pub fn wemod_root(root: &crate::config::AppRoot) -> PathBuf {
    root.0.join("wemod")
}

pub fn wemod_bin(root: &crate::config::AppRoot) -> PathBuf {
    wemod_root(root).join("wemod_bin")
}

pub fn wemod_exe(root: &crate::config::AppRoot) -> PathBuf {
    wemod_bin(root).join("WeMod.exe")
}

/// WeMod est-il installé dans la racine du programme ?
pub fn is_installed(root: &crate::config::AppRoot) -> bool {
    wemod_exe(root).is_file() || wemod_bin(root).join("Wand.exe").is_file()
}

/// Désinstalle WeMod : supprime l'application (wemod_bin) et les données de
/// connexion (login), et retire les liens symboliques WeMod des préfixes de jeux.
/// Le cache de l'installateur .NET (ndp48) est conservé pour une réinstallation rapide.
pub fn uninstall(root: &crate::config::AppRoot) -> Result<()> {
    // ferme d'abord les processus WeMod encore ouverts dans les préfixes de jeux
    let prefixes = root.0.join("prefixes");
    if let Ok(rd) = std::fs::read_dir(&prefixes) {
        for e in rd.flatten() {
            crate::prefix::stop_in_prefix(&e.path(), Some("wemod_bin"));
        }
    }
    let dir = wemod_root(root);
    let bin = dir.join("wemod_bin");
    if bin.exists() {
        std::fs::remove_dir_all(&bin)
            .with_context(|| format!("suppression de {}", bin.display()))?;
    }
    // login : ancien dossier dans la racine (versions précédentes) + dossier
    // partagé entre toutes les racines (voir login_dir/ensure_login_dir)
    let mut logins = vec![dir.join("login")];
    if let Some(central) = login_dir() {
        if !logins.contains(&central) {
            logins.push(central);
        }
    }
    for login in logins {
        if login.exists() {
            std::fs::remove_dir_all(&login)
                .with_context(|| format!("suppression de {}", login.display()))?;
        }
    }
    for name in ["WeMod.nupkg", "wemod.bat"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let _ = std::fs::remove_dir_all(dir.join(".extract"));
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let fnm = e.file_name().to_string_lossy().into_owned();
            if fnm.starts_with(".dwritecore_") || fnm.ends_with(".tmp") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    // retire les liens « Roaming/WeMod » créés dans les préfixes
    let prefixes = root.0.join("prefixes");
    if let Ok(rd) = std::fs::read_dir(&prefixes) {
        for e in rd.flatten() {
            let pfx = e.path().join("compatdata/pfx");
            let users = pfx.join("drive_c/users");
            if let Ok(users) = std::fs::read_dir(users) {
                for u in users.flatten() {
                    let link = u.path().join("AppData/Roaming/WeMod");
                    let is_link = std::fs::symlink_metadata(&link)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false);
                    if is_link {
                        let _ = std::fs::remove_file(&link);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Événement envoyé par `install_with_progress` vers l'interface GTK4.
#[derive(Debug, Clone)]
pub enum WemodInstallEvent {
    Progress {
        stage: String,
        fraction: Option<f64>,
        detail: String,
    },
    Finished(std::result::Result<PathBuf, String>),
}

/// Installe WeMod dans `<programme>/wemod/wemod_bin` en envoyant des événements
/// de progression en temps réel sur `tx` et en supportant l'annulation via `cancel` :
/// 1) copie d'une installation locale existante (`~/wemod-launcher/wemod_data/wemod_bin`) ;
/// 2) sinon télécharge la dernière release officielle (`RELEASES` wemod.com).
pub fn install_with_progress(
    root: &crate::config::AppRoot,
    tx: std::sync::mpsc::Sender<WemodInstallEvent>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let res = install_inner(root, &tx, &cancel).map_err(|e| format!("{e:#}"));
    let _ = tx.send(WemodInstallEvent::Finished(res));
}

fn is_cancelled(cancel: &std::sync::atomic::AtomicBool) -> bool {
    cancel.load(std::sync::atomic::Ordering::Relaxed)
}

fn emit_progress(
    tx: &std::sync::mpsc::Sender<WemodInstallEvent>,
    stage: impl Into<String>,
    fraction: Option<f64>,
    detail: impl Into<String>,
) {
    let _ = tx.send(WemodInstallEvent::Progress {
        stage: stage.into(),
        fraction,
        detail: detail.into(),
    });
}

fn install_inner(
    root: &crate::config::AppRoot,
    tx: &std::sync::mpsc::Sender<WemodInstallEvent>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<PathBuf> {
    let dir = wemod_root(root);
    let bin = wemod_bin(root);
    std::fs::create_dir_all(&dir).context("création du dossier wemod/")?;

    if is_cancelled(cancel) {
        anyhow::bail!("Installation annulée.");
    }

    // 1) installation locale existante (wemod-launcher) — WeMod 11.x fonctionnel
    if let Ok(home) = std::env::var("HOME") {
        let base = PathBuf::from(&home).join("wemod-launcher/wemod_data");
        let src = base.join("wemod_bin");
        if src.join("WeMod.exe").is_file() {
            emit_progress(
                tx,
                "Copie de l'installation WeMod locale détectée…",
                Some(0.35),
                format!("Source : {}", src.display()),
            );
            if !bin.join("WeMod.exe").is_file() {
                copy_dir(&src, &bin).context("copie de WeMod depuis ~/wemod-launcher")?;
            }
            let _ = ensure_login_dir(root);
            if !is_cancelled(cancel) {
                ensure_dwritecore_with_progress(&bin, Some(tx), Some(cancel));
            }
            emit_progress(tx, "Installation terminée ✓", Some(1.0), "");
            return Ok(pick_exe(root));
        }
    }

    // 2) téléchargement de la dernière release (Wand/WeMod 12.x)
    download_latest(&dir, tx, cancel)?;
    let _ = ensure_login_dir(root);
    ensure_dwritecore_with_progress(&bin, Some(tx), Some(cancel));
    if is_cancelled(cancel) {
        let _ = std::fs::remove_dir_all(&bin);
        anyhow::bail!("Installation annulée.");
    }
    emit_progress(tx, "Installation terminée ✓", Some(1.0), "");
    Ok(pick_exe(root))
}

/// Exécutable réel de WeMod : Wand.exe (12.x) s'il existe, sinon WeMod.exe.
pub fn pick_exe(root: &crate::config::AppRoot) -> PathBuf {
    let wand = wemod_bin(root).join("Wand.exe");
    if wand.is_file() {
        wand
    } else {
        wemod_exe(root)
    }
}

/// Lance WeMod puis le jeu dans le préfixe Proton du jeu (même Proton forcé
/// que le jeu s'il y en a un). Retourne (pid du jeu, pid de WeMod).
/// Même principe que le wemod.bat de wemod-launcher : WeMod démarre d'abord,
/// le jeu ensuite, et WeMod est fermé quand le jeu se termine.
pub fn launch_with_game(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    proton_choice: Option<&Path>,
) -> Result<(u32, u32)> {
    if !is_installed(root) {
        anyhow::bail!(
            "WeMod n'est pas installé — utilise la bannière « Installer WeMod » ou la fenêtre « Dépendances » pour l'installer"
        );
    }
    let prefix_dir = root.game_prefix(&game.exe);
    // Un seul lancement du jeu à la fois : refuser si le jeu tourne déjà
    // (lancé par le bouton Lancer/WeMod ou hors du lanceur) dans ce préfixe.
    if crate::prefix::game_process_running(&prefix_dir, &game.exe) {
        anyhow::bail!(
            "« {} » est déjà lancé — ferme-le (ou bouton « Arrêter ») avant de relancer WeMod.",
            game.name
        );
    }
    std::fs::create_dir_all(&prefix_dir).context("création du dossier du préfixe")?;
    crate::prefix::append_log(
        &prefix_dir,
        &format!("\n=== WeMod + {} : préparation du préfixe et lancement ===\n", game.name),
    );
    ensure_prefix_deps(root, game, &prefix_dir, proton_choice)?;
    crate::prefix::append_log(&prefix_dir, "=== Préfixe prêt — lancement de WeMod ===\n");
    // après ensure_prefix_deps : le préfixe existe (winecfg a créé drive_c/users)
    let _ = ensure_login_link(root, &prefix_dir);

    // 1) WeMod dans le préfixe du jeu (même WINEPREFIX que le jeu)
    let wexe = pick_exe(root);
    let wpid = crate::prefix::run_prefixed(&prefix_dir, &wexe, proton_choice, &[])
        .context("lancement de WeMod")?;
    // laisser WeMod démarrer (Electron) avant de lancer le jeu
    std::thread::sleep(std::time::Duration::from_secs(3));
    // 2) le jeu, dans le même préfixe (avec ses options de lancement)
    let gpid = crate::prefix::run_prefixed(&prefix_dir, &game.exe, proton_choice, &game.launch_args())
        .with_context(|| format!("lancement de « {} »", game.name))?;
    // 3) quand le jeu se ferme, fermer WeMod (comportement du .bat d'origine).
    //    On ne surveille PAS le pid du wrapper proton (il rend la main dès que
    //    le jeu est lancé) mais la présence du processus du jeu dans le préfixe.
    let launch_gen = next_launch_generation(&prefix_dir);
    let pfx_watch = prefix_dir.clone();
    let exe_watch = game.exe.clone();
    std::thread::spawn(move || {
        let mut appeared = false;
        for _ in 0..60 {
            if crate::prefix::game_process_running(&pfx_watch, &exe_watch) {
                appeared = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        if appeared {
            while crate::prefix::game_process_running(&pfx_watch, &exe_watch) {
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
        }
        // Laisse à WeMod le temps de persister son état (compte/session dans
        // « Local Storage ») : WeMod n'enregistre son état qu'après ~2 s sans
        // changement (debounce) et n'écrit rien quand le processus est tué
        // sans événement « unload ». Sans cette pause, une connexion faite
        // pendant la partie est perdue au lancement suivant.
        std::thread::sleep(std::time::Duration::from_secs(6));
        if !is_latest_launch(&pfx_watch, launch_gen) {
            // une nouvelle session « WeMod + jeu » a repris la main : ne pas
            // tuer son WeMod (le thread de l'ancienne session ne doit agir
            // que sur sa propre session).
            return;
        }
        // Ne tue que WeMod (dans CE préfixe) : le jeu peut déjà avoir été arrêté
        // par le bouton « Arrêter » (qui passe par wineserver -k).
        crate::prefix::stop_in_prefix(&pfx_watch, Some("wemod_bin"));
        crate::prefix::stop(wpid);
    });
    Ok((gpid, wpid))
}

/// Sessions « WeMod + jeu » par préfixe : le thread de surveillance de la
/// session précédente ne doit pas fermer le WeMod d'une session relancée
/// entre-temps (l'utilisateur arrête le jeu et relance tout de suite).
fn launch_generations() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, u64>> {
    static MAP: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, u64>>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn next_launch_generation(prefix_dir: &Path) -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let g = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    if let Ok(mut m) = launch_generations().lock() {
        m.insert(prefix_dir.to_path_buf(), g);
    }
    g
}

fn is_latest_launch(prefix_dir: &Path, generation: u64) -> bool {
    launch_generations()
        .lock()
        .map(|m| m.get(prefix_dir).copied() == Some(generation))
        .unwrap_or(true)
}

/// Vrai si le préfixe doit encore recevoir la préparation .NET/polices/registre
/// de WeMod : c'est le cas du premier lancement (ou d'un préfixe incomplet),
/// qui peut durer plusieurs minutes — l'interface affiche alors une barre
/// d'activité indéterminée.
pub fn needs_first_setup(root: &crate::config::AppRoot, game: &crate::config::Game) -> bool {
    let pfx = root.game_prefix(&game.exe).join("compatdata/pfx");
    let fresh_prefix = !pfx.join("creation_sync_guard").is_file();
    let dotnet_marker = pfx.join(".wemod_installer").is_file()
        || pfx.join(".copy_launcher_wemod_deps").is_file();
    let dotnet_files =
        pfx.join("drive_c/windows/Microsoft.NET/Framework/v4.0.30319/mscorlib.dll").is_file()
            || pfx.join("drive_c/windows/Microsoft.NET/Framework64/v4.0.30319/mscorlib.dll").is_file();
    // mscoree natif inclus : un .NET « installé » (marqueur + mscorlib) mais sans
    // mscoree.dll natif doit repasser par la préparation, pas échouer à chaque lancement.
    let mscoree_ok = is_native_mscoree(&pfx.join("drive_c/windows/system32/mscoree.dll"))
        || is_native_mscoree(&pfx.join("drive_c/windows/syswow64/mscoree.dll"));
    fresh_prefix || !(dotnet_marker && dotnet_files && mscoree_ok)
}

/// Le préfixe du jeu doit avoir .NET Framework 4.x pour que WeMod démarre :
/// sans lui WeMod affiche « Vous devez installer la bonne version du
/// framework .NET ». On installe le .NET 4.8 hors-ligne officiel
/// (ndp48-x86-x64-allos-enu.exe) directement avec le wine du Proton — le
/// « winetricks dotnet48 » échoue sur les préfixes créés par Proton
/// (FDICopy failed / status 67). Une seule fois par préfixe (fichier témoin).
/// On vérifie ensuite aussi les clés .NET et les mscoree.dll natifs : le seul
/// ndp48 peut laisser un préfixe sans InstallRoot / mscoree natif, et
/// WeModAuxiliaryService.exe refuse alors de démarrer.
fn ensure_prefix_deps(
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
    prefix_dir: &Path,
    proton_choice: Option<&Path>,
) -> Result<()> {
    let pfx = prefix_dir.join("compatdata/pfx");
    // Wine ne crée pas les dossiers intermédiaires du préfixe : sans ce
    // create_dir_all, un préfixe jamais lancé (compatdata/ absent) fait échouer
    // « wine winecfg » puis l'installateur .NET avec « chdir to … : No such file ».
    std::fs::create_dir_all(&pfx).context("création du dossier du préfixe .NET")?;
    let proton = proton_choice
        .map(|p| p.to_path_buf())
        .or_else(crate::prefix::find_proton)
        .context("aucun Proton trouvé pour installer .NET (WeMod)")?;
    let bindir = proton
        .parent()
        .map(|d| d.join("files/bin"))
        .context("chemin Proton inattendu")?;
    let wine = bindir.join("wine");

    let fresh_prefix = !pfx.join("creation_sync_guard").is_file();

    let dotnet_marker = pfx.join(".wemod_installer").is_file()
        || pfx.join(".copy_launcher_wemod_deps").is_file();
    let dotnet_files = pfx.join("drive_c/windows/Microsoft.NET/Framework/v4.0.30319/mscorlib.dll").is_file()
        || pfx.join("drive_c/windows/Microsoft.NET/Framework64/v4.0.30319/mscorlib.dll").is_file();
    // ndp48 peut sortir en code accepté (0/194/3010) — ou être interrompu en cours
    // d'extraction — sans laisser de mscoree.dll natif : WeModAuxiliaryService ne
    // démarre pas et, le marqueur existant, l'installation n'est jamais retentée
    // (préfixe bloqué en échec à chaque lancement). Exiger aussi le mscoree natif
    // dans le portique « .NET installé », avec un nombre limité de tentatives
    // (fichier compteur) pour ne pas relancer une installation de plusieurs minutes
    // à chaque lancement sur un wine qui ne parvient pas à l'achever.
    let mscoree_ok = is_native_mscoree(&pfx.join("drive_c/windows/system32/mscoree.dll"))
        || is_native_mscoree(&pfx.join("drive_c/windows/syswow64/mscoree.dll"));
    let tries_file = pfx.join(".copy_launcher_ndp48_tries");
    let tries: u32 = std::fs::read_to_string(&tries_file)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    const MAX_NDP48_TRIES: u32 = 3;
    if dotnet_marker && dotnet_files && mscoree_ok {
        // préfixe complet : oubli d'un compteur d'une préparation déjà réussie
        let _ = std::fs::remove_file(&tries_file);
    } else if tries < MAX_NDP48_TRIES {
        // .NET 4.8 hors-ligne (téléchargé une fois, mis en cache dans wemod/)
        let ndp = wemod_root(root).join("ndp48-x86-x64-allos-enu.exe");
        if !ndp.is_file() {
            std::fs::create_dir_all(wemod_root(root))?;
            curl_to(
                "https://download.visualstudio.microsoft.com/download/pr/7afca223-55d2-470a-8edc-6a1739ae3252/abd170b4b0ec15ad0222a809b761a036/ndp48-x86-x64-allos-enu.exe",
                &ndp,
            )
            .context("téléchargement de .NET 4.8")?;
        }
        let step = |args: &[&str]| -> Result<std::process::ExitStatus> {
            let mut c = Command::new(&wine);
            c.args(args).env("WINEPREFIX", &pfx);
            // la sortie détaillée (.NET, winecfg…) part dans le log du jeu
            crate::prefix::redirect_to_log(&mut c, prefix_dir);
            c.status()
                .with_context(|| format!("lancement de wine {:?}", args))
        };
        // Proton remplace les fake-dll de Microsoft.NET par des liens symboliques
        // vers son dossier files/lib/wine ; ndp48 (MSI) qui réinstalle par-dessus
        // échoue alors en pleine extraction du cabinet (FDICopy failed / 1603 /
        // code 67). Matérialiser ces liens en fichiers réels avant l'installation.
        materialize_dotnet_symlinks(&pfx);
        // passer en Windows 7 le temps de l'installation (comme wemod-launcher)
        let _ = step(&["winecfg", "-v", "win7"]);
        let ndp_s = ndp.to_string_lossy().into_owned();
        let st = step(&[&ndp_s, "/q", "/norestart"])?;
        let code = st.code().unwrap_or(-1);
        // la tentative est comptée même en cas de code inattendu (échec plus bas)
        let _ = std::fs::write(&tries_file, format!("{}\n", tries + 1));
        // remettre Windows 10 (les jeux modernes en ont besoin)
        let _ = step(&["winecfg", "-v", "win10"]);
        if code != 0 && code != 194 && code != 3010 {
            anyhow::bail!("installation de .NET 4.8 échouée (code {})", code);
        }
        let _ = std::fs::write(pfx.join(".copy_launcher_wemod_deps"), "ndp48\n");
    }

    // Réparation idempotente des prérequis .NET (clés + mscoree natif) :
    // utile aussi pour les préfixes créés avant ce correctif.
    ensure_font_links(&proton, &pfx);
    ensure_netfx_registry(&wine, &pfx)?;
    ensure_system_fonts(&wine, &pfx);
    ensure_mscoree(&pfx, root, game)?;
    if fresh_prefix {
        let ws = bindir.join("wineserver");
        let flush = || {
            if ws.is_file() {
                let _ = Command::new(&ws).arg("-k").env("WINEPREFIX", &pfx).status();
                std::thread::sleep(std::time::Duration::from_millis(1200));
            }
        };
        // 1) vider le registre (clés .NET + Fonts) sur le disque
        flush();
        // 2) laisser Proton initialiser le préfixe (creation_sync_guard) avec
        // `attrib.exe` (sort tout de suite, ~2 s). Son rewrite de system.reg
        // pour MachineGuid part du disque vidé -> clés .NET/Fonts préservées.
        if let Some(compat) = pfx.parent() {
            let dummy = pfx.join("drive_c/windows/system32/attrib.exe");
            let mut c = Command::new(&proton);
            c.arg("run")
                .arg(&dummy)
                .env("STEAM_COMPAT_DATA_PATH", compat)
                .env("WINEPREFIX", &pfx)
                .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", crate::prefix::steam_install_path())
                .env("MANGOHUD", "0");
            crate::prefix::redirect_to_log(&mut c, prefix_dir);
            let _ = c.status();
        }
        // 3) ré-importer les Fonts (le guard existe : plus de réécriture) +
        // flush final pour que le prochain `proton run` les voie.
        ensure_font_links(&proton, &pfx);
        ensure_system_fonts(&wine, &pfx);
        flush();
    }
    Ok(())
}

/// Remplace les liens symboliques de `drive_c/windows/Microsoft.NET` par de
/// vraies copies de leurs cibles. Proton transforme les fake-dll/fake-exe de
/// .NET en liens vers `files/lib/wine`, alors qu'un préfixe créé par `wine`
/// brut les copie : quand ndp48 (MSI) réinstalle par-dessus des liens,
/// l'extraction du cabinet (`netfx_full.mzz`) échoue (`FDICopy failed`,
/// MSI 1603, code de sortie 67) sur un préfixe déjà créé par Proton.
fn materialize_dotnet_symlinks(pfx: &Path) {
    fn walk(dir: &Path) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if md.file_type().is_symlink() {
                let Ok(target) = std::fs::read_link(&p) else {
                    continue;
                };
                let abs = if target.is_absolute() {
                    target
                } else {
                    p.parent().map(|d| d.join(&target)).unwrap_or(target)
                };
                if abs.is_file() {
                    let _ = std::fs::remove_file(&p);
                    let _ = std::fs::copy(&abs, &p);
                }
            } else if md.file_type().is_dir() {
                walk(&p);
            }
        }
    }
    let dir = pfx.join("drive_c/windows/Microsoft.NET");
    if dir.is_dir() {
        walk(&dir);
    }
}

/// Crée les liens symboliques des polices dans C:\windows\Fonts (ce que fait
/// Proton dans `create_fonts_symlinks`, mais trop tard : au premier `proton
/// run`). Sans fichiers présents, Wine purge au shutdown les entrées Fonts
/// héritées de wine.inf (Tahoma…), et Chromium/DirectWrite boucle alors sur
/// « base::win::SystemFonts lazy setup » jusqu'au stack overflow : WeMod
/// n'affiche jamais sa fenêtre (et ne marche qu'au 2e lancement).
fn ensure_font_links(proton: &Path, pfx: &Path) {
    let files = match proton.parent() {
        Some(tool) => tool.join("files"),
        None => return,
    };
    let fonts = pfx.join("drive_c/windows/Fonts");
    if std::fs::create_dir_all(&fonts).is_err() {
        return;
    }
    for dir in [files.join("share/fonts"), files.join("share/wine/fonts")] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if ext != "ttf" && ext != "ttc" {
                continue;
            }
            let name = e.file_name();
            let link = fonts.join(&name);
            if std::fs::symlink_metadata(&link).is_ok() {
                continue;
            }
            let _ = std::os::unix::fs::symlink(&p, &link);
        }
    }
}

/// Importe les entrées Fonts manquantes (Tahoma, Marlett, Symbol…) dans le
/// registre vivant. Un simple `reg add` peut être perdu si Wine réécrit
/// system.reg à l'arrêt ; `reg import` après création des liens de polices
/// persiste. Nécessaire car l'installation .NET / un préfixe neuf laisse
/// Chromium boucler sur la police système Tahoma jusqu'au stack overflow.
fn ensure_system_fonts(wine: &Path, pfx: &Path) {
    const FONTS: [(&str, &str); 7] = [
        ("Marlett (TrueType)", "marlett.ttf"),
        ("Microsoft Yahei (TrueType)", "msyh.ttf"),
        ("Symbol (TrueType)", "symbol.ttf"),
        ("Tahoma (TrueType)", "tahoma.ttf"),
        ("Tahoma Bold (TrueType)", "tahomabd.ttf"),
        ("Webdings (TrueType)", "webdings.ttf"),
        ("Wingdings (TrueType)", "wingding.ttf"),
    ];
    let reg_path = pfx.join(".copy_launcher_fonts.reg");
    let mut reg = String::from("REGEDIT4\r\n\r\n[HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts]\r\n");
    for (name, file) in FONTS {
        reg.push_str(&format!("\"{name}\"=\"{file}\"\r\n"));
    }
    if std::fs::write(&reg_path, reg).is_err() {
        return;
    }
    let win = format!(
        "Z:{}",
        reg_path.display().to_string().replace('/', "\\")
    );
    let _ = Command::new(wine)
        .args(["reg", "import", &win])
        .env("WINEPREFIX", pfx)
        .status();
    let _ = std::fs::remove_file(&reg_path);
}

/// Force les clés de registre .NET Framework utilisées par mscoree.dll
/// (InstallRoot dans les deux vues 64/32 bits) et l'override natif mscoree.
fn ensure_netfx_registry(wine: &Path, pfx: &Path) -> Result<()> {
    let reg = |args: &[&str]| {
        let _ = Command::new(wine)
            .args(args)
            .env("WINEPREFIX", pfx)
            .status();
    };
    reg(&[
        "reg", "add", r"HKLM\Software\Microsoft\.NETFramework",
        "/v", "InstallRoot", "/t", "REG_SZ",
        "/d", r"C:\windows\Microsoft.NET\Framework64\", "/f",
    ]);
    reg(&[
        "reg", "add", r"HKLM\Software\Wow6432Node\Microsoft\.NETFramework",
        "/v", "InstallRoot", "/t", "REG_SZ",
        "/d", r"C:\windows\Microsoft.NET\Framework\", "/f",
    ]);
    reg(&[
        "reg", "add", r"HKCU\Software\Wine\DllOverrides",
        "/v", "*mscoree", "/t", "REG_SZ", "/d", "native", "/f",
    ]);
    Ok(())
}

/// Vrai si le fichier est le mscoree.dll natif du .NET Framework (et non le
/// builtin Wine, qui ne sait pas charger .NET 4.x).
fn is_native_mscoree(p: &Path) -> bool {
    let md = match std::fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(_) => return false,
    };
    if md.file_type().is_symlink() || md.len() < 200_000 {
        return false;
    }
    use std::io::Read;
    let mut buf = vec![0u8; 64 * 1024];
    let n = std::fs::File::open(p)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    !buf[..n].windows(16).any(|w| w == b"Wine builtin DLL")
}

/// Préfixes pouvant fournir un mscoree.dll natif valide : préfixe Steam du jeu,
/// préfixes du lanceur, bibliothèques Steam (libraryfolders.vdf).
fn mscoree_sources(root: &crate::config::AppRoot, game: &crate::config::Game) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if p.is_dir() && !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(p) = crate::sync::resolve_steam_prefix(&game.exe) {
        push(p);
    }
    if let Ok(rd) = std::fs::read_dir(root.0.join("prefixes")) {
        for e in rd.flatten() {
            push(e.path().join("compatdata/pfx"));
        }
    }
    for lib in crate::prefix::steam_libraries() {
        if let Ok(rd) = std::fs::read_dir(lib.join("steamapps/compatdata")) {
            for e in rd.flatten() {
                push(e.path().join("pfx"));
            }
        }
    }
    out
}

/// Copie les mscoree.dll natifs (x64 + x86) depuis un préfixe sain vers le
/// préfixe du jeu si nécessaire.
fn ensure_mscoree(
    pfx: &Path,
    root: &crate::config::AppRoot,
    game: &crate::config::Game,
) -> Result<()> {
    let targets = [
        (pfx.join("drive_c/windows/system32/mscoree.dll"), "system32"),
        (pfx.join("drive_c/windows/syswow64/mscoree.dll"), "syswow64"),
    ];
    if targets.iter().all(|(p, _)| is_native_mscoree(p)) {
        return Ok(());
    }
    let sources = mscoree_sources(root, game);
    for (target, sub) in &targets {
        if is_native_mscoree(target) {
            continue;
        }
        for src_pfx in &sources {
            let src = src_pfx.join("drive_c/windows").join(sub).join("mscoree.dll");
            if is_native_mscoree(&src) {
                if std::fs::symlink_metadata(target).is_ok() {
                    let _ = std::fs::remove_file(target);
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                if std::fs::copy(&src, target).is_ok() {
                    break;
                }
            }
        }
        if !is_native_mscoree(target) {
            anyhow::bail!(
                "prérequis .NET de WeMod incomplet : mscoree.dll natif absent dans {} \
                 (préfixe {}) — aucune copie trouvée dans les autres préfixes. \
                 Réinstallez .NET 4.8 dans ce préfixe (wemod/ndp48-x86-x64-allos-enu.exe) \
                 ou copiez-y mscoree.dll depuis un préfixe sain.",
                target.display(),
                pfx.display()
            );
        }
    }
    Ok(())
}

/// Dossier de connexion WeMod PARTAGÉ par toutes les racines de données
/// (installation ~/.copy_launcher, dist portable copy_launcher-dist/, dossier
/// personnalisé) : une session WeMod ne doit pas être perdue quand on change
/// de dossier de données. Situé à côté de config.json, donc hors racine
/// (comme les préférences). Repli : <racine>/wemod/login.
pub fn login_dir() -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join("wemod_login"))
}

fn login_root(root: &crate::config::AppRoot) -> PathBuf {
    login_dir().unwrap_or_else(|| wemod_root(root).join("login"))
}

/// Vrai si le dossier contient un état WeMod (base locale ou init.json).
fn login_has_state(dir: &Path) -> bool {
    dir.join("Local Storage/leveldb").is_dir() || dir.join("App/init.json").is_file()
}

/// Fraîcheur d'un dossier de login = dernière écriture de l'état WeMod
/// (fichiers de « Local Storage/leveldb », à défaut App/init.json).
fn login_freshness(dir: &Path) -> Option<std::time::SystemTime> {
    let mut best: Option<std::time::SystemTime> = None;
    let mut bump = |t: std::time::SystemTime| {
        if best.map(|b| t > b).unwrap_or(true) {
            best = Some(t);
        }
    };
    for entry in ["Local Storage/leveldb", "App/init.json"] {
        let p = dir.join(entry);
        let Ok(md) = std::fs::metadata(&p) else { continue };
        if md.is_file() {
            if let Ok(t) = md.modified() {
                bump(t);
            }
        } else if let Ok(rd) = std::fs::read_dir(&p) {
            for e in rd.flatten() {
                if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                    bump(t);
                }
            }
        }
    }
    best
}

/// Prépare le dossier de login partagé. S'il n'a pas encore d'état, il est
/// amorcé avec la session la plus récente trouvée sur la machine : ancien
/// `<racine>/wemod/login`, autres racines copy_launcher (défaut
/// ~/.copy_launcher, ~/.local/share/copy_launcher, dossiers copy_launcher*
/// voisins, ex. ~/Téléchargements/copy_launcher-dist), puis
/// ~/wemod-launcher/wemod_data/wemod_login. On ne recopie jamais par-dessus
/// une session existante.
pub fn ensure_login_dir(root: &crate::config::AppRoot) -> Result<PathBuf> {
    let central = login_root(root);
    if login_has_state(&central) {
        return Ok(central);
    }
    let mut cands: Vec<PathBuf> = Vec::new();
    {
        let mut add = |p: PathBuf| {
            if p != central && login_has_state(&p) && !cands.contains(&p) {
                cands.push(p);
            }
        };
        add(wemod_root(root).join("login"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            add(home.join(".copy_launcher/wemod/login"));
            add(home.join(".local/share/copy_launcher/wemod/login"));
            add(home.join("wemod-launcher/wemod_data/wemod_login"));
            // distributions portables voisines (~/Téléchargements/copy_launcher-dist…)
            if let Ok(rd) = std::fs::read_dir(&home) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') || !e.path().is_dir() {
                        continue;
                    }
                    if let Ok(sub) = std::fs::read_dir(e.path()) {
                        for s in sub.flatten() {
                            if s.file_name().to_string_lossy().starts_with("copy_launcher") {
                                add(s.path().join("wemod/login"));
                            }
                        }
                    }
                }
            }
        }
    }
    match cands.into_iter().max_by_key(|p| login_freshness(p)) {
        Some(best) => {
            if let Some(parent) = central.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let tmp = central.with_file_name(format!(".wemod_login_tmp_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            copy_dir(&best, &tmp)
                .with_context(|| format!("copie de la session WeMod {}", best.display()))?;
            if central.exists() {
                let _ = std::fs::remove_dir_all(&central);
            }
            std::fs::rename(&tmp, &central)
                .with_context(|| format!("installation de {}", central.display()))?;
        }
        None => {
            std::fs::create_dir_all(&central)?;
        }
    }
    Ok(central)
}

/// Symlink du dossier de login WeMod vers le dossier partagé (comme
/// wemod-launcher : le login est partagé entre tous les jeux) :
/// pfx/drive_c/users/<u>/AppData/Roaming/WeMod -> dossier partagé (login_dir)
fn ensure_login_link(root: &crate::config::AppRoot, prefix_dir: &Path) -> Result<()> {
    let users = prefix_dir.join("compatdata/pfx/drive_c/users");
    let central = ensure_login_dir(root).unwrap_or_else(|_| login_root(root));
    std::fs::create_dir_all(&central)?;
    let Ok(rd) = std::fs::read_dir(&users) else {
        return Ok(());
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("Public") {
            continue;
        }
        let roaming = e.path().join("AppData/Roaming");
        if !roaming.is_dir() {
            continue;
        }
        let link = roaming.join("WeMod");
        let is_link = std::fs::symlink_metadata(&link)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if is_link {
            let ok = std::fs::read_link(&link)
                .map(|t| t == central)
                .unwrap_or(false);
            if ok {
                continue;
            }
            let _ = std::fs::remove_file(&link);
        } else if link.exists() {
            // dossier réel (créé par WeMod avant le lien) : on n'y touche pas
            continue;
        }
        let _ = std::os::unix::fs::symlink(&central, &link);
    }
    Ok(())
}

fn curl_text(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args(["-sL", "--fail", "--max-time", "60", url])
        .output()
        .context("curl (métadonnées WeMod)")?;
    if !out.status.success() {
        anyhow::bail!("curl a échoué sur {}", url);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn curl_to(url: &str, dest: &Path) -> Result<()> {
    let out = Command::new("curl")
        .args(["-sL", "--fail", "--max-time", "900", "-o"])
        .arg(dest)
        .arg(url)
        .output()
        .context("curl (téléchargement WeMod)")?;
    if !out.status.success() {
        anyhow::bail!(
            "curl a échoué sur {} : {}",
            url,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Extrait `(url, taille_en_octets)` depuis le manifeste Squirrel `RELEASES`
/// (`<sha1> <url> <taille>`). Privilégie un paquet `-full.nupkg` si plusieurs
/// lignes sont présentes.
fn parse_releases_entry(rel: &str) -> Option<(String, Option<u64>)> {
    let mut fallback: Option<(String, Option<u64>)> = None;
    for raw_line in rel.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(url_idx) = tokens.iter().position(|t| t.starts_with("http")) else {
            continue;
        };
        let url = tokens[url_idx].to_string();
        let size = tokens
            .iter()
            .skip(url_idx + 1)
            .find_map(|t| t.parse::<u64>().ok());
        if url.contains("-full.nupkg") {
            return Some((url, size));
        }
        if fallback.is_none() {
            fallback = Some((url, size));
        }
    }
    fallback
}

fn curl_to_with_progress(
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    tx: &std::sync::mpsc::Sender<WemodInstallEvent>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    let _ = std::fs::remove_file(dest);
    let mut child = Command::new("curl")
        .args(["-fL", "-sS", "--connect-timeout", "15", "--max-time", "900", "-o"])
        .arg(dest)
        .arg(url)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("impossible de lancer curl pour télécharger WeMod")?;

    loop {
        if is_cancelled(cancel) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(dest);
            anyhow::bail!("Installation annulée.");
        }

        let downloaded = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        match expected_size.filter(|&tot| tot > 0) {
            Some(total) => {
                let raw = (downloaded as f64 / total as f64).clamp(0.0, 1.0);
                // Réserve 2..82 % de la barre globale au téléchargement (~260 Mo)
                let bar_frac = 0.02 + raw * 0.80;
                emit_progress(
                    tx,
                    "Téléchargement de l'archive WeMod…",
                    Some(bar_frac),
                    format!(
                        "{:.1} Mo / {:.1} Mo",
                        downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0
                    ),
                );
            }
            None => {
                emit_progress(
                    tx,
                    "Téléchargement de l'archive WeMod…",
                    None,
                    format!("{:.1} Mo téléchargés", downloaded as f64 / 1_048_576.0),
                );
            }
        }

        match child.try_wait().context("erreur suivi processus curl")? {
            Some(status) => {
                if !status.success() {
                    let mut err = String::new();
                    if let Some(mut se) = child.stderr.take() {
                        use std::io::Read;
                        let _ = se.read_to_string(&mut err);
                    }
                    let _ = std::fs::remove_file(dest);
                    let detail = err.trim();
                    if detail.is_empty() {
                        anyhow::bail!("curl a échoué sur {} ({})", url, status);
                    } else {
                        anyhow::bail!("curl a échoué sur {} : {}", url, detail);
                    }
                }
                break;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    Ok(())
}

/// Télécharge la dernière release officielle (fichier RELEASES : "<sha1> <url> <taille>")
/// et extrait lib/netXX/* vers wemod_bin/ (même logique que le paquet scoop).
fn download_latest(
    dir: &Path,
    tx: &std::sync::mpsc::Sender<WemodInstallEvent>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    emit_progress(
        tx,
        "Récupération des informations de version WeMod…",
        Some(0.02),
        "Connexion à api.wemod.com…",
    );
    let rel = curl_text("https://api.wemod.com/client/channels/stable/RELEASES")?;
    if is_cancelled(cancel) {
        anyhow::bail!("Installation annulée.");
    }
    let (url, expected_size) =
        parse_releases_entry(&rel).context("URL de téléchargement WeMod introuvable (RELEASES)")?;
    let nupkg = dir.join("WeMod.nupkg");
    curl_to_with_progress(&url, &nupkg, expected_size, tx, cancel)?;

    let tmp = dir.join(".extract");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;

    let mut unzip_child = Command::new("unzip")
        .args(["-q", "-o"])
        .arg(&nupkg)
        .arg("lib/*")
        .arg("-d")
        .arg(&tmp)
        .spawn()
        .context("unzip (WeMod)")?;

    let t0 = std::time::Instant::now();
    loop {
        if is_cancelled(cancel) {
            let _ = unzip_child.kill();
            let _ = unzip_child.wait();
            let _ = std::fs::remove_dir_all(&tmp);
            let _ = std::fs::remove_file(&nupkg);
            anyhow::bail!("Installation annulée.");
        }
        let elapsed = t0.elapsed().as_secs_f64();
        // Progression fluide 83 % -> 93 % pendant la décompression (~312 Mo)
        let frac = 0.83 + (1.0 - (-elapsed / 3.5).exp()) * 0.10;
        emit_progress(
            tx,
            "Extraction des fichiers de WeMod…",
            Some(frac),
            format!("Décompression de l'archive en cours ({elapsed:.1} s)…"),
        );
        match unzip_child.try_wait().context("suivi processus unzip")? {
            Some(st) => {
                if !st.success() {
                    let _ = std::fs::remove_dir_all(&tmp);
                    let _ = std::fs::remove_file(&nupkg);
                    anyhow::bail!("unzip a échoué sur {}", nupkg.display());
                }
                break;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }

    let lib = tmp.join("lib");
    let sub = std::fs::read_dir(&lib)?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_dir())
        .context("structure inattendue du paquet WeMod (lib/)")?;
    let bin = dir.join("wemod_bin");
    let _ = std::fs::remove_dir_all(&bin);
    std::fs::rename(&sub, &bin).context("déplacement de wemod_bin")?;
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::remove_file(&nupkg);
    Ok(())
}

/// DWriteCore.dll (redistribuable Microsoft) placé à côté de WeMod.exe :
/// le dwrite.dll de Wine plante (EXCEPTION_ACCESS_VIOLATION) et casse le
/// rendu Chromium de WeMod (panneaux vides).
const DWRITECORE_URL: &str =
    "https://api.nuget.org/v3-flatcontainer/microsoft.windowsappsdk.dwrite/2.1.0/microsoft.windowsappsdk.dwrite.2.1.0.nupkg";
const DWRITECORE_MEMBER: &str = "runtimes-framework/win-x64/native/DWriteCore.dll";

fn ensure_dwritecore_with_progress(
    bin: &Path,
    tx: Option<&std::sync::mpsc::Sender<WemodInstallEvent>>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) {
    let target = bin.join("DWriteCore.dll");
    if target.is_file() {
        return;
    }
    let _ = std::fs::create_dir_all(bin);
    let tmp = bin.join(format!(".dwritecore_{}.nupkg.tmp", std::process::id()));
    let Ok(mut child) = Command::new("curl")
        .args(["-sL", "--fail", "--connect-timeout", "8", "--max-time", "30", "-o"])
        .arg(&tmp)
        .arg(DWRITECORE_URL)
        .spawn()
    else {
        let _ = std::fs::remove_file(&tmp);
        return;
    };

    let t0 = std::time::Instant::now();
    loop {
        if cancel.is_some_and(is_cancelled) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        if let Some(t) = tx {
            let elapsed = t0.elapsed().as_secs_f64();
            let frac = 0.94 + (1.0 - (-elapsed / 2.0).exp()) * 0.05;
            emit_progress(
                t,
                "Installation du composant graphique DWriteCore.dll…",
                Some(frac),
                "Correctif de rendu DirectWrite pour Wine / Proton",
            );
        }
        match child.try_wait() {
            Ok(Some(st)) => {
                if !st.success() {
                    let _ = std::fs::remove_file(&tmp);
                    return;
                }
                break;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(_) => {
                let _ = std::fs::remove_file(&tmp);
                return;
            }
        }
    }

    if let Ok(out) = Command::new("unzip")
        .arg("-p")
        .arg(&tmp)
        .arg(DWRITECORE_MEMBER)
        .output()
        && out.status.success()
        && !out.stdout.is_empty()
    {
        let _ = std::fs::write(&target, &out.stdout);
    }
    let _ = std::fs::remove_file(&tmp);
}

/// Copie récursive (remplace les fichiers existants).
fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)
        .with_context(|| format!("lecture de {}", src.display()))?
        .flatten()
    {
        let from = e.path();
        let to = dst.join(e.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else if std::fs::copy(&from, &to).is_err() {
            // fichier illisible : on continue la copie
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_releases_entry;

    #[test]
    fn parses_releases_with_bom_and_prefers_full_nupkg() {
        let sample = "\u{feff}AAA111 https://storage-cdn.wemod.com/app/releases/stable/Wand-12.81.0-delta.nupkg 14200000\n\
                      F7084F https://storage-cdn.wemod.com/app/releases/stable/Wand-12.82.0-full.nupkg 273225028\n";
        let (url, size) = parse_releases_entry(sample).expect("entry");
        assert_eq!(
            url,
            "https://storage-cdn.wemod.com/app/releases/stable/Wand-12.82.0-full.nupkg"
        );
        assert_eq!(size, Some(273_225_028));
    }
}
