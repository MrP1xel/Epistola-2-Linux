//! Désinscription d'une liste : RFC 2369 (adresses) et RFC 8058 (en un clic).

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Way {
    /// Requête sans page à visiter.
    OneClick(String),
    Mail { to: String, subject: String, body: String },
    /// Page où il faut confirmer soi-même.
    Page(String),
}

/// Corps exigé par la RFC 8058.
pub const ONE_CLICK: &str = "List-Unsubscribe=One-Click";

/// Meilleur moyen annoncé par `List-Unsubscribe`. `one_click` : le message porte aussi `List-Unsubscribe-Post`.
pub fn parse(header: &str, one_click: bool) -> Option<Way> {
    // L'en-tête peut être replié n'importe où, y compris dans une adresse.
    let links: Vec<String> = header.split('<').skip(1).filter_map(|p| p.split_once('>')).map(|(l, _)| l.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect()).collect();
    let web = |l: &&String| l.to_ascii_lowercase().starts_with("https://") && public_host(l);
    let page = links.iter().find(web);
    if let Some(l) = page.filter(|_| one_click) {
        return Some(Way::OneClick(l.clone()));
    }
    let mail = links.iter().filter(|l| l.to_ascii_lowercase().starts_with("mailto:")).find_map(|l| mailto(&l[7..]));
    mail.or_else(|| page.or(links.iter().find(|l| l.to_ascii_lowercase().starts_with("http://") && public_host(l))).cloned().map(Way::Page))
}

pub fn announces_one_click(raw: &[u8]) -> bool {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").or_else(|| raw.windows(2).position(|w| w == b"\n\n")).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end])
        .lines()
        .any(|l| l.split_once(':').is_some_and(|(n, v)| n.trim().eq_ignore_ascii_case("list-unsubscribe-post") && v.trim().eq_ignore_ascii_case(ONE_CLICK)))
}

/// Un mail ne doit pas pouvoir viser une machine du réseau local.
pub fn public_host(url: &str) -> bool {
    let authority = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("").to_ascii_lowercase();
    let last = host.rsplit('.').next().unwrap_or("");
    host.contains('.') && last.chars().any(|c| c.is_ascii_alphabetic()) && !matches!(last, "local" | "localhost" | "internal" | "lan" | "home" | "arpa")
}

fn mailto(rest: &str) -> Option<Way> {
    let (to, query) = rest.split_once('?').unwrap_or((rest, ""));
    let to = decode(to);
    // Un seul destinataire : sinon l'en-tête ferait écrire à n'importe qui.
    if to.matches('@').count() != 1 || to.contains([',', ';', ' ']) {
        return None;
    }
    let field = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| decode(v));
    let line = |v: String| v.replace(['\r', '\n'], " ");
    Some(Way::Mail { to, subject: field("subject").map_or("unsubscribe".into(), line), body: field("body").unwrap_or_else(|| "unsubscribe".into()) })
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_way_first() {
        let both = "<mailto:stop@liste.test?subject=stop%20moi>,\r\n <https://liste.test/u?id=1>";
        assert_eq!(parse(both, true), Some(Way::OneClick("https://liste.test/u?id=1".into())));
        assert_eq!(parse(both, false), Some(Way::Mail { to: "stop@liste.test".into(), subject: "stop moi".into(), body: "unsubscribe".into() }));
        assert_eq!(parse("<https://liste.test/u>", false), Some(Way::Page("https://liste.test/u".into())));
        for bad in ["", "<ftp://x.test>", "<https://127.0.0.1/x>", "<https://routeur.local/x>", "<https://localhost/x>", "<mailto:a@x.test,b@y.test>"] {
            assert_eq!(parse(bad, true), None, "{bad}");
        }
    }

    #[test]
    fn one_click_must_be_a_header() {
        assert!(announces_one_click(b"Subject: a\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\r\ncorps"));
        assert!(!announces_one_click(b"Subject: a\r\n\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n"));
    }
}
