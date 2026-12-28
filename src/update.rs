// ============================================================================
// update.rs — vérification, téléchargement et installation des mises à jour
//   Interroge l'API GitHub (dernière release de papycopy/copy_launcher),
//   récupère les notes de version et les paquets publiés (.deb, .rpm, .eopkg),
//   détecte le mode d'installation (paquet système ou binaire local),
//   télécharge avec suivi de progression réel, installe et prépare la relance.
// ============================================================================

use anyhow::{Context, Result};
use serde::Deserialize;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const REPO: &str = "papycopy/copy_launcher";
const API_URL: &str = "https://api.github.com/repos/papycopy/copy_launcher/releases/latest";

/// Asset téléchargeable rattaché à une release GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    /// Empreinte fournie par l'API GitHub Releases (ex. `"sha256:..."`).
    #[serde(default)]
    pub digest: Option<String>,
}

/// Informations complètes sur une mise à jour disponible.
#[derive(Debug, Clone)]
pub struct Update {
    pub current: String,
    pub latest: String,
    pub url: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub assets: Vec<ReleaseAsset>,
}

/// Mode d'installation détecté pour l'instance en cours d'exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMode {
    /// Paquet système Debian / Ubuntu / Mint / Zorin (`/usr/bin/copy_launcher`).
    SystemDeb,
    /// Paquet système Fedora / RHEL / openSUSE (`/usr/bin/copy_launcher`).
    SystemRpm,
    /// Paquet système Solus (`/usr/bin/copy_launcher`).
    SystemEopkg,
    /// Exécutable local ou portable (remplacement atomique sans privilèges root).
    LocalBinary(PathBuf),
}

impl InstallMode {
    /// Description lisible affichée dans la fenêtre de mise à jour.
    pub fn describe(&self) -> String {
        match self {
            InstallMode::SystemDeb => {
                "paquet système Debian / Ubuntu (.deb via authentification Polkit)".to_string()
            }
            InstallMode::SystemRpm => {
                "paquet système Fedora / RHEL / openSUSE (.rpm via authentification Polkit)"
                    .to_string()
            }
            InstallMode::SystemEopkg => {
                "paquet système Solus (.eopkg via authentification Polkit)".to_string()
            }
            InstallMode::LocalBinary(path) => {
                format!("mise à jour directe du binaire local ({})", path.display())
            }
        }
    }
}

/// Événements envoyés en continu à l'interface GTK pendant la mise à jour.
#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Progress {
        stage: String,
        fraction: Option<f64>,
        detail: String,
    },
    Finished(Result<String, String>),
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// Analyse le JSON d'une release GitHub et construit un `Update`.
pub fn parse_release_json(raw: &[u8], current: &str) -> Result<Update> {
    let rel: GithubRelease =
        serde_json::from_slice(raw).context("réponse GitHub illisible")?;
    let latest = rel
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let url = rel
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| format!("https://github.com/{}/releases/latest", REPO));
    let notes = rel
        .body
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    let published_at = rel.published_at.filter(|s| !s.trim().is_empty());
    Ok(Update {
        current: current.to_string(),
        latest,
        url,
        notes,
        published_at,
        assets: rel.assets,
    })
}

/// Récupère les métadonnées complètes de la dernière release publiée sur GitHub.
pub fn fetch_latest(current: &str) -> Result<Update> {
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
    parse_release_json(&out.stdout, current)
}

/// Compatibilité : renvoie `(latest, url)` de la dernière release GitHub.
#[allow(dead_code)]
pub fn fetch_latest_release() -> Result<(String, String)> {
    let u = fetch_latest("")?;
    Ok((u.latest, u.url))
}

/// Vérifie si une version plus récente que `current` est publiée sur GitHub.
pub fn check(current: &str) -> Result<Option<Update>> {
    let u = fetch_latest(current)?;
    if u.latest.is_empty() || !is_newer(&u.latest, current) {
        return Ok(None);
    }
    Ok(Some(u))
}

/// Compare deux versions « majeure.mineure.patch[-prérelease] » (préfixe « v »
/// toléré, métadonnées `+build` ignorées ; `1.2.0-beta < 1.2.0`).
pub fn is_newer(latest: &str, current: &str) -> bool {
    fn parse_ver(v: &str) -> (Vec<u64>, Option<&str>) {
        let s = v.trim().trim_start_matches(['v', 'V']);
        let without_build = s.split('+').next().unwrap_or("");
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };
        let nums = core
            .split('.')
            .map(|p| p.trim().parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    }

    if latest.trim().is_empty() {
        return false;
    }
    let (a, a_pre) = parse_ver(latest);
    let (b, b_pre) = parse_ver(current);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    match (a_pre, b_pre) {
        (None, Some(_)) => true,  // version stable > pré-release de même numéro
        (Some(_), None) => false, // pré-release < version stable de même numéro
        (Some(pa), Some(pb)) => pa > pb,
        (None, None) => false,
    }
}

/// Résout le chemin réel de l'exécutable courant en nettoyant le suffixe Linux
/// `" (deleted)"` que `/proc/self/exe` ajoute après un remplacement sur disque.
pub fn resolve_current_exe() -> Result<PathBuf> {
    let raw = std::env::current_exe().context("binaire courant introuvable")?;
    if raw.exists() {
        return Ok(raw);
    }
    let lossy = raw.to_string_lossy();
    if let Some(stripped) = lossy.strip_suffix(" (deleted)") {
        let clean = PathBuf::from(stripped);
        if clean.exists() {
            return Ok(clean);
        }
    }
    Ok(raw)
}

/// Détecte automatiquement si Copy Launcher est installé via un paquet système
/// (`/usr/bin/copy_launcher`) ou lancé depuis un binaire local / portable.
pub fn detect_install_mode() -> InstallMode {
    let exe = match resolve_current_exe() {
        Ok(p) => p.canonicalize().unwrap_or(p),
        Err(_) => return InstallMode::LocalBinary(PathBuf::from("copy_launcher")),
    };

    if exe == Path::new("/usr/bin/copy_launcher") || exe == Path::new("/bin/copy_launcher") {
        let pm = crate::deps::detect_distro()
            .ok()
            .map(|d| d.effective_package_manager());
        match pm {
            Some(crate::deps::PackageManager::Apt) => return InstallMode::SystemDeb,
            Some(crate::deps::PackageManager::Dnf | crate::deps::PackageManager::Zypper) => {
                return InstallMode::SystemRpm;
            }
            Some(crate::deps::PackageManager::Eopkg) => return InstallMode::SystemEopkg,
            _ => {
                if crate::deps::have("eopkg") {
                    return InstallMode::SystemEopkg;
                } else if crate::deps::have("dnf") || crate::deps::have("zypper") {
                    return InstallMode::SystemRpm;
                } else if crate::deps::have("apt-get") || crate::deps::have("dpkg") {
                    return InstallMode::SystemDeb;
                }
            }
        }
    }

    InstallMode::LocalBinary(exe)
}

/// Sélectionne le `ReleaseAsset` approprié dans `update.assets` selon le mode
/// d'installation, avec repli sur l'URL conventionnelle de `build_pkg.py`.
pub fn select_asset(update: &Update, mode: &InstallMode) -> ReleaseAsset {
    let v = &update.latest;
    let dl_base = format!("https://github.com/{}/releases/download/v{}", REPO, v);

    let find_deb = || -> Option<ReleaseAsset> {
        update
            .assets
            .iter()
            .find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".deb") && (low.contains("amd64") || low.contains("x86_64"))
            })
            .or_else(|| {
                update
                    .assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".deb"))
            })
            .cloned()
    };

    let fallback_deb = || {
        let name = format!("copy_launcher_{v}-1_amd64.deb");
        ReleaseAsset {
            browser_download_url: format!("{dl_base}/{name}"),
            name,
            size: 0,
            digest: None,
        }
    };

    match mode {
        InstallMode::SystemDeb => find_deb().unwrap_or_else(fallback_deb),
        InstallMode::SystemRpm => update
            .assets
            .iter()
            .filter(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".rpm") && !low.ends_with(".src.rpm")
            })
            .find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.contains("x86_64") || low.contains("amd64")
            })
            .or_else(|| {
                update.assets.iter().find(|a| {
                    let low = a.name.to_ascii_lowercase();
                    low.ends_with(".rpm") && !low.ends_with(".src.rpm")
                })
            })
            .cloned()
            .unwrap_or_else(|| {
                let name = format!("copy_launcher-{v}-1.x86_64.rpm");
                ReleaseAsset {
                    browser_download_url: format!("{dl_base}/{name}"),
                    name,
                    size: 0,
                    digest: None,
                }
            }),
        InstallMode::SystemEopkg => update
            .assets
            .iter()
            .find(|a| {
                let low = a.name.to_ascii_lowercase();
                low.ends_with(".eopkg") && low.contains("x86_64")
            })
            .or_else(|| {
                update
                    .assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".eopkg"))
            })
            .cloned()
            .unwrap_or_else(|| {
                let name = format!("copy_launcher-{v}-1-1-x86_64.eopkg");
                ReleaseAsset {
                    browser_download_url: format!("{dl_base}/{name}"),
                    name,
                    size: 0,
                    digest: None,
                }
            }),
        InstallMode::LocalBinary(_) => find_deb()
            .or_else(|| {
                update
                    .assets
                    .iter()
                    .find(|a| {
                        let low = a.name.to_ascii_lowercase();
                        low.ends_with(".tar.xz")
                            || low.ends_with(".tar.gz")
                            || low.ends_with(".tgz")
                            || low.ends_with("-x86_64")
                    })
                    .cloned()
            })
            .unwrap_or_else(fallback_deb),
    }
}

/// Commandes manuelles de secours (affichées dans l'encadré repliable).
pub fn manual_commands(update: &Update) -> [(&'static str, String); 3] {
    let deb = select_asset(update, &InstallMode::SystemDeb);
    let eopkg = select_asset(update, &InstallMode::SystemEopkg);
    let rpm = select_asset(update, &InstallMode::SystemRpm);
    [
        (
            "Solus (eopkg)",
            format!("sudo eopkg -y install {}", eopkg.browser_download_url),
        ),
        (
            "Debian / Ubuntu (deb)",
            format!(
                "curl -fsSL -O {}\nsudo apt install ./{}",
                deb.browser_download_url, deb.name
            ),
        ),
        (
            "Fedora / RHEL (rpm)",
            format!("sudo dnf -y install {}", rpm.browser_download_url),
        ),
    ]
}

/// Garde RAII d'un dossier temporaire utilisateur nettoyé automatiquement.
struct TempUpdateDir {
    path: PathBuf,
}

impl TempUpdateDir {
    fn create() -> Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| crate::config::config_dir().map(|d| d.join("tmp")))
            .context("aucun répertoire temporaire utilisateur disponible (XDG_RUNTIME_DIR / HOME)")?;

        std::fs::create_dir_all(&base)
            .with_context(|| format!("création de {}", base.display()))?;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(
            "copy_launcher_upd_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .with_context(|| format!("création du dossier temporaire {}", dir.display()))?;
        }
        #[cfg(not(unix))]
        {
            std::fs::create_dir(&dir)
                .with_context(|| format!("création du dossier temporaire {}", dir.display()))?;
        }

        Ok(TempUpdateDir { path: dir })
    }
}

impl Drop for TempUpdateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn format_progress_sizes(done: u64, total: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if total > 0 {
        let pct = ((done as f64 / total as f64).clamp(0.0, 1.0) * 100.0).round() as u64;
        if total >= 100 * 1024 {
            format!(
                "{:.1} Mo / {:.1} Mo ({} %)",
                done as f64 / MIB,
                total as f64 / MIB,
                pct
            )
        } else {
            format!(
                "{:.1} Ko / {:.1} Ko ({} %)",
                done as f64 / KIB,
                total as f64 / KIB,
                pct
            )
        }
    } else if done >= 100 * 1024 {
        format!("{:.1} Mo téléchargés…", done as f64 / MIB)
    } else {
        format!("{:.0} Ko téléchargés…", done as f64 / KIB)
    }
}

/// Télécharge `asset` vers `dest` via `curl -fL` tout en surveillant la taille
/// réelle du fichier sur disque toutes les ~100 ms.
fn download_asset(
    asset: &ReleaseAsset,
    dest: &Path,
    tx: &Sender<UpdateEvent>,
) -> Result<()> {
    let dest_str = dest
        .to_str()
        .context("chemin temporaire non UTF-8")?;

    let _ = tx.send(UpdateEvent::Progress {
        stage: format!("Téléchargement de {}…", asset.name),
        fraction: if asset.size > 0 { Some(0.0) } else { None },
        detail: format_progress_sizes(0, asset.size),
    });

    let mut child = Command::new("curl")
        .args([
            "-fL",
            "-sS",
            "--connect-timeout",
            "15",
            "-A",
            "copy_launcher",
            "-o",
            dest_str,
            &asset.browser_download_url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("impossible de lancer curl pour le téléchargement")?;

    loop {
        match child.try_wait().context("attente de curl")? {
            None => {
                let done = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
                let fraction = if asset.size > 0 {
                    Some((done as f64 / asset.size as f64).clamp(0.0, 1.0))
                } else {
                    None
                };
                let _ = tx.send(UpdateEvent::Progress {
                    stage: format!("Téléchargement de {}…", asset.name),
                    fraction,
                    detail: format_progress_sizes(done, asset.size),
                });
                std::thread::sleep(Duration::from_millis(100));
            }
            Some(status) => {
                if !status.success() {
                    let mut err_buf = String::new();
                    if let Some(mut se) = child.stderr.take() {
                        let _ = se.read_to_string(&mut err_buf);
                    }
                    let detail = err_buf.trim();
                    if detail.is_empty() {
                        anyhow::bail!(
                            "le téléchargement a échoué (curl code {})",
                            status.code().unwrap_or(-1)
                        );
                    } else {
                        anyhow::bail!(
                            "le téléchargement a échoué (code {}) : {}",
                            status.code().unwrap_or(-1),
                            detail
                        );
                    }
                }
                break;
            }
        }
    }

    let final_size = std::fs::metadata(dest)
        .context("fichier téléchargé introuvable")?
        .len();
    if final_size == 0 {
        anyhow::bail!("le fichier téléchargé est vide");
    }
    let total = if asset.size > 0 {
        asset.size.max(final_size)
    } else {
        final_size
    };
    let _ = tx.send(UpdateEvent::Progress {
        stage: "Téléchargement terminé".to_string(),
        fraction: Some(1.0),
        detail: format_progress_sizes(total, total),
    });
    Ok(())
}

/// Extrait le membre `data.tar.*` d'une archive Debian `.deb` (format Unix `ar`)
/// en pur Rust, sans dépendre de `dpkg-deb` ni de `binutils`.
fn extract_data_tar_from_deb(deb_path: &Path, out_dir: &Path) -> Result<PathBuf> {
    let mut f = std::fs::File::open(deb_path)
        .with_context(|| format!("ouverture de {}", deb_path.display()))?;
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic)
        .context("archive .deb trop courte")?;
    if &magic != b"!<arch>\n" {
        anyhow::bail!("en-tête d'archive .deb (ar) invalide");
    }

    loop {
        let mut hdr = [0u8; 60];
        match f.read_exact(&mut hdr) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e).context("lecture d'en-tête ar"),
        }
        if &hdr[58..60] != b"`\n" {
            anyhow::bail!("archive .deb corrompue (marqueur d'entrée ar invalide)");
        }
        let raw_name = std::str::from_utf8(&hdr[0..16])
            .unwrap_or("")
            .trim()
            .trim_end_matches('/');
        let size_str = std::str::from_utf8(&hdr[48..58])
            .context("taille de membre ar non UTF-8")?
            .trim();
        let size: u64 = size_str
            .parse()
            .with_context(|| format!("taille de membre ar invalide : {size_str}"))?;

        if raw_name.starts_with("data.tar") {
            let safe_name = Path::new(raw_name)
                .file_name()
                .context("nom de membre data.tar invalide")?;
            let out_tar = out_dir.join(safe_name);
            let mut out = std::fs::File::create(&out_tar)
                .with_context(|| format!("création de {}", out_tar.display()))?;
            let mut limited = (&mut f).take(size);
            std::io::copy(&mut limited, &mut out)
                .context("extraction de data.tar depuis le paquet .deb")?;
            return Ok(out_tar);
        }

        let skip = size + (size % 2);
        f.seek(SeekFrom::Current(skip as i64))
            .context("déplacement dans l'archive .deb")?;
    }

    anyhow::bail!("aucun membre data.tar* trouvé dans le paquet .deb")
}

/// Décompresse une archive `tar` dans `dest_dir` via `tar` (ou `bsdtar`).
fn unpack_tar_archive(tar_path: &Path, dest_dir: &Path) -> Result<()> {
    for tool in ["tar", "bsdtar"] {
        if !crate::deps::have(tool) {
            continue;
        }
        let out = Command::new(tool)
            .arg("-xf")
            .arg(tar_path)
            .arg("-C")
            .arg(dest_dir)
            .output()
            .with_context(|| format!("exécution de {tool}"))?;
        if out.status.success() {
            return Ok(());
        }
    }
    anyhow::bail!(
        "impossible de décompresser {} (tar / xz requis)",
        tar_path.display()
    )
}

/// Extrait le binaire `copy_launcher` depuis un paquet `.deb`, une archive `.tar.*`
/// ou un exécutable ELF autonome (`copy_launcher-<version>-x86_64`).
fn extract_binary_payload(pkg_path: &Path, extract_dir: &Path) -> Result<PathBuf> {
    if verify_elf_binary(pkg_path).is_ok() {
        return Ok(pkg_path.to_path_buf());
    }
    let name_low = pkg_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();

    if name_low.ends_with(".deb") {
        let mut unpacked = false;
        if crate::deps::have("dpkg-deb")
            && let Ok(st) = Command::new("dpkg-deb")
                .arg("-x")
                .arg(pkg_path)
                .arg(extract_dir)
                .status()
        {
            unpacked = st.success();
        }
        if !unpacked {
            let data_tar = extract_data_tar_from_deb(pkg_path, extract_dir)?;
            unpack_tar_archive(&data_tar, extract_dir)?;
        }
    } else {
        unpack_tar_archive(pkg_path, extract_dir)?;
    }

    for rel in [
        "usr/bin/copy_launcher",
        "bin/copy_launcher",
        "copy_launcher",
    ] {
        let cand = extract_dir.join(rel);
        if cand.is_file() {
            return Ok(cand);
        }
    }
    anyhow::bail!("binaire usr/bin/copy_launcher introuvable dans l'archive téléchargée")
}

/// Vérifie que le fichier extrait commence bien par l'en-tête exécutable `\x7fELF`.
fn verify_elf_binary(path: &Path) -> Result<()> {
    let mut f = std::fs::File::open(path)
        .with_context(|| format!("ouverture du binaire extrait {}", path.display()))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len < 1024 {
        anyhow::bail!("le binaire extrait est anormalement petit ({len} octets)");
    }
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic)
        .context("lecture de l'en-tête ELF")?;
    if &magic != b"\x7fELF" {
        anyhow::bail!("le fichier extrait n'est pas un exécutable Linux ELF valide");
    }
    Ok(())
}

/// Remplace atomiquement `target_exe` par `extracted_bin` (`chmod 0755` sur un
/// fichier voisin `.new.<pid>` puis `rename`, sans erreur `ETXTBSY` sous Linux).
fn atomic_replace_binary(extracted_bin: &Path, target_exe: &Path) -> Result<()> {
    verify_elf_binary(extracted_bin)?;

    let fname = target_exe
        .file_name()
        .context("chemin d'exécutable cible invalide")?
        .to_string_lossy();
    let staged = target_exe.with_file_name(format!(
        ".{}.new.{}",
        fname,
        std::process::id()
    ));

    std::fs::copy(extracted_bin, &staged).with_context(|| {
        format!(
            "écriture de {} impossible (permissions insuffisantes sur le dossier ?)",
            staged.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)) {
            let _ = std::fs::remove_file(&staged);
            return Err(e).context("application des permissions 0755 sur le nouveau binaire");
        }
    }

    if let Ok(f) = std::fs::File::open(&staged) {
        let _ = f.sync_all();
    }

    if let Err(e) = std::fs::rename(&staged, target_exe) {
        let _ = std::fs::remove_file(&staged);
        return Err(e).with_context(|| {
            format!(
                "remplacement atomique de {} impossible",
                target_exe.display()
            )
        });
    }
    Ok(())
}

/// Exécute une commande d'installation système via `pkexec` (ou `sudo -n` en repli).
fn run_privileged_install(prog: &str, args: &[&str]) -> Result<()> {
    if !crate::deps::have("pkexec") {
        anyhow::bail!(
            "pkexec (Polkit) est introuvable — utilisez les commandes manuelles ci-dessous dans un terminal."
        );
    }

    let out = Command::new("pkexec")
        .arg(prog)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("lancement de pkexec {prog}"))?;

    if out.status.success() {
        return Ok(());
    }

    let code = out.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();

    if code == 126 || code == 127 || stderr.contains("dismissed") || stderr.contains("Not authorized") {
        anyhow::bail!("authentification Polkit annulée — aucune modification n'a été appliquée.");
    }

    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!("code de sortie {code}")
    };
    let last_lines: Vec<&str> = detail.lines().rev().take(4).collect();
    let summary = last_lines.into_iter().rev().collect::<Vec<_>>().join(" — ");
    anyhow::bail!("échec de l'installation via {prog} (code {code}) : {summary}")
}

// ----------------------------------------------------------------------------
// Intégrité cryptographique SHA-256 (FIPS 180-4 en pur Rust, sans crate externe)
// ----------------------------------------------------------------------------

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress_block(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (st, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *st = st.wrapping_add(add);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress_block(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        let mut chunks = data.chunks_exact(64);
        for chunk in &mut chunks {
            let block: &[u8; 64] = chunk.try_into().unwrap();
            Self::compress_block(&mut self.state, block);
        }
        let rem = chunks.remainder();
        self.buf[..rem.len()].copy_from_slice(rem);
        self.buf_len = rem.len();
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            Self::compress_block(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        Self::compress_block(&mut self.state, &self.buf);

        let mut hex = String::with_capacity(64);
        for word in self.state {
            hex.push_str(&format!("{word:08x}"));
        }
        hex
    }
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)
        .with_context(|| format!("ouverture de {} pour contrôle SHA-256", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).context("lecture pour contrôle SHA-256")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

/// Extrait l'empreinte SHA-256 attendue pour `asset_name` depuis le contenu d'un
/// fichier `SHA256SUMS` standard (`<64-hex>  <nom>` ou `<64-hex> *<nom>`).
pub fn parse_sha256sums_for(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut parts = l.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let rest = l[hash.len()..].trim().trim_start_matches('*').trim();
        let fname = Path::new(rest)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(rest);
        if fname == asset_name {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Résout l'empreinte SHA-256 attendue pour `asset` :
/// 1) champ `digest: "sha256:<hex>"` retourné par l'API GitHub Releases ;
/// 2) fichier `SHA256SUMS` (ou `<asset>.sha256`) attaché aux assets de la release.
fn resolve_expected_sha256(update: &Update, asset: &ReleaseAsset) -> Result<Option<String>> {
    if let Some(d) = asset.digest.as_deref()
        && let Some(hex) = d.trim().strip_prefix("sha256:")
    {
        let hex = hex.trim();
        if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(Some(hex.to_ascii_lowercase()));
        }
    }
    let sums_asset = update.assets.iter().find(|a| {
        let low = a.name.to_ascii_lowercase();
        low == "sha256sums"
            || low == "sha256sums.txt"
            || a.name.eq_ignore_ascii_case(&format!("{}.sha256", asset.name))
    });
    let Some(sums) = sums_asset else {
        return Ok(None);
    };
    let out = Command::new("curl")
        .args([
            "-fL",
            "-sS",
            "--max-time",
            "15",
            "-A",
            "copy_launcher",
            &sums.browser_download_url,
        ])
        .output()
        .context("téléchargement de SHA256SUMS")?;
    if !out.status.success() {
        anyhow::bail!(
            "impossible de récupérer {} pour vérifier l'intégrité du paquet",
            sums.name
        );
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    // Supporte aussi un fichier `<asset>.sha256` contenant uniquement les 64 hex
    let trimmed = txt.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Some(trimmed.to_ascii_lowercase()));
    }
    match parse_sha256sums_for(&txt, &asset.name) {
        Some(h) => Ok(Some(h)),
        None => anyhow::bail!(
            "aucune entrée pour « {} » trouvée dans {}",
            asset.name,
            sums.name
        ),
    }
}

/// Vérifie les magic bytes du format de paquet ET l'empreinte SHA-256 (si publiée
/// sur la release via `asset.digest` ou `SHA256SUMS`). Retourne `Ok(true)` si une
/// empreinte cryptographique SHA-256 a été vérifiée avec succès.
fn verify_package_integrity(
    update: &Update,
    asset: &ReleaseAsset,
    pkg_path: &Path,
    tx: &Sender<UpdateEvent>,
) -> Result<bool> {
    let mut head = [0u8; 8];
    let n = std::fs::File::open(pkg_path)
        .and_then(|mut f| f.read(&mut head))
        .context("lecture de l'en-tête du paquet téléchargé")?;
    let low = asset.name.to_ascii_lowercase();
    let magic_ok = if low.ends_with(".deb") {
        n >= 8 && &head == b"!<arch>\n"
    } else if low.ends_with(".rpm") {
        n >= 4 && head[..4] == [0xed, 0xab, 0xee, 0xdb]
    } else if low.ends_with(".eopkg") || low.ends_with(".zip") {
        n >= 4 && &head[..4] == b"PK\x03\x04"
    } else if low.ends_with(".tar.gz") || low.ends_with(".tgz") {
        n >= 2 && head[..2] == [0x1f, 0x8b]
    } else if low.ends_with(".tar.xz") {
        n >= 6 && &head[..6] == b"\xfd7zXZ\x00"
    } else {
        n >= 4 && &head[..4] == b"\x7fELF"
    };
    if !magic_ok {
        anyhow::bail!(
            "le fichier téléchargé ({}) ne correspond pas au format binaire attendu",
            asset.name
        );
    }

    if let Some(expected) = resolve_expected_sha256(update, asset)? {
        let _ = tx.send(UpdateEvent::Progress {
            stage: "Vérification de l'intégrité SHA-256…".to_string(),
            fraction: Some(1.0),
            detail: format!("Contrôle SHA-256 de {}…", asset.name),
        });
        let actual = sha256_file(pkg_path)?;
        if !actual.eq_ignore_ascii_case(&expected) {
            anyhow::bail!(
                "échec du contrôle d'intégrité SHA-256 pour {} (attendu : {}, obtenu : {}) — installation annulée",
                asset.name,
                expected,
                actual
            );
        }
        return Ok(true);
    }
    Ok(false)
}

fn perform_update_inner(
    update: &Update,
    mode: &InstallMode,
    tx: &Sender<UpdateEvent>,
) -> Result<String> {
    let tmp = TempUpdateDir::create()?;
    let asset = select_asset(update, mode);
    let safe_asset_name = Path::new(&asset.name)
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "package.bin".into());
    let pkg_path = tmp.path.join(safe_asset_name);

    // 1. Téléchargement avec suivi réel de la taille sur disque
    download_asset(&asset, &pkg_path, tx)?;

    // 2. Vérification d'intégrité (magic bytes + SHA-256 via digest GitHub ou SHA256SUMS)
    let sha256_verified = verify_package_integrity(update, &asset, &pkg_path, tx)?;

    // 3. Installation selon le mode détecté
    let pkg_str = pkg_path
        .to_str()
        .context("chemin du paquet téléchargé non UTF-8")?;

    match mode {
        InstallMode::SystemDeb => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Installation du paquet .deb (authentification Polkit)…".to_string(),
                fraction: None,
                detail: "En attente de validation…".to_string(),
            });
            if crate::deps::have("apt-get") {
                run_privileged_install(
                    "apt-get",
                    &[
                        "install",
                        "-y",
                        "--reinstall",
                        "--allow-downgrades",
                        "-o",
                        "APT::Sandbox::User=root",
                        pkg_str,
                    ],
                )?;
            } else {
                run_privileged_install("dpkg", &["-i", pkg_str])?;
            }
            Ok(format!(
                "Copy Launcher v{} installé avec succès (.deb).",
                update.latest
            ))
        }
        InstallMode::SystemRpm => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Installation du paquet .rpm (authentification Polkit)…".to_string(),
                fraction: None,
                detail: "En attente de validation…".to_string(),
            });
            if crate::deps::have("dnf") {
                run_privileged_install("dnf", &["install", "-y", pkg_str])?;
            } else if crate::deps::have("zypper") {
                // build_pkg.py génère un RPM non signé GPG : n'autoriser
                // --allow-unsigned-rpm sous openSUSE que si le SHA-256 a été vérifié.
                if !sha256_verified {
                    anyhow::bail!(
                        "installation zypper refusée : aucune empreinte SHA-256 disponible pour vérifier ce paquet RPM non signé."
                    );
                }
                run_privileged_install(
                    "zypper",
                    &["--non-interactive", "install", "--allow-unsigned-rpm", pkg_str],
                )?;
            } else {
                run_privileged_install("rpm", &["-Uvh", "--replacepkgs", pkg_str])?;
            }
            Ok(format!(
                "Copy Launcher v{} installé avec succès (.rpm).",
                update.latest
            ))
        }
        InstallMode::SystemEopkg => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Installation du paquet .eopkg (authentification Polkit)…".to_string(),
                fraction: None,
                detail: "En attente de validation…".to_string(),
            });
            run_privileged_install("eopkg", &["-y", "install", pkg_str])?;
            Ok(format!(
                "Copy Launcher v{} installé avec succès (.eopkg).",
                update.latest
            ))
        }
        InstallMode::LocalBinary(exe_path) => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Extraction et remplacement du binaire local…".to_string(),
                fraction: None,
                detail: "Extraction de usr/bin/copy_launcher…".to_string(),
            });
            let extract_dir = tmp.path.join("extracted");
            std::fs::create_dir_all(&extract_dir)
                .context("création du dossier d'extraction")?;
            let bin = extract_binary_payload(&pkg_path, &extract_dir)?;

            let _ = tx.send(UpdateEvent::Progress {
                stage: "Remplacement atomique de l'exécutable…".to_string(),
                fraction: None,
                detail: exe_path.display().to_string(),
            });
            atomic_replace_binary(&bin, exe_path)?;
            Ok(format!(
                "Binaire mis à jour vers Copy Launcher v{} ({}).",
                update.latest,
                exe_path.display()
            ))
        }
    }
}

/// Télécharge et installe `update` selon `mode`, en émettant la progression et
/// le résultat final sur `tx`. Conçu pour s'exécuter dans un thread dédié.
pub fn perform_update(update: &Update, mode: &InstallMode, tx: Sender<UpdateEvent>) {
    let outcome = perform_update_inner(update, mode, &tx).map_err(|e| format!("{e:#}"));
    let _ = tx.send(UpdateEvent::Finished(outcome));
}

/// Prépare la relance automatique du programme mis à jour : un sous-shell
/// détaché attend la terminaison complète du PID courant (libération du verrou
/// `copy_launcher.lock`), puis exécute le nouveau binaire.
pub fn spawn_relaunch() -> std::result::Result<(), String> {
    let exe = resolve_current_exe().map_err(|e| format!("binaire introuvable : {e:#}"))?;
    let pid = std::process::id();
    let quoted = format!("'{}'", exe.to_string_lossy().replace('\'', "'\\''"));
    let script = format!("while kill -0 {pid} 2>/dev/null; do sleep 0.1; done; exec {quoted}");
    Command::new("sh")
        .arg("-c")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("relance automatique impossible : {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_newer_versions_and_prereleases() {
        assert!(is_newer("1.1.17", "1.1.16"));
        assert!(is_newer("v1.2.0", "1.1.16"));
        assert!(is_newer("2.0.0", "v1.99.99"));
        assert!(is_newer("1.1.16.1", "1.1.16"));

        assert!(!is_newer("1.1.16", "1.1.16"));
        assert!(!is_newer("v1.1.16", "1.1.16"));
        assert!(!is_newer("1.1.15", "1.1.16"));
        assert!(!is_newer("", "1.1.16"));

        // Gestion des pré-releases et métadonnées de build
        assert!(is_newer("1.2.0", "1.2.0-beta.1"));
        assert!(!is_newer("1.2.0-beta.1", "1.2.0"));
        assert!(is_newer("1.2.0-beta.2", "1.2.0-beta.1"));
        assert!(is_newer("1.2.0-rc.1", "1.2.0-beta.9"));
        assert!(!is_newer("1.2.0+build42", "1.2.0"));
    }

    #[test]
    fn test_parse_github_release_json_complete() {
        let json = br###"{
            "tag_name": "v1.2.0",
            "html_url": "https://github.com/papycopy/copy_launcher/releases/tag/v1.2.0",
            "published_at": "2026-12-28T10:30:00Z",
            "body": "## Nouveaut\u00e9s\r\n- Mise \u00e0 jour automatique avec barre de progression\r\n- Relance transparente\r\n",
            "assets": [
                {
                    "name": "copy_launcher_1.2.0-1_amd64.deb",
                    "browser_download_url": "https://github.com/papycopy/copy_launcher/releases/download/v1.2.0/copy_launcher_1.2.0-1_amd64.deb",
                    "size": 1548200
                },
                {
                    "name": "copy_launcher-1.2.0-1.x86_64.rpm",
                    "browser_download_url": "https://github.com/papycopy/copy_launcher/releases/download/v1.2.0/copy_launcher-1.2.0-1.x86_64.rpm",
                    "size": 1612400
                },
                {
                    "name": "copy_launcher-1.2.0-1-1-x86_64.eopkg",
                    "browser_download_url": "https://github.com/papycopy/copy_launcher/releases/download/v1.2.0/copy_launcher-1.2.0-1-1-x86_64.eopkg",
                    "size": 1549900
                }
            ]
        }"###;

        let u = parse_release_json(json, "1.1.16").expect("JSON GitHub valide");
        assert_eq!(u.current, "1.1.16");
        assert_eq!(u.latest, "1.2.0");
        assert_eq!(
            u.url,
            "https://github.com/papycopy/copy_launcher/releases/tag/v1.2.0"
        );
        assert_eq!(u.published_at.as_deref(), Some("2026-12-28T10:30:00Z"));
        assert!(u.notes.contains("Mise à jour automatique"));
        assert!(!u.notes.contains('\r'));
        assert_eq!(u.assets.len(), 3);
        assert_eq!(u.assets[0].size, 1_548_200);
    }

    #[test]
    fn test_parse_github_release_null_body_and_empty_assets() {
        let json = br#"{
            "tag_name": "v1.2.1",
            "html_url": null,
            "body": null
        }"#;
        let u = parse_release_json(json, "1.1.16").expect("body null toléré");
        assert_eq!(u.latest, "1.2.1");
        assert!(u.notes.is_empty());
        assert!(u.assets.is_empty());
        assert_eq!(
            u.url,
            "https://github.com/papycopy/copy_launcher/releases/latest"
        );
    }

    #[test]
    fn test_select_asset_matches_each_format_and_fallbacks() {
        let u = Update {
            current: "1.1.16".into(),
            latest: "1.2.0".into(),
            url: "https://github.com/papycopy/copy_launcher/releases/tag/v1.2.0".into(),
            notes: String::new(),
            published_at: None,
            assets: vec![
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-1.src.rpm".into(),
                    browser_download_url: "https://example.invalid/src.rpm".into(),
                    size: 500,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-1.x86_64.rpm".into(),
                    browser_download_url: "https://example.invalid/bin.rpm".into(),
                    size: 1600,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher_1.2.0-1_amd64.deb".into(),
                    browser_download_url: "https://example.invalid/bin.deb".into(),
                    size: 1500,
                    digest: None,
                },
                ReleaseAsset {
                    name: "copy_launcher-1.2.0-1-1-x86_64.eopkg".into(),
                    browser_download_url: "https://example.invalid/bin.eopkg".into(),
                    size: 1550,
                    digest: None,
                },
            ],
        };

        assert_eq!(
            select_asset(&u, &InstallMode::SystemDeb).name,
            "copy_launcher_1.2.0-1_amd64.deb"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemRpm).name,
            "copy_launcher-1.2.0-1.x86_64.rpm"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::SystemEopkg).name,
            "copy_launcher-1.2.0-1-1-x86_64.eopkg"
        );
        assert_eq!(
            select_asset(&u, &InstallMode::LocalBinary(PathBuf::from("/tmp/copy_launcher"))).name,
            "copy_launcher_1.2.0-1_amd64.deb"
        );

        // Sans assets attachés : fallback sur les noms conventionnels build_pkg.py
        let empty = Update {
            assets: Vec::new(),
            ..u
        };
        let fb_deb = select_asset(&empty, &InstallMode::SystemDeb);
        assert_eq!(fb_deb.name, "copy_launcher_1.2.0-1_amd64.deb");
        assert_eq!(fb_deb.size, 0);
        assert!(fb_deb.browser_download_url.ends_with("/v1.2.0/copy_launcher_1.2.0-1_amd64.deb"));

        let fb_rpm = select_asset(&empty, &InstallMode::SystemRpm);
        assert_eq!(fb_rpm.name, "copy_launcher-1.2.0-1.x86_64.rpm");

        let fb_eopkg = select_asset(&empty, &InstallMode::SystemEopkg);
        assert_eq!(fb_eopkg.name, "copy_launcher-1.2.0-1-1-x86_64.eopkg");
    }

    #[test]
    fn test_ar_data_tar_extraction_and_atomic_replace() {
        let tmp = TempUpdateDir::create().expect("temp dir");
        // Construction d'une archive ar (.deb) synthétique identique à build_pkg.py
        fn ar_member(name: &str, payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(format!("{:<16}", format!("{name}/")).as_bytes());
            out.extend_from_slice(format!("{:<12}", "1798329600").as_bytes());
            out.extend_from_slice(b"0     0     100644  ");
            out.extend_from_slice(format!("{:<10}", payload.len()).as_bytes());
            out.extend_from_slice(b"`\n");
            out.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                out.push(b'\n');
            }
            out
        }

        let mut deb_bytes = b"!<arch>\n".to_vec();
        deb_bytes.extend_from_slice(&ar_member("debian-binary", b"2.0\n"));
        deb_bytes.extend_from_slice(&ar_member("control.tar.xz", b"ctrl-odd!"));
        let fake_tar_payload = b"TAR_DATA_PAYLOAD_OK";
        deb_bytes.extend_from_slice(&ar_member("data.tar.xz", fake_tar_payload));

        let deb_file = tmp.path.join("test.deb");
        std::fs::write(&deb_file, &deb_bytes).unwrap();

        let extracted_tar = extract_data_tar_from_deb(&deb_file, &tmp.path).unwrap();
        assert_eq!(
            extracted_tar.file_name().unwrap().to_str(),
            Some("data.tar.xz")
        );
        assert_eq!(std::fs::read(&extracted_tar).unwrap(), fake_tar_payload);

        // Vérification ELF + remplacement atomique
        let mut fake_elf = b"\x7fELF".to_vec();
        fake_elf.resize(2048, 0x90);
        let src_bin = tmp.path.join("src_bin");
        let dst_bin = tmp.path.join("copy_launcher");
        std::fs::write(&src_bin, &fake_elf).unwrap();
        std::fs::write(&dst_bin, b"old-binary").unwrap();

        atomic_replace_binary(&src_bin, &dst_bin).unwrap();
        assert_eq!(std::fs::read(&dst_bin).unwrap(), fake_elf);

        // Extraction complète d'un vrai paquet .deb contenant ./usr/bin/copy_launcher
        if crate::deps::have("tar") {
            let pkg_stage = tmp.path.join("pkg_stage");
            std::fs::create_dir_all(pkg_stage.join("usr/bin")).unwrap();
            std::fs::write(pkg_stage.join("usr/bin/copy_launcher"), &fake_elf).unwrap();
            let real_tar = tmp.path.join("real_data.tar");
            let st = Command::new("tar")
                .args(["-cf"])
                .arg(&real_tar)
                .arg("-C")
                .arg(&pkg_stage)
                .arg("./usr/bin/copy_launcher")
                .status()
                .unwrap();
            assert!(st.success());
            let tar_bytes = std::fs::read(&real_tar).unwrap();

            let ctrl_tar = tmp.path.join("real_ctrl.tar");
            std::fs::write(pkg_stage.join("control"), b"Package: copy_launcher\n").unwrap();
            let st_c = Command::new("tar")
                .args(["-cf"])
                .arg(&ctrl_tar)
                .arg("-C")
                .arg(&pkg_stage)
                .arg("./control")
                .status()
                .unwrap();
            assert!(st_c.success());
            let ctrl_bytes = std::fs::read(&ctrl_tar).unwrap();

            let mut full_deb = b"!<arch>\n".to_vec();
            full_deb.extend_from_slice(&ar_member("debian-binary", b"2.0\n"));
            full_deb.extend_from_slice(&ar_member("control.tar", &ctrl_bytes));
            full_deb.extend_from_slice(&ar_member("data.tar", &tar_bytes));
            let full_deb_path = tmp.path.join("full_pkg.deb");
            std::fs::write(&full_deb_path, &full_deb).unwrap();

            let unpack_dir = tmp.path.join("unpacked_deb");
            std::fs::create_dir_all(&unpack_dir).unwrap();
            let bin = extract_binary_payload(&full_deb_path, &unpack_dir).unwrap();
            verify_elf_binary(&bin).unwrap();
            assert_eq!(std::fs::read(&bin).unwrap(), fake_elf);
        }
    }

    #[test]
    fn test_perform_update_end_to_end_over_local_http() {
        use std::io::Write;
        use std::net::TcpListener;

        let tmp = TempUpdateDir::create().unwrap();
        let target_bin = tmp.path.join("copy_launcher_local");
        std::fs::write(&target_bin, b"old-v1").unwrap();

        let mut new_elf = b"\x7fELF".to_vec();
        new_elf.resize(4096, 0xCC);
        let payload = new_elf.clone();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(&payload);
                let _ = stream.flush();
            }
        });

        let asset_url = format!("http://127.0.0.1:{port}/copy_launcher-9.9.9-x86_64");
        let upd = Update {
            current: "1.1.16".to_string(),
            latest: "9.9.9".to_string(),
            url: "https://example.invalid/release".to_string(),
            notes: "Test E2E".to_string(),
            published_at: None,
            assets: vec![ReleaseAsset {
                name: "copy_launcher-9.9.9-x86_64".to_string(),
                browser_download_url: asset_url.clone(),
                size: new_elf.len() as u64,
                digest: Some({
                    let mut h = Sha256::new();
                    h.update(&new_elf);
                    format!("sha256:{}", h.finalize_hex())
                }),
            }],
        };
        let (tx, rx) = std::sync::mpsc::channel();
        perform_update(
            &upd,
            &InstallMode::LocalBinary(target_bin.clone()),
            tx,
        );
        let _ = srv.join();

        let events: Vec<UpdateEvent> = rx.try_iter().collect();
        assert!(
            events.iter().any(|e| matches!(e, UpdateEvent::Progress { fraction: Some(f), .. } if *f >= 1.0)),
            "progression 100% attendue : {events:?}"
        );
        assert!(
            events.iter().any(|e| matches!(e, UpdateEvent::Finished(Ok(_)))),
            "succès final attendu : {events:?}"
        );
        assert_eq!(std::fs::read(&target_bin).unwrap(), new_elf);
    }

    #[test]
    fn test_sha256_nist_vectors_and_mismatch_rejection() {
        let mut h_empty = Sha256::new();
        h_empty.update(b"");
        assert_eq!(
            h_empty.finalize_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let mut h_abc = Sha256::new();
        h_abc.update(b"abc");
        assert_eq!(
            h_abc.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let sums = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  other.rpm\n\
                    ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad *copy_launcher_1.2.0-1_amd64.deb\n";
        assert_eq!(
            parse_sha256sums_for(sums, "copy_launcher_1.2.0-1_amd64.deb").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );

        // Vérifie qu'une mauvaise empreinte SHA-256 bloque l'installation avant tout remplacement
        let tmp = TempUpdateDir::create().unwrap();
        let pkg = tmp.path.join("copy_launcher-9.9.9-x86_64");
        let mut elf = b"\x7fELF".to_vec();
        elf.resize(2048, 0xAA);
        std::fs::write(&pkg, &elf).unwrap();
        let bad_asset = ReleaseAsset {
            name: "copy_launcher-9.9.9-x86_64".into(),
            browser_download_url: "https://example.invalid/bin".into(),
            size: elf.len() as u64,
            digest: Some(
                "sha256:0000000000000000000000000000000000000000000000000000000000000000".into(),
            ),
        };
        let upd = Update {
            current: "1.1.16".into(),
            latest: "9.9.9".into(),
            url: String::new(),
            notes: String::new(),
            published_at: None,
            assets: vec![bad_asset.clone()],
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let err = verify_package_integrity(&upd, &bad_asset, &pkg, &tx).unwrap_err();
        assert!(
            err.to_string().contains("SHA-256"),
            "erreur SHA-256 attendue : {err}"
        );
    }
}
