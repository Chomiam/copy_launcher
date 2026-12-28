// ============================================================================
// wemod/dotnet.rs — préparation idempotente du préfixe Proton pour WeMod :
//   .NET Framework 4.8 (ndp48 hors-ligne), matérialisation des liens Proton,
//   polices Windows (Tahoma/Marlett…), registre .NET et mscoree.dll natif.
// ============================================================================

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};

use super::download::curl_to;
use super::wemod_root;
use crate::config::{AppRoot, Game};

const NDP48_URL: &str = "https://download.visualstudio.microsoft.com/download/pr/7afca223-55d2-470a-8edc-6a1739ae3252/abd170b4b0ec15ad0222a809b761a036/ndp48-x86-x64-allos-enu.exe";
const MAX_NDP48_TRIES: u32 = 3;

/// Diagnostic unifié de l'état .NET / Proton d'un préfixe (`compatdata/pfx`).
struct PrefixHealth {
    fresh_prefix: bool,
    dotnet_ready: bool,
}

impl PrefixHealth {
    fn inspect(pfx: &Path) -> Self {
        let fresh_prefix = !pfx.join("creation_sync_guard").is_file();
        let marker = pfx.join(".wemod_installer").is_file()
            || pfx.join(".copy_launcher_wemod_deps").is_file();
        let files = pfx
            .join("drive_c/windows/Microsoft.NET/Framework/v4.0.30319/mscorlib.dll")
            .is_file()
            || pfx
                .join("drive_c/windows/Microsoft.NET/Framework64/v4.0.30319/mscorlib.dll")
                .is_file();
        let mscoree_ok = is_native_mscoree(&pfx.join("drive_c/windows/system32/mscoree.dll"))
            || is_native_mscoree(&pfx.join("drive_c/windows/syswow64/mscoree.dll"));
        Self {
            fresh_prefix,
            dotnet_ready: marker && files && mscoree_ok,
        }
    }
}

/// Vrai si le premier lancement WeMod de ce jeu nécessitera une préparation longue.
pub fn needs_first_setup(root: &AppRoot, game: &Game) -> bool {
    let pfx = root.game_prefix(&game.exe).join("compatdata/pfx");
    let h = PrefixHealth::inspect(&pfx);
    h.fresh_prefix || !h.dotnet_ready
}

/// Installe ou répare les prérequis .NET 4.8, polices et `mscoree.dll` du préfixe.
pub(super) fn ensure_prefix_deps(
    root: &AppRoot,
    game: &Game,
    prefix_dir: &Path,
    proton_choice: Option<&Path>,
) -> Result<()> {
    let pfx = prefix_dir.join("compatdata/pfx");
    std::fs::create_dir_all(&pfx).context("création du dossier du préfixe .NET")?;
    let proton = proton_choice
        .map(Path::to_path_buf)
        .or_else(crate::prefix::find_proton)
        .context("aucun Proton trouvé pour installer .NET (WeMod)")?;
    let bindir = proton
        .parent()
        .map(|d| d.join("files/bin"))
        .context("chemin Proton inattendu")?;
    let wine = bindir.join("wine");

    let health = PrefixHealth::inspect(&pfx);
    let tries_file = pfx.join(".copy_launcher_ndp48_tries");
    let tries: u32 = std::fs::read_to_string(&tries_file)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);

    if health.dotnet_ready {
        let _ = std::fs::remove_file(&tries_file);
    } else if tries < MAX_NDP48_TRIES {
        install_ndp48(root, prefix_dir, &pfx, &wine, &tries_file, tries)?;
    }

    ensure_font_links(&proton, &pfx);
    ensure_netfx_registry(&wine, &pfx)?;
    ensure_system_fonts(&wine, &pfx);
    ensure_mscoree(&pfx, root, game)?;

    if health.fresh_prefix {
        finalize_fresh_proton_prefix(&proton, &bindir, &wine, prefix_dir, &pfx);
    }
    Ok(())
}

fn install_ndp48(
    root: &AppRoot,
    prefix_dir: &Path,
    pfx: &Path,
    wine: &Path,
    tries_file: &Path,
    tries: u32,
) -> Result<()> {
    let ndp = wemod_root(root).join("ndp48-x86-x64-allos-enu.exe");
    if !ndp.is_file() {
        std::fs::create_dir_all(wemod_root(root))?;
        curl_to(NDP48_URL, &ndp).context("téléchargement de .NET 4.8")?;
    }
    let step = |args: &[&str]| -> Result<ExitStatus> {
        let mut c = Command::new(wine);
        c.args(args).env("WINEPREFIX", pfx);
        crate::prefix::redirect_to_log(&mut c, prefix_dir);
        c.status().with_context(|| format!("lancement de wine {args:?}"))
    };

    materialize_dotnet_symlinks(pfx);
    let _ = step(&["winecfg", "-v", "win7"]);
    let ndp_s = ndp.to_string_lossy().into_owned();
    let st = step(&[&ndp_s, "/q", "/norestart"])?;
    let code = st.code().unwrap_or(-1);
    let _ = std::fs::write(tries_file, format!("{}\n", tries + 1));
    let _ = step(&["winecfg", "-v", "win10"]);

    if code != 0 && code != 194 && code != 3010 {
        anyhow::bail!("installation de .NET 4.8 échouée (code {code})");
    }
    let _ = std::fs::write(pfx.join(".copy_launcher_wemod_deps"), "ndp48\n");
    Ok(())
}

fn finalize_fresh_proton_prefix(
    proton: &Path,
    bindir: &Path,
    wine: &Path,
    prefix_dir: &Path,
    pfx: &Path,
) {
    let ws = bindir.join("wineserver");
    let flush = || {
        if ws.is_file() {
            let _ = Command::new(&ws)
                .arg("-k")
                .env("WINEPREFIX", pfx)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            std::thread::sleep(Duration::from_millis(1200));
        }
    };
    flush();
    if let Some(compat) = pfx.parent() {
        let dummy = pfx.join("drive_c/windows/system32/attrib.exe");
        let mut c = Command::new(proton);
        c.arg("run")
            .arg(&dummy)
            .env("STEAM_COMPAT_DATA_PATH", compat)
            .env("WINEPREFIX", pfx)
            .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", crate::prefix::steam_install_path())
            .env("MANGOHUD", "0");
        crate::prefix::redirect_to_log(&mut c, prefix_dir);
        let _ = c.status();
    }
    ensure_font_links(proton, pfx);
    ensure_system_fonts(wine, pfx);
    flush();
}

/// Convertit les liens symboliques `Microsoft.NET` créés par Proton en vrais fichiers
/// pour éviter l'erreur MSI `FDICopy failed` (code 67) lors de l'extraction de `ndp48`.
fn materialize_dotnet_symlinks(pfx: &Path) {
    fn walk(dir: &Path) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
            if md.file_type().is_symlink() {
                let Ok(target) = std::fs::read_link(&p) else { continue };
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

fn ensure_font_links(proton: &Path, pfx: &Path) {
    let Some(files) = proton.parent().map(|tool| tool.join("files")) else {
        return;
    };
    let fonts = pfx.join("drive_c/windows/Fonts");
    if std::fs::create_dir_all(&fonts).is_err() {
        return;
    }
    for dir in [files.join("share/fonts"), files.join("share/wine/fonts")] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let is_font = p
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("ttf") || s.eq_ignore_ascii_case("ttc"));
            if !is_font {
                continue;
            }
            let link = fonts.join(e.file_name());
            if std::fs::symlink_metadata(&link).is_err() {
                let _ = std::os::unix::fs::symlink(&p, &link);
            }
        }
    }
}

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
    let mut reg = String::from(
        "REGEDIT4\r\n\r\n[HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts]\r\n",
    );
    for (name, file) in FONTS {
        reg.push_str(&format!("\"{name}\"=\"{file}\"\r\n"));
    }
    if std::fs::write(&reg_path, reg).is_err() {
        return;
    }
    let win_path = format!("Z:{}", reg_path.display().to_string().replace('/', "\\"));
    let _ = Command::new(wine)
        .args(["reg", "import", &win_path])
        .env("WINEPREFIX", pfx)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = std::fs::remove_file(&reg_path);
}

fn ensure_netfx_registry(wine: &Path, pfx: &Path) -> Result<()> {
    let reg = |args: &[&str]| {
        let _ = Command::new(wine)
            .args(args)
            .env("WINEPREFIX", pfx)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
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

/// Détecte un `mscoree.dll` Microsoft natif (>= 200 Ko, sans signature `"Wine builtin DLL"`)
/// en utilisant un tampon sur la pile (zéro allocation sur le tas).
fn is_native_mscoree(p: &Path) -> bool {
    const SIG: &[u8; 16] = b"Wine builtin DLL";
    let Ok(md) = std::fs::symlink_metadata(p) else {
        return false;
    };
    if md.file_type().is_symlink() || md.len() < 200_000 {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(p) else {
        return false;
    };
    let mut chunk = [0u8; 8192];
    let mut scanned = 0usize;
    let mut overlap = [0u8; 15];
    let mut overlap_len = 0usize;

    while scanned < 65_536 {
        let Ok(n) = file.read(&mut chunk) else { break };
        if n == 0 {
            break;
        }
        if overlap_len > 0 {
            let mut seam = [0u8; 30];
            seam[..overlap_len].copy_from_slice(&overlap[..overlap_len]);
            let take = n.min(15);
            seam[overlap_len..overlap_len + take].copy_from_slice(&chunk[..take]);
            if seam[..overlap_len + take].windows(16).any(|w| w == SIG) {
                return false;
            }
        }
        if chunk[..n].windows(16).any(|w| w == SIG) {
            return false;
        }
        if n >= 15 {
            overlap.copy_from_slice(&chunk[n - 15..n]);
            overlap_len = 15;
        } else {
            overlap_len = 0;
        }
        scanned += n;
    }
    true
}

fn mscoree_sources(root: &AppRoot, game: &Game) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |p: PathBuf| {
        if p.is_dir() && seen.insert(p.clone()) {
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

fn ensure_mscoree(pfx: &Path, root: &AppRoot, game: &Game) -> Result<()> {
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
                "prérequis .NET de WeMod incomplet : mscoree.dll natif absent dans {} (préfixe {})",
                target.display(),
                pfx.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_native_mscoree;

    #[test]
    fn rejects_small_or_wine_builtin_mscoree_and_accepts_native() {
        let dir = std::env::temp_dir().join(format!("cl_mscoree_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let small = dir.join("small.dll");
        std::fs::write(&small, vec![0x90u8; 4096]).unwrap();
        assert!(!is_native_mscoree(&small));

        let mut wine_stub = vec![0u8; 220_000];
        // Place la signature juste à cheval sur la frontière de bloc 8192 octets
        wine_stub[8184..8200].copy_from_slice(b"Wine builtin DLL");
        let builtin = dir.join("builtin.dll");
        std::fs::write(&builtin, &wine_stub).unwrap();
        assert!(!is_native_mscoree(&builtin));

        let native = dir.join("native.dll");
        std::fs::write(&native, vec![0x4Du8; 220_000]).unwrap();
        assert!(is_native_mscoree(&native));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
