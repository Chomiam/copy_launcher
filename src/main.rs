mod config;
mod deps;
mod library;
mod metadata;
mod prefix;
mod sync;
mod trainer;
mod ui;
mod ui_grid;
mod ui_metadata;
mod ui_update;
mod ui_wemod;
mod update;
mod wemod;

use anyhow::{Context, Result};
use std::path::PathBuf;

fn main() -> Result<()> {
    // 1. Répertoire du programme (déterminé depuis l'exe ou COPY_LAUNCHER_HOME)
    let root = config::AppRoot::detect()?;
    root.ensure_dirs()?;
    // Session WeMod partagée entre toutes les racines de données : migration
    // (amorçage) au démarrage — sans effet une fois en place.
    let _ = wemod::ensure_login_dir(&root);

    // 2. Chargement / création de la liste des jeux
    let mut games = config::GameList::load(&root)?;

    // 2. Commandes CLI (diagnostic / lancement direct) — elles ne prennent pas
    //    le verrou d'instance : seule l'interface graphique est unique.
    if let Some(args) = cli_args() {
        match args.as_str() {
            "--help" | "-h" => {
                println!(
                    "Copy Launcher {}\n\nUsage:\n  copy_launcher            ouvre l'interface GTK\n  copy_launcher --check-deps   vérifie les dépendances (distribution détectée)\n  copy_launcher --scan         liste les jeux trouvés dans Steam/Heroic/Faugus\n  copy_launcher --sync-check <exe>  diagnostic synchro sauvegardes Steam ↔ lanceur\n  copy_launcher --find-trainer <nom>  liste les pages FLiNG d'un jeu\n  copy_launcher --install-deps installe les dépendances manquantes\n  copy_launcher --data-root    affiche le dossier de données courant (données, préfixes, trainers)\n  copy_launcher --move-data-root <dossier>  déplace les données vers un autre dossier et l'enregistre\n  copy_launcher --check-update   vérifie s'il existe une nouvelle version sur GitHub\n  copy_launcher <game.exe>    lance directement un jeu avec son préfixe dédié\n\nDossier de données par défaut : ~/.copy_launcher (dossier caché du dossier personnel).\nIl se change dans l'interface (bouton « 📁 Données ») ou via --move-data-root ;\nCOPY_LAUNCHER_HOME=<chemin> force la racine (prioritaire).",
                    config::VERSION
                );
                return Ok(());
            }
            "--data-root" => {
                println!("Dossier de données : {}", root.0.display());
                if let Some(p) = config::settings_file() {
                    println!(
                        "Préférences        : {}{}",
                        p.display(),
                        if p.exists() { " (dossier personnalisé enregistré)" } else { " (aucune — détection auto)" }
                    );
                }
                println!(
                    "COPY_LAUNCHER_HOME : {}",
                    std::env::var("COPY_LAUNCHER_HOME").unwrap_or_else(|_| "(non définie)".into())
                );
                return Ok(());
            }
            "--move-data-root" => {
                let dest = std::env::args().nth(2).unwrap_or_default();
                if dest.trim().is_empty() {
                    anyhow::bail!("Usage : copy_launcher --move-data-root <nouveau/dossier>");
                }
                let dest_path = expand_tilde(dest.trim());
                let moved = root.relocate(&dest_path, true)?;
                if moved.is_empty() {
                    println!("Dossier de données enregistré : {}", dest_path.display());
                } else {
                    println!("Déplacé vers {} : {}", dest_path.display(), moved.join(", "));
                }
                println!("Redémarre Copy Launcher pour utiliser le nouveau dossier.");
                return Ok(());
            }
            "--check-update" => {
                match update::check(config::VERSION) {
                    Ok(Some(u)) => {
                        println!(
                            "Nouvelle version disponible : {} (actuelle : {})\n{}",
                            u.latest, u.current, u.url
                        );
                    }
                    Ok(None) => {
                        println!("Copy Launcher {} est à jour.", config::VERSION);
                    }
                    Err(e) => {
                        anyhow::bail!("Vérification de version impossible : {e:#}");
                    }
                }
                return Ok(());
            }
            "--check-deps" => {
                let report = deps::check_all();
                println!("{}", report.render());
                return Ok(());
            }
            "--scan" => {
                // diagnostic : jeux détectés dans Steam / Heroic / Faugus
                let found = library::scan_all();
                if found.is_empty() {
                    println!("Aucun jeu trouvé dans Steam, Heroic ou Faugus.");
                }
                for g in &found {
                    println!("[{}] {}\n    {}", g.source, g.name, g.exe.display());
                }
                println!("{} jeu(x) trouvé(s).", found.len());
                return Ok(());
            }
            "--sync-check" => {
                // diagnostic : synchro des sauvegardes d'un jeu avec Steam
                let exe = PathBuf::from(std::env::args().nth(2).unwrap_or_default());
                if exe.as_os_str().is_empty() {
                    anyhow::bail!("Usage : copy_launcher --sync-check <chemin/du/jeu.exe>");
                }
                match crate::sync::resolve_steam_prefix(&exe) {
                    Some(sp) => println!("Préfixe Steam : {}", sp.display()),
                    None => println!("Aucun préfixe Steam trouvé pour {} (jeu non-Steam ?)", exe.display()),
                }
                let lpfx = crate::sync::effective_pfx(&root.game_prefix(&exe));
                println!("Préfixe lanceur : {}", lpfx.display());
                let folders = crate::sync::detect_save_folders(&lpfx);
                if folders.is_empty() {
                    println!("Aucune sauvegarde détectée automatiquement (sélecteur manuel ou PCGamingWiki).");
                } else {
                    println!("Sauvegardes détectées (lanceur) :");
                    for f in &folders { println!("    {}", f); }
                }
                return Ok(());
            }
            "--find-trainer" => {
                // diagnostic : pages FLiNG trouvées pour un titre
                let title = std::env::args().nth(2).unwrap_or_default();
                if title.trim().is_empty() {
                    anyhow::bail!("Usage : copy_launcher --find-trainer <nom du jeu>");
                }
                let pages = trainer::find_pages(title.trim());
                if pages.is_empty() {
                    println!("Aucune page FLiNG trouvée.");
                }
                for p in &pages {
                    println!("{}\n    {}", trainer::page_title(p), p);
                }
                println!("{} page(s) trouvée(s).", pages.len());
                return Ok(());
            }
            "--install-deps" => {
                let distro = deps::detect_distro()?;
                let missing = deps::missing_packages(&distro);
                if missing.is_empty() {
                    println!("Toutes les dépendances sont déjà présentes.");
                    return Ok(());
                }
                deps::install_packages(&distro, &missing)?;
                println!("Dépendances installées via {}.", distro.package_manager().install_cmd());
                return Ok(());
            }
            other => {
                // lancement direct d'un jeu
                let exe = PathBuf::from(other);
                if !exe.exists() {
                    anyhow::bail!("Fichier introuvable : {}", exe.display());
                }
                // Jeu Steam sans client lancé → risque de blocage avant le menu
                // principal (l'init SteamAPI attend le client) : on prévient,
                // sans bloquer le lancement.
                if prefix::is_steam_game(&exe) && !prefix::steam_client_running() {
                    eprintln!(
                        "⚠ « {} » est un jeu Steam et le client Steam n'est pas \
lancé : le jeu peut se bloquer avant le menu principal (clavier et manette \
sans effet).",
                        exe.display()
                    );
                }
                games.upsert(&exe, &root)?;
                // options enregistrées pour ce jeu (Proton forcé, synchro,
                // options de lancement) plutôt que les valeurs par défaut
                let game = games
                    .games
                    .iter()
                    .find(|g| g.exe == exe)
                    .cloned()
                    .unwrap_or_else(|| config::Game::new(exe));
                let _pid = prefix::launch(&root, &game)
                    .context("Lancement du jeu")?;
                println!("Jeu lancé (pid {})", _pid);
                if let Some(tpid) = trainer::spawn_trainer(&root, &game, None) {
                    println!("Trainer FLiNG lancé (pid {}) — flingtrainer.us", tpid);
                }
                return Ok(());
            }
        }
    }

    // 3. Interface graphique GTK (gtk-rs) — une seule session à la fois.
    //    Verrou fichier (flock) partagé par tous les lancements de l'utilisateur :
    //    si une instance tourne déjà, on refuse la seconde session.
    match try_single_instance_lock() {
        Some(_lock) => {
            if let Err(e) = ui::run(root) {
                eprintln!("Interface graphique : {e}");
            }
        }
        None => {
            eprintln!("Copy Launcher est déjà lancé — une seule instance à la fois.");
            // Message visible quand le programme est relancé sans terminal
            // (bureau, icône) : petite fenêtre avec un bouton OK.
            show_already_running_popup();
        }
    }
    Ok(())
}

/// Fenêtre modale « déjà lancé » avec un bouton OK : sans terminal (lancement
/// depuis le bureau) le message stderr ne serait pas visible.
fn show_already_running_popup() {
    use gtk4::prelude::*;
    if gtk4::init().is_err() {
        return;
    }
    let win = gtk4::Window::builder()
        .title("Copy Launcher")
        .default_width(420)
        .resizable(false)
        .build();
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);
    vbox.set_margin_top(20);
    vbox.set_margin_bottom(20);
    let msg = gtk4::Label::new(Some(
        "Copy Launcher est déjà lancé — une seule instance à la fois.",
    ));
    msg.set_wrap(true);
    msg.set_justify(gtk4::Justification::Center);
    let ok = gtk4::Button::with_label("OK");
    ok.set_halign(gtk4::Align::Center);
    ok.set_size_request(90, -1);
    ok.connect_clicked({
        let w = win.clone();
        move |_| {
            w.close();
        }
    });
    vbox.append(&msg);
    vbox.append(&ok);
    win.set_child(Some(&vbox));

    let ml = gtk4::glib::MainLoop::new(None, false);
    let ml2 = ml.clone();
    win.connect_close_request(move |_| {
        ml2.quit();
        gtk4::glib::Propagation::Proceed
    });
    win.present();
    ml.run();
}

/// Verrou d'instance unique pour l'interface graphique.
/// `Some(file)` = verrou acquis (à garder en vie jusqu'à la fin du programme,
/// il est libéré automatiquement à la fermeture du processus) ; `None` = une
/// autre instance est déjà lancée.
fn try_single_instance_lock() -> Option<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join("copy_launcher.lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(&path)
        .ok()?;
    match f.try_lock() {
        Ok(()) => Some(f),
        Err(_) => None,
    }
}

/// arguments en ligne de commande (hors programme)
fn cli_args() -> Option<String> {
    std::env::args().nth(1)
}

/// Développe un « ~ » initial (dossier personnel) dans un chemin saisi.
fn expand_tilde(s: &str) -> PathBuf {
    if s == "~" {
        return PathBuf::from(std::env::var("HOME").unwrap_or_default());
    }
    if let Some(rest) = s.strip_prefix("~/") {
        return PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest);
    }
    PathBuf::from(s)
}
