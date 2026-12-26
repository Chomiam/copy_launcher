// ============================================================================
// deps.rs — détection distribution + dépendances (GTK, Wine/Proton, Rust)
// Installation via le gestionnaire de paquets détecté (sudo/pkexec si besoin)
// ============================================================================

use anyhow::{Context, Result};
use std::process::Command;

/// Distribution détectue depuis /etc/os-release
#[derive(Debug, Clone, PartialEq)]
pub struct Distro {
    pub id: String,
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
        match self.id.as_str() {
            "arch" | "cachyos" | "manjaro" | "endeavouros" => PackageManager::Pacman,
            "debian" | "ubuntu" | "linuxmint" | "pop" | "kali" => PackageManager::Apt,
            "fedora" | "rhel" | "rocky" | "alma" | "bazzite" | "steamos" | "nobara"
            => PackageManager::Dnf,
            "opensuse" | "suse" | "sles" | "terapin" => PackageManager::Zypper,
            "alpine" => PackageManager::Apk,
            "solus" => PackageManager::Eopkg,
            _ => PackageManager::Apt, // fallback raisonnable
        }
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

/// Paquets par distribution pour le runtime (wine/proton + gtk4)
pub fn required_packages(pm: &PackageManager) -> Vec<&'static str> {
    match pm {
        PackageManager::Pacman => vec!["wine", "gtk4", "base-devel", "unzip", "curl"],
        PackageManager::Apt => vec!["wine32", "wine64", "libgtk-4-dev", "build-essential", "unzip", "curl"],
        PackageManager::Dnf => vec!["wine", "gtk4-devel", "gcc", "make"],
        PackageManager::Zypper => vec!["wine", "libgtk-4-devel", "gcc", "make"],
        PackageManager::Apk => vec!["wine", "gtk+4.0-dev", "gcc", "build-base"],
        PackageManager::Eopkg => vec!["wine", "libgtk-4-devel", "gcc", "make"],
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
    let mut pretty = String::new();
    for line in os.lines() {
        if let Some(v) = line.strip_prefix("ID=") {
            id = v.trim().trim_matches('"').to_string();
        } else if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
            pretty = v.trim().trim_matches('"').to_string();
        }
    }
    Ok(Distro { id, pretty })
}

/// Vérifie présence binaire d'une commande
pub fn have(cmd: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {} >/dev/null 2>&1", cmd))
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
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
    if crate::prefix::find_proton().is_none() && !have("steam") {
        missing_runtime.push("proton (Steam)".into());
        if !have("wine") { missing_runtime.push("wine".into()); }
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
    for b in build_packages(&pm) {
        if !pkgs.iter().any(|p| p == b) { pkgs.push(b.into()); }
    }
    // filtrer ceux déjà présents
    pkgs.into_iter().filter(|p| !have(p)).collect()
}

/// Installation (sudo puis pkexec en secours)
pub fn install_packages(d: &Distro, pkgs: &[String]) -> Result<()> {
    let pm = d.effective_package_manager();
    let list = pkgs.join(" ");
    let cmd = format!("{} {}", pm.install_cmd(), list);

    // essayons sudo (terminal), sinon pkexec
    if have("sudo") {
        Command::new("sudo")
            .arg("sh")
            .arg("-c")
            .arg(&cmd)
            .status()
            .context("installation sudo sh -c")?;
        return Ok(());
    }
    if have("pkexec") {
        Command::new("pkexec")
            .arg("sh")
            .arg("-c")
            .arg(&cmd)
            .status()
            .context("installation pkexec sh -c")?;
        return Ok(());
    }
    anyhow::bail!("ni sudo ni pkexec — exécutez à la main : {}", cmd)
}
