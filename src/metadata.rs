// ============================================================================
// metadata.rs — récupération gratuite des métadonnées et jaquettes (sans clé API)
//   Sources : Steam Store API (français) + fallback GOG Catalog API (fr-FR).
//   Cache local : <root>/metadata/<key>.json et <root>/metadata/<key>.jpg.
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{AppRoot, Game};

const STEAM_HEADER_BASE: &str = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GameMetadata {
    pub source: String,
    pub steam_appid: Option<String>,
    pub short_description: String,
    pub developers: Vec<String>,
    pub publishers: Vec<String>,
    pub genres: Vec<String>,
    pub release_date: String,
    pub metacritic: Option<u32>,
    pub cover_url: Option<String>,
    pub fetched_at: u64,
}

pub fn metadata_dir(root: &AppRoot) -> PathBuf { root.0.join("metadata") }

pub fn metadata_path(root: &AppRoot, exe: &Path) -> PathBuf {
    metadata_dir(root).join(format!("{}.json", root.resolve_game_key(exe)))
}

pub fn cover_path(root: &AppRoot, exe: &Path) -> PathBuf {
    metadata_dir(root).join(format!("{}.jpg", root.resolve_game_key(exe)))
}

/// Affiche verticale haute résolution (`600x900` format boîte Steam Deck / Big Picture)
/// mise en cache localement pour le mode Grille.
pub fn poster_path(root: &AppRoot, exe: &Path) -> PathBuf {
    metadata_dir(root).join(format!("{}_poster.jpg", root.resolve_game_key(exe)))
}

pub fn load_cached(root: &AppRoot, exe: &Path) -> Option<GameMetadata> {
    let raw = std::fs::read_to_string(metadata_path(root, exe)).ok()?;
    serde_json::from_str::<GameMetadata>(&raw).ok()
}

pub fn save_cached(root: &AppRoot, exe: &Path, meta: &GameMetadata) -> Result<()> {
    let raw = serde_json::to_string_pretty(meta).context("sérialisation des métadonnées")?;
    atomic_write_bytes(&metadata_path(root, exe), raw.as_bytes())
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("création de {}", parent.display()))?;
    }
    let fname = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{fname}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, bytes).with_context(|| format!("écriture de {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| {
        let _ = std::fs::remove_file(&tmp);
        format!("remplacement atomique de {}", path.display())
    })
}

/// Récupère les métadonnées (en français) et la jaquette d'un jeu sans clé API
/// (Steam Store puis fallback GOG Catalog), et met le tout en cache sous `<root>/metadata/`.
pub fn fetch_for_game(root: &AppRoot, game: &Game) -> Result<GameMetadata> {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let cover_dst = cover_path(root, &game.exe);

    if let Some(appid) = resolve_steam_appid(&game.exe, &game.name) {
        if let Some(meta) = fetch_steam_metadata(&appid, ts) {
            let fallback = format!("{STEAM_HEADER_BASE}/{appid}/header.jpg");
            let primary = meta.cover_url.as_deref().unwrap_or(&fallback);
            if !download_image(primary, &cover_dst) && primary != fallback {
                let _ = download_image(&fallback, &cover_dst);
            }
            let poster_dst = poster_path(root, &game.exe);
            let hd_poster = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900_2x.jpg");
            let sd_poster = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900.jpg");
            if !download_image(&hd_poster, &poster_dst) {
                let _ = download_image(&sd_poster, &poster_dst);
            }
            save_cached(root, &game.exe, &meta)?;
            return Ok(meta);
        }
    }
    if let Some(meta) = fetch_gog_metadata(&game.name, ts) {
        if let Some(url) = meta.cover_url.as_deref() {
            let _ = download_image(url, &cover_dst);
        }
        save_cached(root, &game.exe, &meta)?;
        return Ok(meta);
    }
    anyhow::bail!("Aucune métadonnée trouvée sur Steam ou GOG pour « {} »", game.name)
}

/// Télécharge l'affiche verticale `600x900` si elle n'est pas encore en cache
/// (utile notamment pour les jeux dont `<key>.json` existait déjà).
pub fn fetch_poster_if_missing(root: &AppRoot, game: &Game) -> bool {
    let dst = poster_path(root, &game.exe);
    if dst.is_file() {
        return true;
    }
    let appid = load_cached(root, &game.exe)
        .and_then(|m| m.steam_appid)
        .or_else(|| resolve_steam_appid(&game.exe, &game.name));
    let Some(appid) = appid else {
        return false;
    };
    let hd_url = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900_2x.jpg");
    if download_image(&hd_url, &dst) {
        return true;
    }
    let sd_url = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900.jpg");
    download_image(&sd_url, &dst)
}

/// Détecte l'AppID Steam exact via `steam_appid.txt`, `appmanifest_*.acf` ou recherche par titre.
pub fn resolve_steam_appid(exe: &Path, title: &str) -> Option<String> {
    if let Some(id) = crate::prefix::steam_appid(exe).filter(|s| s.bytes().all(|b| b.is_ascii_digit())) {
        return Some(id);
    }
    for anc in exe.ancestors().skip(2).take(2) {
        if let Ok(txt) = std::fs::read_to_string(anc.join("steam_appid.txt")) {
            let id = txt.trim();
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                return Some(id.to_string());
            }
        }
    }
    steam_appid_from_manifests(exe).or_else(|| search_steam_store_appid(title))
}

fn steam_appid_from_manifests(exe: &Path) -> Option<String> {
    let steamapps = exe.ancestors().find(|a| a.file_name().is_some_and(|f| f == "steamapps"))?;
    for entry in std::fs::read_dir(steamapps).ok()?.flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") { continue; }
        let Ok(txt) = std::fs::read_to_string(entry.path()) else { continue };
        let (Some(dir), Some(id)) = (vdf_field(&txt, "installdir"), vdf_field(&txt, "appid")) else { continue };
        if !id.is_empty() && exe.starts_with(steamapps.join("common").join(&dir)) {
            return Some(id);
        }
    }
    None
}

fn vdf_field(txt: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    txt.lines().find_map(|line| {
        let rest = &line[line.find(&pat)? + pat.len()..];
        let rest2 = &rest[rest.find('"')? + 1..];
        Some(rest2[..rest2.find('"')?].to_string())
    })
}

fn search_steam_store_appid(title: &str) -> Option<String> {
    let q = title.trim();
    let target = norm(q);
    if target.is_empty() { return None; }
    let url = format!("https://store.steampowered.com/api/storesearch/?term={}&l=french&cc=fr", url_encode(q));
    let v: Value = serde_json::from_str(&curl_text(&url)?).ok()?;
    let items = v.get("items")?.as_array()?;
    if items.is_empty() { return None; }
    let id_of = |it: &Value| {
        it.get("id").and_then(|x| x.as_u64().map(|n| n.to_string()).or_else(|| x.as_str().map(str::to_string)))
    };
    items.iter()
        .find(|it| it.get("name").and_then(Value::as_str).is_some_and(|n| norm(n) == target))
        .and_then(id_of)
        .or_else(|| {
            items.iter().find(|it| {
                let c = it.get("name").and_then(Value::as_str).map(norm).unwrap_or_default();
                !c.is_empty() && (c.contains(&target) || target.contains(&c))
            }).and_then(id_of)
        })
        .or_else(|| id_of(&items[0]))
}

fn fetch_steam_metadata(appid: &str, fetched_at: u64) -> Option<GameMetadata> {
    let url = format!("https://store.steampowered.com/api/appdetails?appids={}&l=french", url_encode(appid));
    parse_steam_appdetails(&curl_text(&url)?, appid, fetched_at)
}

pub fn parse_steam_appdetails(json: &str, appid: &str, fetched_at: u64) -> Option<GameMetadata> {
    let v: Value = serde_json::from_str(json).ok()?;
    let entry = v.get(appid)?;
    if entry.get("success").and_then(Value::as_bool) != Some(true) { return None; }
    let data = entry.get("data")?;
    let short_description = data.get("short_description").and_then(Value::as_str).map(clean_html).unwrap_or_default();
    let release_date = data.get("release_date").and_then(|r| r.get("date")).and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let metacritic = data.get("metacritic").and_then(|m| m.get("score")).and_then(Value::as_u64).map(|s| s as u32);
    let cover_url = data.get("header_image").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
        .or_else(|| Some(format!("{STEAM_HEADER_BASE}/{appid}/header.jpg")));

    Some(GameMetadata {
        source: "Steam".to_string(),
        steam_appid: Some(appid.to_string()),
        short_description,
        developers: string_list(data.get("developers"), "name"),
        publishers: string_list(data.get("publishers"), "name"),
        genres: string_list(data.get("genres"), "description"),
        release_date,
        metacritic,
        cover_url,
        fetched_at,
    })
}

fn fetch_gog_metadata(title: &str, fetched_at: u64) -> Option<GameMetadata> {
    let q = title.trim();
    if q.is_empty() { return None; }
    let url = format!(
        "https://catalog.gog.com/v1/catalog?limit=5&query={}&locale=fr-FR&countryCode=FR&currencyCode=EUR",
        url_encode(q)
    );
    let raw = curl_text(&url)?;
    let mut meta = parse_gog_catalog(&raw, q, fetched_at)?;
    if meta.short_description.is_empty()
        && let Some(prod_id) = extract_gog_product_id(&raw, q)
        && let Some(desc) = fetch_gog_product_description(&prod_id)
    {
        meta.short_description = desc;
    }
    Some(meta)
}

fn extract_gog_product_id(json: &str, query: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let products = v.get("products")?.as_array()?;
    let target = norm(query);
    let prod = products
        .iter()
        .find(|p| p.get("title").and_then(Value::as_str).is_some_and(|t| norm(t) == target))
        .or_else(|| products.first())?;
    prod.get("id").and_then(|id| {
        id.as_str()
            .map(str::to_string)
            .or_else(|| id.as_u64().map(|n| n.to_string()))
    })
}

fn fetch_gog_product_description(prod_id: &str) -> Option<String> {
    let url = format!(
        "https://api.gog.com/products/{}?expand=description&locale=fr-FR",
        url_encode(prod_id)
    );
    let v: Value = serde_json::from_str(&curl_text(&url)?).ok()?;
    let desc = v.get("description")?;
    let raw = desc
        .get("lead")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| desc.get("full").and_then(Value::as_str))?;
    let cleaned = clean_html(raw);
    (!cleaned.is_empty()).then_some(cleaned)
}

pub fn parse_gog_catalog(json: &str, query: &str, fetched_at: u64) -> Option<GameMetadata> {
    let v: Value = serde_json::from_str(json).ok()?;
    let products = v.get("products")?.as_array()?;
    if products.is_empty() { return None; }
    let target = norm(query);
    let prod = products.iter()
        .find(|p| p.get("title").and_then(Value::as_str).is_some_and(|t| norm(t) == target))
        .unwrap_or(&products[0]);
    let short_description = prod.get("shortDescription").or_else(|| prod.get("description"))
        .and_then(Value::as_str).map(clean_html).unwrap_or_default();
    let raw_date = prod.get("releaseDate").or_else(|| prod.get("globalReleaseDate"))
        .and_then(Value::as_str).unwrap_or_default().trim();
    let cover_url = prod.get("coverHorizontal").and_then(Value::as_str)
        .or_else(|| prod.get("coverVertical").and_then(Value::as_str))
        .map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);

    Some(GameMetadata {
        source: "GOG".to_string(),
        steam_appid: None,
        short_description,
        developers: string_list(prod.get("developers"), "name"),
        publishers: string_list(prod.get("publishers"), "name"),
        genres: string_list(prod.get("genres"), "name"),
        release_date: raw_date.split('T').next().unwrap_or(raw_date).to_string(),
        metacritic: None,
        cover_url,
        fetched_at,
    })
}

fn curl_bytes(url: &str, accept: &str) -> Option<Vec<u8>> {
    let out = Command::new("curl")
        .args(["-sfL", "--max-time", "15", "-H", accept, "-A", "copy_launcher", url])
        .output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn curl_text(url: &str) -> Option<String> {
    String::from_utf8(curl_bytes(url, "Accept: application/json")?).ok()
}

fn download_image(url: &str, dst: &Path) -> bool {
    let Some(bytes) = curl_bytes(url, "Accept: image/jpeg,image/png,*/*;q=0.5") else { return false };
    let valid = bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]);
    valid && atomic_write_bytes(dst, &bytes).is_ok()
}

fn string_list(val: Option<&Value>, obj_field: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in val.and_then(Value::as_array).into_iter().flatten() {
        let s = item.as_str().or_else(|| item.get(obj_field).and_then(Value::as_str)).map(clean_html).unwrap_or_default();
        if !s.is_empty() && !out.contains(&s) { out.push(s); }
    }
    out
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Supprime les balises HTML (`<br>`, `<p>`, etc.) et décode les entités HTML courantes.
pub fn clean_html(raw: &str) -> String {
    let (mut no_tags, mut in_tag, mut tag_buf) = (String::with_capacity(raw.len()), false, String::new());
    for ch in raw.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let t = tag_buf.trim().to_ascii_lowercase();
            if t == "br" || t.starts_with("br/") || t.starts_with("br ") || t == "/p" || t == "p" {
                no_tags.push(' ');
            }
        } else if in_tag {
            tag_buf.push(ch);
        } else {
            no_tags.push(ch);
        }
    }
    const ENTITIES: &[(&str, &str)] = &[
        ("&quot;", "\""), ("&#34;", "\""), ("&#39;", "'"), ("&#039;", "'"), ("&apos;", "'"),
        ("&rsquo;", "’"), ("&nbsp;", " "), ("&#160;", " "), ("&lt;", "<"), ("&gt;", ">"),
        ("&ndash;", "–"), ("&mdash;", "—"), ("&hellip;", "…"), ("&amp;", "&"),
    ];
    let mut s = no_tags;
    for (from, to) in ENTITIES {
        if s.contains(from) { s = s.replace(from, to); }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_html_strips_tags_and_decodes_entities() {
        let raw = "<p>Explorez &quot;Core&nbsp;Keeper&quot;<br/>avec l&#39;équipe &amp; vos amis !</p>";
        assert_eq!(clean_html(raw), "Explorez \"Core Keeper\" avec l'équipe & vos amis !");
    }

    #[test]
    fn parses_steam_appdetails_french_response() {
        let sample = r#"{"1621690":{"success":true,"data":{
            "short_description":"Explorez une caverne infinie&nbsp;!<br>Mine &amp; survie.",
            "header_image":"https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1621690/header.jpg",
            "developers":["Pugstorm"],"publishers":["Fireshine Games"],"metacritic":{"score":85},
            "genres":[{"id":"25","description":"Aventure"},{"id":"3","description":"RPG"}],
            "release_date":{"coming_soon":false,"date":"27 août 2024"}
        }}}"#;
        let m = parse_steam_appdetails(sample, "1621690", 1_700_000_000).unwrap();
        assert_eq!((m.source.as_str(), m.steam_appid.as_deref(), m.metacritic), ("Steam", Some("1621690"), Some(85)));
        assert_eq!(m.short_description, "Explorez une caverne infinie ! Mine & survie.");
        assert_eq!((&m.developers[..], &m.genres[..]), (&["Pugstorm".to_string()][..], &["Aventure".into(), "RPG".into()][..]));
    }

    #[test]
    fn parses_gog_catalog_response() {
        let sample = r#"{"products":[{"title":"Cyberpunk 2077","developers":["CD PROJEKT RED"],
            "publishers":["CD PROJEKT RED"],"genres":[{"name":"Jeu de rôle"},{"name":"Action"}],
            "releaseDate":"2020.12.10","coverHorizontal":"https://images.gog-statics.com/cover_h.jpg"}]}"#;
        let m = parse_gog_catalog(sample, "Cyberpunk 2077", 1_700_000_123).unwrap();
        assert_eq!((m.source.as_str(), m.release_date.as_str()), ("GOG", "2020.12.10"));
        assert_eq!(m.genres, vec!["Jeu de rôle", "Action"]);
        assert_eq!(m.cover_url.as_deref(), Some("https://images.gog-statics.com/cover_h.jpg"));
    }

    #[test]
    fn disk_cache_roundtrip() {
        let dir = std::env::temp_dir().join(format!("cl_meta_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, exe) = (AppRoot(dir.clone()), Path::new("/games/CoreKeeper/CoreKeeper.exe"));
        let meta = GameMetadata { source: "Steam".into(), steam_appid: Some("1621690".into()), fetched_at: 42, ..Default::default() };
        save_cached(&root, exe, &meta).unwrap();
        assert_eq!(load_cached(&root, exe).as_ref(), Some(&meta));
        assert!(cover_path(&root, exe).ends_with("metadata/CoreKeeper.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requiert un accès réseau vers Steam Store et GOG Catalog"]
    fn live_fetch_steam_fr_and_gog_fr() {
        let dir = std::env::temp_dir().join(format!("cl_meta_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = AppRoot(dir.clone());

        // 1. Jeu Steam (Core Keeper)
        let g_steam = Game::with_name("Core Keeper", Path::new("/tmp/CoreKeeper.exe"));
        let m_steam = fetch_for_game(&root, &g_steam).expect("Steam FR Core Keeper");
        assert_eq!(m_steam.source, "Steam");
        assert_eq!(m_steam.steam_appid.as_deref(), Some("1621690"));
        assert!(!m_steam.short_description.is_empty());
        assert!(!m_steam.genres.is_empty());
        assert!(cover_path(&root, &g_steam.exe).is_file());

        // 2. Fallback direct GOG FR
        let m_gog = fetch_gog_metadata("The Witcher 3", 1_700_000_000).expect("GOG FR Witcher 3");
        assert_eq!(m_gog.source, "GOG");
        assert!(!m_gog.developers.is_empty());
        assert!(!m_gog.short_description.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
