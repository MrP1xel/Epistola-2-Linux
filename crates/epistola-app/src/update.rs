//! Recherche d'une nouvelle version sur les releases GitHub, puis installation du paquet `.deb`.
//!
//! Tout passe par `curl` et `pkexec` : aucune dépendance réseau de plus dans l'application,
//! et l'installation est confirmée par la fenêtre d'authentification du système.

use serde_json::Value;
use std::cmp::Ordering;
use std::process::Command;

const API: &str = "https://api.github.com/repos/MrP1xel/Epistola-2-Linux/releases?per_page=20";
/// Les paquets ne sont téléchargés que depuis les releases du projet.
const DOWNLOADS: &str = "https://github.com/MrP1xel/Epistola-2-Linux/releases/download/";

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// Empreinte `sha256:…` donnée par GitHub, quand elle existe.
    pub digest: Option<String>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Word(String),
}

/// Découpe `2.0.0-alpha.14.2` en numéro (`[2, 0, 0]`) et pré-version (`[alpha, 14, 2]`).
fn parse(version: &str) -> (Vec<u64>, Option<Vec<Part>>) {
    let version = version.trim().trim_start_matches('v');
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let numbers = core.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    let pre = pre.map(|p| p.split('.').map(|s| s.parse().map_or_else(|_| Part::Word(s.to_owned()), Part::Number)).collect());
    (numbers, pre)
}

/// Ordre des versions : `2.0.0-alpha.14` < `2.0.0-alpha.14.2` < `2.0.0-alpha.15` < `2.0.0` < `2.0.1`.
pub fn compare(a: &str, b: &str) -> Ordering {
    let ((na, pa), (nb, pb)) = (parse(a), parse(b));
    let len = na.len().max(nb.len());
    for i in 0..len {
        let order = na.get(i).unwrap_or(&0).cmp(nb.get(i).unwrap_or(&0));
        if order != Ordering::Equal {
            return order;
        }
    }
    match (pa, pb) {
        (None, None) => Ordering::Equal,
        // Une version finale passe devant ses pré-versions.
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(pa), Some(pb)) => pa.cmp(&pb),
    }
}

/// La plus récente des releases publiées qui porte un paquet, si elle dépasse la version installée.
pub fn latest_newer(releases: &Value, current: &str) -> Option<Release> {
    let best = releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| {
            let version = r["tag_name"].as_str()?.trim_start_matches('v').to_owned();
            let asset = r["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with("_amd64.deb")))?;
            let url = asset["browser_download_url"].as_str()?.to_owned();
            if !url.starts_with(DOWNLOADS) {
                return None;
            }
            Some(Release { version, url, digest: asset["digest"].as_str().map(str::to_owned) })
        })
        .max_by(|a, b| compare(&a.version, &b.version))?;
    (compare(&best.version, current) == Ordering::Greater).then_some(best)
}

pub fn curl() -> Command {
    let mut c = Command::new("curl");
    c.args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--user-agent", "epistola2"]);
    c
}

pub fn failure(what: &str, out: &std::process::Output) -> String {
    let detail = String::from_utf8_lossy(&out.stderr);
    let detail = detail.trim();
    if detail.is_empty() { what.to_owned() } else { format!("{what} : {detail}") }
}

/// Interroge GitHub. `Ok(None)` : la version installée est la plus récente. Bloquant.
pub fn check() -> Result<Option<Release>, String> {
    let out = curl()
        .args(["--max-time", "20", "--header", "Accept: application/vnd.github+json", API])
        .output()
        .map_err(|e| format!("curl est introuvable ({e})"))?;
    if !out.status.success() {
        return Err(failure("GitHub est injoignable", &out));
    }
    let releases: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("réponse de GitHub illisible ({e})"))?;
    Ok(latest_newer(&releases, CURRENT))
}

/// Télécharge le paquet, vérifie son empreinte puis l'installe avec les droits administrateur. Bloquant.
pub fn install(release: &Release) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| format!("dossier temporaire impossible ({e})"))?;
    let file = dir.path().join(format!("epistola2_{}_amd64.deb", release.version));
    let out = curl().args(["--max-time", "900", "--output"]).arg(&file).arg(&release.url).output().map_err(|e| format!("curl est introuvable ({e})"))?;
    if !out.status.success() {
        return Err(failure("Téléchargement impossible", &out));
    }
    if let Some(expected) = release.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) {
        let out = Command::new("sha256sum").arg(&file).output().map_err(|e| format!("sha256sum est introuvable ({e})"))?;
        let actual = String::from_utf8_lossy(&out.stdout);
        if actual.split_whitespace().next() != Some(expected) {
            return Err("Le paquet téléchargé est corrompu (empreinte différente), rien n'a été installé".into());
        }
    }
    let out = Command::new("pkexec")
        .args(["env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "install", "-y", "--allow-downgrades"])
        .arg(&file)
        .output()
        .map_err(|e| format!("pkexec est introuvable ({e})"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        // pkexec : 126 = fenêtre fermée ou refusée, 127 = pas d'agent d'authentification.
        Some(126 | 127) => Err("Installation annulée".into()),
        _ => Err(failure("L'installation a échoué", &out)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_are_ordered() {
        let ascending = ["2.0.0-alpha.2", "2.0.0-alpha.14", "2.0.0-alpha.14.2", "2.0.0-alpha.15", "2.0.0-beta.1", "2.0.0", "2.0.1", "2.1.0", "10.0.0"];
        for pair in ascending.windows(2) {
            assert_eq!(compare(pair[0], pair[1]), Ordering::Less, "{} < {}", pair[0], pair[1]);
            assert_eq!(compare(pair[1], pair[0]), Ordering::Greater);
        }
        assert_eq!(compare("v2.0.0", "2.0.0"), Ordering::Equal);
        assert_eq!(compare("2.0", "2.0.0"), Ordering::Equal);
    }

    fn release(tag: &str, draft: bool, deb: bool) -> Value {
        let name = format!("epistola2_{}_amd64.deb", tag.trim_start_matches('v'));
        let assets = if deb { json!([{ "name": name, "browser_download_url": format!("{DOWNLOADS}{tag}/{name}"), "digest": "sha256:abc" }]) } else { json!([]) };
        json!({ "tag_name": tag, "draft": draft, "assets": assets })
    }

    #[test]
    fn the_newest_release_with_a_package_wins() {
        let list = json!([release("v2.0.0-alpha.16", true, true), release("v2.0.0-alpha.15", false, false), release("v2.0.0-alpha.14.2", false, true), release("v2.0.0-alpha.14", false, true)]);
        let found = latest_newer(&list, "2.0.0-alpha.14").expect("une version plus récente");
        assert_eq!(found.version, "2.0.0-alpha.14.2");
        assert_eq!(found.digest.as_deref(), Some("sha256:abc"));
        assert_eq!(latest_newer(&list, "2.0.0-alpha.14.2"), None);
        assert_eq!(latest_newer(&list, "2.0.0"), None);
    }

    #[test]
    fn foreign_downloads_are_refused() {
        let list = json!([{ "tag_name": "v9.0.0", "assets": [{ "name": "epistola2_9.0.0_amd64.deb", "browser_download_url": "https://exemple.test/epistola2_9.0.0_amd64.deb" }] }]);
        assert_eq!(latest_newer(&list, "2.0.0"), None);
    }
}
