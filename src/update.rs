// ============================================================================
// update.rs — vérification d'une nouvelle version sur GitHub
//   Interroge l'API GitHub (dernière release de papycopy/copy_launcher),
//   compare le tag à la version compilée (config::VERSION) et renvoie l'URL
//   de la release si une version plus récente existe.
// ============================================================================

use anyhow::{Context, Result};
use serde::Deserialize;
use std::process::Command;

pub const REPO: &str = "papycopy/copy_launcher";
const API_URL: &str = "https://api.github.com/repos/papycopy/copy_launcher/releases/latest";

/// Résultat d'une vérification : `None` = déjà à jour (ou aucune release).
#[derive(Debug, Clone)]
pub struct Update {
    pub current: String,
    pub latest: String,
    pub url: String,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    html_url: Option<String>,
}

/// Dernière release publiée sur GitHub (tag sans « v » initial).
pub fn fetch_latest_release() -> Result<(String, String)> {
    let out = Command::new("curl")
        .args([
            "-sfL",
            "--max-time",
            "10",
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            "copy_launcher",
            API_URL,
        ])
        .output()
        .context("curl (vérification de version)")?;
    if !out.status.success() {
        anyhow::bail!(
            "GitHub injoignable (curl : {})",
            out.status.code().unwrap_or(-1)
        );
    }
    let rel: Release = serde_json::from_slice(&out.stdout)
        .context("réponse GitHub illisible")?;
    let latest = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let url = rel
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| format!("https://github.com/{}/releases/latest", REPO));
    Ok((latest, url))
}

/// Vérifie si une version plus récente que `current` est publiée.
pub fn check(current: &str) -> Result<Option<Update>> {
    let (latest, url) = fetch_latest_release()?;
    if latest.is_empty() || !is_newer(&latest, current) {
        return Ok(None);
    }
    Ok(Some(Update { current: current.to_string(), latest, url }))
}

/// Compare deux versions « majeure.mineure.patch » (préfixe « v » toléré,
/// suffixe pré-release ignoré : 1.2.0-beta < 1.2.0).
pub fn is_newer(latest: &str, current: &str) -> bool {
    fn parts(v: &str) -> (Vec<u64>, bool) {
        let s = v.trim().trim_start_matches(['v', 'V']);
        let core = s.split(['-', '+']).next().unwrap_or("");
        let prerelease = s.contains('-');
        let nums = core
            .split('.')
            .map(|p| p.trim().parse::<u64>().unwrap_or(0))
            .collect();
        (nums, prerelease)
    }
    let (a, a_pre) = parts(latest);
    let (b, b_pre) = parts(current);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    // mêmes numéros : une release stable est plus récente qu'une pré-release
    b_pre && !a_pre
}
