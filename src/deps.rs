// ============================================================================
// deps.rs — détection distribution + dépendances (GTK, Wine/Proton, Rust)
// Installation via le gestionnaire de paquets détecté (sudo/pkexec si besoin)
// ============================================================================

use anyhow::{Context, Result};
use std::process::Command;

/// Distribution détectée depuis /etc/os-release
#[derive(Debug, Clone, PartialEq)]
pub struct Distro {
    pub id: String,
    pub id_like: String,
    pub pretty: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PackageManager {
    Pacman,   // Arch / CachyOS
    Apt,      // Debian / Ubuntu
    Dnf,      // Fedora / RHEL
    Zypper,   // openSUSE
    Apk,      // Alpine
    Eopkg,    // Solus
}

impl PackageManager {
    pub fn name(&self) -> &'static str {
        match self {
            PackageManager::Pacman => "pacman",
            PackageManager::Apt => "apt",
            PackageManager::Dnf => "dnf",
            PackageManager::Zypper => "zypper",
            PackageManager::Apk => "apk",
            PackageManager::Eopkg => "eopkg",
        }
    }
    pub fn install_cmd(&self) -> &'static str {
        match self {
            PackageManager::Pacman => "pacman -S --needed",
            PackageManager::Apt => "apt-get install -y",
            PackageManager::Dnf => "dnf install -y",
            PackageManager::Zypper => "zypper install -y",
            PackageManager::Apk => "apk add",
            PackageManager::Eopkg => "eopkg install",
        }
    }
}

impl Distro {
    pub fn package_manager(&self) -> PackageManager {
        let match_token = |tok: &str| -> Option<PackageManager> {
            match tok {
                "arch" | "cachyos" | "manjaro" | "endeavouros" => Some(PackageManager::Pacman),
                "debian" | "ubuntu" | "linuxmint" | "pop" | "kali" | "zorin" => Some(PackageManager::Apt),
                "fedora" | "rhel" | "rocky" | "alma" | "bazzite" | "steamos" | "nobara" => Some(PackageManager::Dnf),
                "opensuse" | "suse" | "sles" | "terapin" => Some(PackageManager::Zypper),
                "alpine" => Some(PackageManager::Apk),
                "solus" => Some(PackageManager::Eopkg),
                _ => None,
            }
        };
        if let Some(pm) = match_token(self.id.as_str()) {
            return pm;
        }
        for like in self.id_like.split_whitespace() {
            if let Some(pm) = match_token(like) {
                return pm;
            }
        }
        PackageManager::Apt // fallback raisonnable
    }

    /// Fallback pour les id inconnus (Bazzite est `ID=bazzite`, Fedora-based) :
    /// on choisit le gestionnaire réellement présent sur la machine plutôt que
    /// un apt aveugle. Évite qu'une distro dnf reçoive wine/rustc/cargo via apt.
    pub fn effective_package_manager(&self) -> PackageManager {
        match self.package_manager() {
            PackageManager::Apt => {
                if have("dnf") { PackageManager::Dnf }
                else if have("pacman") { PackageManager::Pacman }
                else if have("eopkg") { PackageManager::Eopkg }
                else { PackageManager::Apt }
            }
            pm => pm,
        }
    }
}

/// Paquets par distribution pour le runtime (wine/proton + gtk4 + outils)
pub fn required_packages(pm: &PackageManager) -> Vec<&'static str> {
    match pm {
        PackageManager::Pacman => vec!["wine", "gtk4", "base-devel", "unzip", "curl"],
        PackageManager::Apt => vec!["wine", "libgtk-4-dev", "build-essential", "pkg-config", "unzip", "curl"],
        PackageManager::Dnf => vec!["wine", "gtk4-devel", "gcc", "make", "unzip", "curl"],
        PackageManager::Zypper => vec!["wine", "libgtk-4-devel", "gcc", "make", "unzip", "curl"],
        PackageManager::Apk => vec!["wine", "gtk+4.0-dev", "gcc", "build-base", "unzip", "curl"],
        PackageManager::Eopkg => vec!["wine", "libgtk-4-devel", "gcc", "make", "unzip", "curl"],
    }
}

/// Paquets pour le build (si on veut compiler : rust)
pub fn build_packages(pm: &PackageManager) -> Vec<&'static str> {
    match pm {
        PackageManager::Pacman => vec!["rust"],
        PackageManager::Apt => vec!["rustc", "cargo"],
        PackageManager::Dnf => vec!["rust", "cargo"],
        PackageManager::Zypper => vec!["rust", "cargo"],
        PackageManager::Apk => vec!["rust", "cargo"],
        // sur Solus le paquet `rust` fournit déjà cargo
        PackageManager::Eopkg => vec!["rust"],
    }
}

pub fn detect_distro() -> Result<Distro> {
    let os = std::fs::read_to_string("/etc/os-release")?;
    let mut id = String::new();
    let mut id_like = String::new();
    let mut pretty = String::new();
    for line in os.lines() {
        if let Some(v) = line.strip_prefix("ID=") {
            id = v.trim().trim_matches('"').to_lowercase();
        } else if let Some(v) = line.strip_prefix("ID_LIKE=") {
            id_like = v.trim().trim_matches('"').to_lowercase();
        } else if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
            pretty = v.trim().trim_matches('"').to_string();
        }
    }
    Ok(Distro { id, id_like, pretty })
}

fn is_executable_file(p: &std::path::Path) -> bool {
    let Ok(md) = p.metadata() else { return false };
    if !md.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        md.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Vérifie la présence d'un exécutable dans le PATH (ou ~/.cargo/bin) sans sous-shell.
pub fn have(cmd: &str) -> bool {
    if cmd.is_empty() {
        return false;
    }
    if cmd.contains('/') {
        return is_executable_file(std::path::Path::new(cmd));
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            if !dir.is_empty() && is_executable_file(&std::path::Path::new(dir).join(cmd)) {
                return true;
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let cargo_bin = std::path::Path::new(&home).join(".cargo/bin").join(cmd);
        if is_executable_file(&cargo_bin) {
            return true;
        }
    }
    false
}

/// Vérifie si un paquet système est déjà installé selon le gestionnaire de paquets.
fn is_package_installed(pm: &PackageManager, pkg: &str) -> bool {
    match pm {
        PackageManager::Apt => Command::new("dpkg-query")
            .args(["-W", "-f=${Status}", pkg])
            .output()
            .map(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout).contains("install ok installed")
            })
            .unwrap_or(false),
        PackageManager::Pacman => {
            Command::new("pacman")
                .args(["-Qi", pkg])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
                || Command::new("pacman")
                    .args(["-Qg", pkg])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
        }
        PackageManager::Dnf | PackageManager::Zypper => Command::new("rpm")
            .args(["-q", pkg])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false),
        PackageManager::Apk => Command::new("apk")
            .args(["info", "-e", pkg])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false),
        PackageManager::Eopkg => Command::new("eopkg")
            .args(["list-installed"])
            .output()
            .map(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .any(|l| l.split_whitespace().next() == Some(pkg))
            })
            .unwrap_or_else(|_| have(pkg)),
    }
}

/// Rapport de dépendances (runtime + build)
#[derive(Debug, Default)]
pub struct DepReport {
    pub distro: Option<Distro>,
    pub pm: Option<PackageManager>,
    pub missing_runtime: Vec<String>,
    pub missing_build: Vec<String>,
}

impl DepReport {
    pub fn render(&self) -> String {
        let mut s = String::new();
        if let Some(d) = &self.distro {
            s.push_str(&format!("Distribution : {} ({})\n", d.pretty, d.id));
        }
        if let Some(p) = self.pm {
            s.push_str(&format!("Gestionnaire : {}\n\n", p.name()));
        }
        s.push_str("--- Runtime (jeux) ---\n");
        for m in &self.missing_runtime {
            s.push_str(&format!("  manquant : {}\n", m));
        }
        if self.missing_runtime.is_empty() { s.push_str("  ok\n"); }
        s.push_str("--- Build (compilation) ---\n");
        for m in &self.missing_build {
            s.push_str(&format!("  manquant : {}\n", m));
        }
        if self.missing_build.is_empty() { s.push_str("  ok\n"); }
        s
    }
}

pub fn check_all() -> DepReport {
    let distro = detect_distro().ok();
    let pm = distro.as_ref().map(|d| d.effective_package_manager());
    let mut missing_runtime = Vec::new();
    // Proton et Wine : l'un ou l'autre suffit (Proton est prioritaire au
    // lancement). Le `proton` du PATH peut être un homonyme sans rapport
    // (ex. CLI du profiler Triton) — find_proton() ne valide que les vrais
    // lanceurs.
    if crate::prefix::find_proton().is_none() && crate::prefix::find_wine().is_none() {
        if have("steam") {
            missing_runtime.push("proton (à installer via Steam) ou wine".into());
        } else {
            missing_runtime.push("proton (Steam)".into());
            missing_runtime.push("wine".into());
        }
    }
    if !have("curl") {
        missing_runtime.push("curl".into());
    }
    if !have("unzip") {
        missing_runtime.push("unzip".into());
    }
    let mut missing_build = Vec::new();
    if !have("rustc") { missing_build.push("rustc".into()); }
    if !have("cargo") { missing_build.push("cargo".into()); }
    if !have("gcc") { missing_build.push("gcc".into()); }
    DepReport {
        distro,
        pm,
        missing_runtime,
        missing_build,
    }
}

/// Paquets manquants (runtime ∪ build) pour la distro détectée
pub fn missing_packages(d: &Distro) -> Vec<String> {
    let pm = d.effective_package_manager();
    let mut pkgs: Vec<String> = required_packages(&pm).iter().map(|s| s.to_string()).collect();
    // N'exiger les paquets système rust/cargo que si rustc ou cargo manquent encore
    // (ex. une installation rustup utilisateur dans ~/.cargo/bin suffit déjà).
    if !(have("rustc") && have("cargo")) {
        for b in build_packages(&pm) {
            if !pkgs.iter().any(|p| p == b) {
                pkgs.push(b.into());
            }
        }
    }
    pkgs.into_iter()
        .filter(|p| {
            // Si Proton est déjà disponible, ne pas forcer l'installation de wine
            if p == "wine" && crate::prefix::find_proton().is_some() {
                return false;
            }
            !is_package_installed(&pm, p) && !have(p)
        })
        .collect()
}

/// Installation (pkexec privilégié sans terminal interactif, sudo en terminal)
pub fn install_packages(d: &Distro, pkgs: &[String]) -> Result<()> {
    use std::io::IsTerminal;
    if pkgs.is_empty() {
        return Ok(());
    }
    let pm = d.effective_package_manager();
    let list = pkgs.join(" ");
    let cmd = format!("{} {}", pm.install_cmd(), list);
    let interactive_tty = std::io::stdin().is_terminal();

    let tools: [&str; 2] = if interactive_tty {
        ["sudo", "pkexec"]
    } else {
        ["pkexec", "sudo"]
    };

    for tool in tools {
        if !have(tool) {
            continue;
        }
        if tool == "sudo" && !interactive_tty {
            // Sans TTY, sudo ne peut réussir qu'en mode non-interactif (-n)
            let st = Command::new("sudo")
                .args(["-n", "sh", "-c", &cmd])
                .status()
                .context("installation sudo -n sh -c")?;
            if st.success() {
                return Ok(());
            }
            continue;
        }
        let st = Command::new(tool)
            .args(["sh", "-c", &cmd])
            .status()
            .with_context(|| format!("installation {} sh -c", tool))?;
        if st.success() {
            return Ok(());
        }
        anyhow::bail!(
            "l'installation via {} a échoué (code {})",
            tool,
            st.code().unwrap_or(-1)
        );
    }
    anyhow::bail!("ni pkexec ni sudo utilisable — exécutez à la main : sudo {}", cmd)
}
