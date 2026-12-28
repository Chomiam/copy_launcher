// ============================================================================
// wemod/launch.rs — lancement coordonné de WeMod puis du jeu dans le même
//   préfixe Proton, et fermeture différée de WeMod à l'arrêt du jeu.
// ============================================================================

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};

use super::dotnet::ensure_prefix_deps;
use super::session::ensure_login_link;
use super::{is_installed, pick_exe};
use crate::config::{AppRoot, Game};

/// Lance WeMod puis le jeu (3 s plus tard) dans le préfixe Proton du jeu.
/// Retourne `(pid_du_jeu, pid_de_wemod)`.
pub fn launch_with_game(
    root: &AppRoot,
    game: &Game,
    proton_choice: Option<&Path>,
) -> Result<(u32, u32)> {
    if !is_installed(root) {
        anyhow::bail!(
            "WeMod n'est pas installé — utilise la bannière « Installer WeMod » ou la fenêtre « Dépendances » pour l'installer"
        );
    }

    let prefix_dir = root.game_prefix(&game.exe);
    if crate::prefix::game_process_running(&prefix_dir, &game.exe) {
        anyhow::bail!(
            "« {} » est déjà lancé — ferme-le (ou bouton « Arrêter ») avant de relancer WeMod.",
            game.name
        );
    }

    std::fs::create_dir_all(&prefix_dir).context("création du dossier du préfixe")?;
    crate::prefix::append_log(
        &prefix_dir,
        &format!(
            "\n=== WeMod + {} : préparation du préfixe et lancement ===\n",
            game.name
        ),
    );
    ensure_prefix_deps(root, game, &prefix_dir, proton_choice)?;
    crate::prefix::append_log(&prefix_dir, "=== Préfixe prêt — lancement de WeMod ===\n");
    let _ = ensure_login_link(root, &prefix_dir);

    let wexe = pick_exe(root);
    let wpid = crate::prefix::run_prefixed(&prefix_dir, &wexe, proton_choice, &[])
        .context("lancement de WeMod")?;

    // Laisse Electron initialiser WeMod avant de démarrer l'exécutable du jeu
    std::thread::sleep(Duration::from_secs(3));

    let gpid = crate::prefix::run_prefixed(
        &prefix_dir,
        &game.exe,
        proton_choice,
        &game.launch_args(),
    )
    .with_context(|| format!("lancement de « {} »", game.name))?;

    spawn_session_watcher(prefix_dir, game.exe.clone(), wpid);
    Ok((gpid, wpid))
}

/// Surveille la fin réelle du processus du jeu dans `prefix_dir`, laisse 6 s à
/// WeMod pour persister son `Local Storage`, puis ferme WeMod si aucune nouvelle
/// session n'a été relancée entre-temps sur ce préfixe.
fn spawn_session_watcher(prefix_dir: PathBuf, game_exe: PathBuf, wpid: u32) {
    let launch_gen = next_launch_generation(&prefix_dir);
    std::thread::spawn(move || {
        let mut appeared = false;
        for _ in 0..60 {
            if crate::prefix::game_process_running(&prefix_dir, &game_exe) {
                appeared = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(1500));
        }
        if appeared {
            while crate::prefix::game_process_running(&prefix_dir, &game_exe) {
                std::thread::sleep(Duration::from_millis(1500));
            }
        }
        std::thread::sleep(Duration::from_secs(6));
        if !is_latest_launch(&prefix_dir, launch_gen) {
            return;
        }
        crate::prefix::stop_in_prefix(&prefix_dir, Some("wemod_bin"));
        crate::prefix::stop(wpid);
    });
}

fn launch_generations() -> &'static Mutex<HashMap<PathBuf, u64>> {
    static MAP: OnceLock<Mutex<HashMap<PathBuf, u64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_launch_generation(prefix_dir: &Path) -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let g = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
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

#[cfg(test)]
mod tests {
    use super::{is_latest_launch, next_launch_generation};
    use std::path::Path;

    #[test]
    fn newer_launch_generation_supersedes_previous_session() {
        let p = Path::new("/tmp/copy_launcher_test_pfx_gen");
        let g1 = next_launch_generation(p);
        assert!(is_latest_launch(p, g1));
        let g2 = next_launch_generation(p);
        assert!(!is_latest_launch(p, g1));
        assert!(is_latest_launch(p, g2));
    }
}
