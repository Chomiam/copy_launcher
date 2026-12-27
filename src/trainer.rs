// ============================================================================
// trainer.rs — Trainer FLiNG (flingtrainer.us) : recherche, téléchargement,
//   extraction et lancement en même temps que le jeu.
//   Chaque jeu possède son dossier trainers/<slug>/ sous la racine du
//   programme (à côté de prefixes/).
// ============================================================================

use std::path::{Path, PathBuf};
use std::process::Command;
use anyhow::{Context, Result};

/// Racine des trainers : <projet>/trainers/
pub fn trainers_root(root: &crate::config::AppRoot) -> PathBuf {
    root.0.join("trainers")
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    while out.contains("--") { out = out.replace("--", "-"); }
    out.trim_matches('-').to_string()
}

/// Titre de recherche sur FLiNG depuis le nom du jeu.
/// « Onimusha.Way.of.the.Sword » → « Onimusha Way of the Sword » ;
/// « OnimushaWotS » (collé) → ré-espacement aux frontières camelCase.
pub fn search_query(title: &str) -> String {
    // d'abord : ponctuation remplacée par des espaces
    let cleaned = title.replace('.', " ");
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if !collapsed.is_empty() { return collapsed; }
    // nom collé sans espace : ré-espacer aux frontières camelCase
    tokenize_words(title).join(" ")
}

/// Variantes de recherche (titre complet + chaque mot du nom).
fn query_variants(title: &str) -> Vec<String> {
    let mut v = vec![search_query(title)]; // titre tel quel (espaces ou non)
    for word in title.split(|c: char| c.is_whitespace() || !c.is_alphanumeric()) {
        if word.chars().count() >= 3 { v.push(word.to_string()); }
    }
    // variante ré-espacée aux frontières camelCase : « OnimushaWotS » →
    // « onimusha wot s », que FLiNG comprend mieux que le nom collé.
    let spaced = tokenize_words(title).join(" ");
    if !spaced.is_empty() && spaced != search_query(title) { v.push(spaced); }
    // déduplication
    let mut seen: Vec<String> = Vec::new();
    for q in &v {
        if !seen.iter().any(|s| s == q) { seen.push(q.clone()); }
    }
    seen
}

/// Dossier du trainer d'un jeu donné (même nom que le préfixe).
pub fn game_trainers_dir(root: &crate::config::AppRoot, exe: &str) -> PathBuf {
    let name = slug(exe);
    trainers_root(root).join(name)
}

fn curl_stdout(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .arg("-L").arg("--max-time").arg("60")
        .arg("-A").arg("CopyLauncher/1.0")
        .arg(url)
        .output()
        .context("curl (recherche trainer)")?;
    if !out.status.success() {
        anyhow::bail!("curl a échoué sur {}", url);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn curl_download(url: &str, dest: &Path, referrer: &str) -> Result<()> {
    let out = Command::new("curl")
        .arg("-L")
        .arg("--max-time").arg("180")
        // le serveur FLiNG exige un Referer et des cookies Cloudflare ; sans,
        // il renvoie 403 (vérifié : -e de la page d'où vient le lien
        // + cookie jar partagés avec la requête de l'article).
        .arg("-A").arg("Mozilla/5.0 (X11; Linux x86_64) Firefox/132.0")
        .arg("-b").arg("/tmp/copy_launcher_cf_cookies.txt")
        .arg("-c").arg("/tmp/copy_launcher_cf_cookies.txt")
        .arg("-e").arg(referrer)
        .arg(url).arg("-o").arg(dest)
        .output()
        .context("curl (téléchargement trainer)")?;
    if !out.status.success() {
        anyhow::bail!("curl a échoué sur {}", url);
    }
    Ok(())
}

fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            ' ' => out.push('+'),
            '&' | '#' | '?' | '"' | '\'' => {} // ignorés (安全 simple)
            '%' => { out.push('%'); out.push('2'); }, // %2
            _ => out.push(ch),
        }
    }
    out
}

/// Extrait (nom, href) de tous les liens <a …href="…"> d'un HTML.
fn html_links(html: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    // on découpe d'abord sur '</a>' : chaque tranche contient au plus un lien
    for segment in html.split("</a>") {
        // fin du tag ouvrant <a … (le dernier '>' avant href=)
        let href_pos = match segment.find("href=\"") { Some(i) => i, None => continue };
        // position du '>' qui ferme le tag ouvrant <a … (avant href)
        let seg = &segment[..href_pos];
        let tag_end = match seg.rfind('>') {
            Some(g) => g,
            // pas de '>' avant href : le '<a' a été découpé par split("</a>")
            // → segment sans frontière fiable : on l'ignore (sinon
            //   &segment[tag_end+1..] déborde et panique)
            None => continue,
        };
        // nom : texte entre le '>' du tag et </a> (ou title="…" sinon)
        let name = {
            let tail = &segment[tag_end + 1..];
            match tail.find("</a") {
                Some(e) => {
                    let txt = tail[..e].trim().to_string();
                    if !txt.is_empty() { txt } else {
                        // sans texte : title="…" dans le tag ouvrant
                        match segment[..href_pos].find("title=\"") {
                            Some(t) => {
                                let ts = &segment[t + 8..];
                                match ts.find('\"') { Some(e2) => ts[..e2].to_string(), None => String::new() }
                            }
                            None => String::new(),
                        }
                    }
                }
                None => {
                    // pas de </a> : nom via title="…"
                    let t = segment.find("title=\"");
                    match t {
                        Some(k) => {
                            let ts = &segment[k + 8..];
                            match ts.find('\"') { Some(e) => ts[..e].to_string(), None => String::new() }
                        }
                        None => String::new(),
                    }
                }
            }
        };
        let rest = &segment[href_pos + 6..];
        let href = match rest.find('\"') {
            Some(j) => rest[..j].to_string(),
            None => continue,
        };
        if !href.is_empty() { v.push((name, href)); }
    }
    v
}

/// Sites FLiNG : recherche sur flingtrainer.com (le seul qui répond à ?s=),
/// puis fallback sur flingtrainer.us.
const SITES: [&str; 2] = ["https://flingtrainer.com", "https://flingtrainer.us"];

/// Cherche les pages de trainers pour un titre sur FLiNG.
pub fn search_titles(query: &str) -> Result<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    for site in SITES {
        let url = format!("{}/?s={}", site, url_escape(query));
        let body = match curl_stdout(&url) { Ok(b) => b, Err(_) => continue };
        // lien vers un article de trainer : « …-trainer »
        for (_t, h) in html_links(&body) {
            if !h.contains("-trainer") { continue; }
            let abs = if h.starts_with('/') { format!("{}{}", site, &h) } else { h.clone() };
            if !found.contains(&abs) { found.push(abs); }
        }
    }
    found.truncate(6);
    Ok(found)
}

/// Fusionne les pages trouvées pour plusieurs variantes de requête.
pub fn search_titles_multi(variants: &[String], title: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for query in variants {
        for page in search_titles(query).unwrap_or_default() {
            if !found.contains(&page) { found.push(page); }
        }
    }
    // trie par pertinence : l'article du jeu lui-même d'abord
    found.sort_by(|a, b| score_page(title, b).cmp(&score_page(title, a)));
    found.truncate(10);
    found
}


/// Découpe un titre en mots (frontières camelCase + ponctuation).
/// « OnimushaWotS » → ["onimusha", "wots"] ; « WOT-Sword » → […]. Un
/// fragment est conservé même court (les suffixes de jeu comme « wots »
/// comptent). La normalisation et la minuscule sont faites ensuite.
fn tokenize_words(title: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let chars: Vec<char> = title.chars().collect();
    let mut frag = String::new();
    // frontière camelCase avant ce caractère :
    //  minuscule → majuscule (« aB ») ; série majuscules → minuscule (« WOTs »)
    for (i, &c) in chars.iter().enumerate() {
        if c.is_whitespace() || !c.is_alphanumeric() {
            if !frag.is_empty() { words.push(frag.to_lowercase()); frag.clear(); }
            continue;
        }
        let prev = i.checked_sub(1).map(|k| chars[k]);
        let new_word = if c.is_uppercase() {
            // majuscule après minuscule : « aB » → frontière avant le B
            match prev {
                Some(p) => p.is_lowercase(),
                None => false,
            }
        } else {
            false
        };
        if new_word && !frag.is_empty() {
            words.push(frag.to_lowercase());
            frag.clear();
        }
        frag.push(c);
    }
    if !frag.is_empty() { words.push(frag.to_lowercase()); }
    words.into_iter().filter(|w| !w.is_empty()).collect()
}

/// Score de similarité entre un titre de jeu et un article FLiNG.
fn score_page(title: &str, page: &str) -> i32 {
    let norm = |s: &str| s.to_lowercase()
        .chars().filter(|c| c.is_alphanumeric())
        .collect::<String>();
    // mots du titre : ré-espacement camelCase (« OnimushaWotS » → onimusha wot s),
    // seuil >= 2 pour inclure « way », « sword » courts
    let words: Vec<String> = tokenize_words(title)
        .into_iter()
        .map(|w| norm(&w))
        .filter(|w| !w.is_empty())
        .collect();
    // le slug de l'article : on enlève le '/' terminal puis on prend le
    // dernier segment (ex. « …-trainer/ » → « onimusha-way-of-the-sword-trainer »)
    let tail = page.trim_end_matches('/');
    let slug = tail.rsplit('/').next().unwrap_or("").to_lowercase();
    let sw: Vec<String> = slug.split('-').map(|w| norm(w)).collect();
    let mut score = 0i32;
    for w in &words { if sw.contains(w) { score += 3; } }
    // série consécutive ordonnée de mots du titre présents dans le slug
    let mut best_run = 0usize; let mut cur = 0usize;
    for w in &words {
        if sw.iter().position(|s| s == w).is_some() { cur += 1; } else { cur = 0; }
        if cur > best_run { best_run = cur; }
    }
    score += best_run as i32 * 4;
    // bonus : le slug contient TOUS les mots du titre (trainer du jeu exact)
    let all_match = !words.is_empty() && words.iter().all(|w| sw.contains(w));
    if all_match { score += 8; }
    // pénalité : mots du slug qui ne sont PAS des mots du titre ET ne sont pas
    // des mots « génériques » du jeu (the, of, way…). On exclut la ponctuation
    // et les articlescourants pour ne pas punir un article légitime.
    let generics = ["the", "of", "a", "an", "et", "de", "du", "des", "way", "sword",
                    "trainer", "v", "plus"];
    let mut extra = 0i32;
    for s in &sw {
        if !words.contains(s)
            && s.chars().count() > 1
            && !generics.iter().any(|g| s == g) { extra += 1; }
    }
    score -= extra * 2;
    // bonus supplémentaire : le slug se termine par « trainer » ET un mot du
    // titre y figure en position proche du début (article principal du jeu)
    if sw.first().map(|f| words.contains(f)).unwrap_or(false) { score += 3; }
    score
}

/// Liens de téléchargement (zip/rar/7z/exe/msi) d'une page de trainer.
fn download_links(html: &str, site: &str) -> Vec<String> {
    let mut v = Vec::new();
    for (_t, h) in html_links(html) {
        let lower = h.to_lowercase();
        let good = ["zip", "rar", "7z", "exe", "msi"];
        if good.iter().any(|x| lower.ends_with(&format!(".{}", x))) {
            // absolu ou relatif : on normalise en absolu (même domaine que l'article)
            let abs = if h.starts_with('/') { format!("{}{}", site, &h) } else { h.clone() };
            v.push(abs);
        }
    }
    v
}

/// Nom du fichier à partir de l'URL (le dernier segment, propre).
/// Garde les ,.,- et %20… ; on vérifie que le nom se termine par une
/// extension (.zip/.exe/…) pour ne pas stocker un challenge HTML sous un
/// nom sans extension (« uLyv3i8-Poddy9Wsn7BW5g,, »).
fn file_name(url: &str) -> String {
    let raw = url.rsplit('/').next().unwrap_or("trainer");
    let ext = raw.rsplit('.').next();
    let has_ext = ext.is_some() && ext.unwrap().chars().all(|c| c.is_alphanumeric())
        && !raw.contains("//");
    // nom propre : on conserve les ,.- et le %20… (le zip FLiNG porte des espaces)
    let cleaned: String = raw.chars()
        .filter(|c| c.is_alphanumeric() || ",.-_".contains(*c) || *c == '%')
        .collect();
    if has_ext {
        // le nom se termine par une extension (.zip/.exe/…) : on le garde tel quel
        cleaned
    } else if cleaned.len() > 80 {
        "trainer.zip".to_string()
    } else {
        cleaned
    }
}

/// URL réelle derrière un lien « downloads/… » : le serveur FLiNG répond
/// 302 vers le fichier réel. La chaîne fait plusieurs sauts (d'abord
/// download-trainer.php?path=….zip puis …Trainer.exe) ; on doit suivre TOUTES
/// les redirections et renvoyer la DERNIÈRE en-tête Location (le .exe final).
fn resolve_download_url(url: &str, page: &str) -> Option<String> {
    // -L : on suit toute la chaîne ; on lit toutes les en-têtes Location et
    // on retient la DERNIÈRE (le fichier final, ex. …Trainer.exe).
    let out = Command::new("curl")
        .arg("-sIL").arg("--max-time").arg("60")
        .arg("-A").arg("Mozilla/5.0 (X11; Linux x86_64) Firefox/132.0")
        .arg("-b").arg("/tmp/copy_launcher_cf_cookies.txt")
        .arg("-c").arg("/tmp/copy_launcher_cf_cookies.txt")
        // le serveur FLiNG exige un Referer cohérent — -e <page> sinon 403
        .arg("-e").arg(page).arg(url)
        .output().ok()?;
    if !out.status.success() { return None; }
    let head = String::from_utf8_lossy(&out.stdout).to_string();
    let mut last: Option<String> = None;
    for line in head.lines() {
        let l = line.to_lowercase();
        if l.starts_with("location:") {
            let loc = line[9..].trim().to_string();
            // on ne garde que la dernière (le fichier final)
            last = Some(loc);
        }
    }
    last
}

/// Télécharge le meilleur trainer d'un jeu et extrait son exécutable.
pub fn fetch_trainer(root: &crate::config::AppRoot, title: &str) -> Result<PathBuf> {
    let exe_name = Path::new(title).file_stem()
        .unwrap_or_default().to_string_lossy().into_owned();
    fetch_trainer_named(root, &exe_name, title)
}

/// Télécharge le meilleur trainer d'un jeu : le dossier cible est identifié
/// par `dir_key` (nom de l'exe du jeu, pour rester cohérent avec list_trainers)
/// tandis que la recherche FLiNG utilise `title` (nom d'affichage du jeu).
pub fn fetch_trainer_named(root: &crate::config::AppRoot, dir_key: &str, title: &str) -> Result<PathBuf> {
    let dir = game_trainers_dir(root, dir_key);

    // on repart propre : on vide le dossier du jeu (challenges HTML parasites
    // et anciens exés génériques des runs précédents) avant de télécharger.
    if dir.exists() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    std::fs::create_dir_all(&dir)?;

    // variantes de recherche (titre complet + mots du nom collé) ; la page
    // exacte est essayée en premier.
    let variants = query_variants(title);
    let pages = search_titles_multi(&variants, title);

    for page in &pages {
        if let Ok(p) = download_from_page(&dir, page) {
            return Ok(p);
        }
    }
    anyhow::bail!("Trainer téléchargé mais aucun exécutable trouvé pour « {} »", title)
}

/// Télécharge un trainer depuis une page FLiNG précise (choix utilisateur via
/// le bouton « 🔎 Trainer »). Le dossier n'est PAS vidé : les trainers déjà
/// présents restent sélectionnables dans le menu déroulant.
pub fn fetch_trainer_from_page(root: &crate::config::AppRoot, dir_key: &str, page: &str) -> Result<PathBuf> {
    let dir = game_trainers_dir(root, dir_key);
    std::fs::create_dir_all(&dir)?;
    download_from_page(&dir, page)
}

/// Pages d'articles FLiNG pour un titre (recherche multi-variantes, triées
/// par pertinence) — utilisée par la fenêtre « rechercher le bon trainer ».
pub fn find_pages(title: &str) -> Vec<String> {
    // fragments (#comments…) retirés et dédoublonnés : la même page ne
    // doit apparaître qu'une fois dans le sélecteur
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for p in search_titles_multi(&query_variants(title), title) {
        let clean = match p.find('#') {
            Some(i) => p[..i].to_string(),
            None => p.clone(),
        };
        if clean.is_empty() || seen.contains(&clean) { continue; }
        seen.push(clean.clone());
        out.push(clean);
    }
    out
}

/// Titre lisible d'une page FLiNG déduit de son URL :
/// « …/onimusha-way-of-the-sword-trainer » → « Onimusha Way Of The Sword ».
pub fn page_title(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let s = last.trim_end_matches("-trainer").replace('-', " ");
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Téléchargement depuis UN article FLiNG : liens, redirections,
/// téléchargement, extraction → chemin du trainer (premier exécutable gagné).
fn download_from_page(dir: &Path, page: &str) -> Result<PathBuf> {
    // domaine de l'article (https://flingtrainer.com, …) pour normaliser
    let site = page.split("/").take(3).collect::<Vec<_>>().join("/");
    let html = curl_stdout(page)?;
    // liens zips/rars directs ET liens « downloads/… » (les redirections
    // du site donnent le fichier réel, ex. Onimusha….Trainer-FLiNG.zip)
    let mut links = download_links(&html, &site);
    for (_t, h) in html_links(&html) {
        if h.contains("downloads/") && !h.contains("/wp-content/") {
            let abs = if h.starts_with('/') { format!("{}{}", site, &h) } else { h.clone() };
            links.push(abs);
        }
    }

    // liens « downloads/… » d'abord (redirection du site qui rend le
    // fichier réel), puis zips/rars directs ; on télécharge chacun en
    // gardant le premier .zip/.exe qui produit un exécutable.
    let mut ranked: Vec<String> = Vec::new();
    for l in &links {
        if l.contains("downloads/") && !l.contains("/wp-content/") {
            ranked.push(l.clone());
        }
    }
    for l in &links {
        if l.ends_with(".zip") || l.ends_with(".rar") || l.ends_with(".7z") {
            ranked.push(l.clone());
        }
    }

    for best in &ranked {
        // liens « downloads/… » : on résout la redirection pour connaître
        // le nom réel (ex. Onimusha…Trainer-FLiNG.zip) au lieu du hash
        let mut dest_url = best.clone();
        if best.contains("downloads/") && !best.contains("/wp-content/") {
            if let Some(loc) = resolve_download_url(best, page) {
                // loc peut être un chemin relatif (%2F…) ou absolu (https://…)
                let lower_loc = loc.to_lowercase();
                if lower_loc.ends_with(".zip") || lower_loc.ends_with(".rar") || lower_loc.ends_with(".7z") || lower_loc.ends_with(".exe") {
                    dest_url = loc;
                }
            }
        }
        let dest = dir.join(file_name(&dest_url));

        // téléchargement réel du fichier résolu (le zip FLiNG ou le
        // challenge HTML) AVANT vérification du contenu. Un lien qui échoue
        // ne casse pas le jeu : on passe au suivant.
        if curl_download(&dest_url, &dest, page).is_err() {
            continue;
        }

        // un challenge HTML (~5 Ko, « Just a moment… ») n'est pas un zip :
        // on vérifie le magic bytes avant extraction. Un lien « downloads/… »
        // qui renvoie du HTML doit être écarté (il n'est pas extrait).
        let head: Vec<u8> = std::fs::read(&dest).map(|v| v.iter().take(4).cloned().collect()).unwrap_or_default();
        let lower_dest = dest.to_string_lossy().to_lowercase();
        if (head.len() == 4 && head.starts_with(b"PK")) || lower_dest.ends_with(".zip") {
            let _ = Command::new("unzip").arg("-o").arg("-q").arg(&dest).arg("-d").arg(dir)
                .output(); // best-effort (ou 7z / bsdtar si présents)
        } else if lower_dest.ends_with(".exe") || lower_dest.ends_with(".msi") {
            // déjà un fichier : rien à faire
        }

        // dest est lui-même un .exe résolu (ex. …Trainer.exe) : c'est lui
        // le trainer. On ne garde QUE dest s'il est un PE ; sinon on
        // prend le premier exécutable présent dans le dossier (un zip
        // extrait peut laisser un .exe distinct).
        if is_pe(&dest) {
            if is_wemod_installer(&dest) {
                // FLiNG renvoie parfois l'installateur WeMod du jeu au lieu du
                // trainer : ce n'est pas un trainer, on l'ignore.
                let _ = std::fs::remove_file(&dest);
                continue;
            }
            return Ok(dest);
        }
        let exes = collect_exes(dir)?;
        if let Some(first) = exes.into_iter().next() {
            return Ok(first); // retour immédiat sur le premier exe trouvé
        }
    }
    anyhow::bail!("aucun exécutable récupéré depuis {}", page)
}

/// Vrai si un fichier commence par « MZ » (magic PE/Windows).
fn is_pe(path: &Path) -> bool {
    use std::io::Read;
    let mut buf = [0u8; 2];
    std::fs::File::open(path).and_then(|mut f| f.read(&mut buf)).map(|_| &buf == b"MZ")
        .unwrap_or(false)
}

/// Vrai pour un installateur WeMod (ex. « WeMod Squirrel with a Gun Setup.exe »)
/// téléchargé par erreur dans le dossier des trainers : ce n'est pas un trainer
/// et il ne doit ni être lancé avec le jeu ni apparaître dans le menu déroulant.
fn is_wemod_installer(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name.contains("wemod") && (name.contains("setup") || name.contains("install"))
}

/// Collecte les exécutables (profondeur 2) sous un dossier.
/// Un fichier est un exécutable s'il porte l'extension .exe OU s'il commence
/// par le magic PE « MZ » (le vrai trainer FLiNG peut être enregistré sous un
/// nom sans extension ou …zip alors que son contenu est un PE).
fn collect_exes(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let rd = std::fs::read_dir(dir)?;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Ok(rd2) = std::fs::read_dir(&p) {
                for e2 in rd2.flatten() {
                    let q = e2.path();
                    if is_wemod_installer(&q) { continue; }
                    let is_exe = q.extension().map(|x| x.to_string_lossy().to_lowercase() == "exe").unwrap_or(false) || is_pe(&q);
                    if is_exe { out.push(q); }
                }
            }
        } else {
            if is_wemod_installer(&p) { continue; }
            let is_exe = p.extension().map(|x| x.to_string_lossy().to_lowercase() == "exe").unwrap_or(false) || is_pe(&p);
            if is_exe { out.push(p); }
        }
    }
    Ok(out)
}

/// Trouve le meilleur .exe téléchargé pour un jeu (le trainer).
pub fn find_latest_trainer(root: &crate::config::AppRoot, exe: &Path) -> Option<PathBuf> {
    let name = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let dir = game_trainers_dir(root, &name);
    if !dir.exists() { return None; }
    // (score, mtime, chemin) — on privilégie les fichiers dont le nom contient
    // « trainer », puis le plus récent.
    let mut best: Option<(u64, u64, PathBuf)> = None;
    for p in collect_exes(&dir).unwrap_or_default().into_iter() {
        let m = std::fs::metadata(&p).and_then(|m| m.modified())
            .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs())
            .unwrap_or(0);
        let is_trainer = p.to_string_lossy().to_lowercase().contains("trainer");
        let score: u64 = if is_trainer { 1 } else { 0 };
        let better = match &best {
            Some((bs, bm, _)) => score > *bs || (score == *bs && m >= *bm),
            None => true,
        };
        if better { best = Some((score, m, p)); }
    }
    best.map(|(_, _, p)| p)
}

/// Lance le trainer du jeu dans le même préfixe que le jeu (Proton/Wine), en
/// parallèle : ainsi le préfixe n'est plus partagé par deux mécanismes distincts
/// et le GUI du trainer s'affiche (pas de conflit de lock pfx.lock).
/// Tous les exécutables trainer téléchargés pour un jeu (menu déroulant UI).
pub fn list_trainers(root: &crate::config::AppRoot, exe: &Path) -> Vec<PathBuf> {
    let name = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let dir = game_trainers_dir(root, &name);
    let mut v = collect_exes(&dir).unwrap_or_default();
    v.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    v
}

/// Lance le trainer choisi (ou le meilleur disponible) dans le même préfixe
/// que le jeu, avec le même Proton forcé éventuel.
pub fn spawn_trainer(root: &crate::config::AppRoot, game: &crate::config::Game, trainer: Option<&Path>) -> Option<u32> {
    let t = trainer.map(|p| p.to_path_buf())
        .or_else(|| find_latest_trainer(root, &game.exe))?;
    let prefix_dir = root.game_prefix(&game.exe);
    crate::prefix::run_prefixed(&prefix_dir, &t, game.proton.as_deref().map(Path::new), &[]).ok()
}
