//! Vidéos YouTube et lieux Google Maps cités dans un message.

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Embed {
    Video(String),
    Map(String),
    /// Lien court Google Maps : le lieu n'est connu qu'après redirection.
    ShortMap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Media {
    /// Adresse écrite dans le message.
    pub link: String,
    pub embed: Embed,
}

/// Vidéos et lieux d'un corps texte ou HTML, dans l'ordre et sans doublon.
pub fn find(body: &str, max: usize) -> Vec<Media> {
    let mut out: Vec<Media> = Vec::new();
    let mut rest = body;
    while let Some(i) = ["https://", "http://"].iter().filter_map(|p| rest.find(p)).min() {
        let tail = &rest[i..];
        let end = tail.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']' | '«' | '»')).unwrap_or(tail.len());
        rest = &tail[end..];
        let raw = tail[..end].replace("&amp;", "&").replace("&#38;", "&");
        let Some(m) = classify(raw.trim_end_matches(['.', ',', ';', ':', '!', '?'])) else { continue };
        let same = |o: &Media| if m.embed == Embed::ShortMap { o.link == m.link } else { o.embed == m.embed };
        if !out.iter().any(same) {
            out.push(m);
            if out.len() == max {
                break;
            }
        }
    }
    out
}

pub fn classify(link: &str) -> Option<Media> {
    let url = Url::parse(link).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let param = |names: &[&str]| url.query_pairs().find(|(k, v)| names.contains(&&**k) && !v.trim().is_empty()).map(|(_, v)| v.into_owned());
    let path: Vec<String> = url.path().split('/').filter(|s| !s.is_empty()).map(decode).collect();
    let step = |i: usize| path.get(i).map(String::as_str);
    let found = |embed| Some(Media { link: link.to_owned(), embed });

    let video = match host {
        "youtu.be" => step(0).map(str::to_owned),
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => match step(0) {
            Some("watch") => param(&["v"]),
            Some("shorts" | "embed" | "live" | "v") => step(1).map(str::to_owned),
            _ => None,
        },
        _ => None,
    };
    if let Some(id) = video {
        if id.len() != 11 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let start = param(&["t", "start"]).map_or(0, |t| seconds(&t));
        let start = if start > 0 { format!("&start={start}") } else { String::new() };
        return found(Embed::Video(format!("https://www.youtube-nocookie.com/embed/{id}?rel=0{start}")));
    }

    if host == "maps.app.goo.gl" || (host == "goo.gl" && step(0) == Some("maps")) {
        return found(Embed::ShortMap);
    }
    let google = host.strip_prefix("google.").is_some();
    // Lien passé par la page de redirection de Google.
    if google && step(0) == Some("url") {
        return param(&["q", "url"]).filter(|u| !u.contains("/url?")).and_then(|u| classify(&u));
    }
    if !(host.starts_with("maps.google.") || google && step(0) == Some("maps")) {
        return None;
    }
    let mut place = param(&["q", "query"]);
    let mut zoom = None;
    for (i, s) in path.iter().enumerate() {
        match s.as_str() {
            // Un itinéraire ne s'intègre pas sans clé d'accès Google.
            "dir" => return None,
            "place" | "search" => place = step(i + 1).filter(|p| !p.starts_with('@')).map(|p| p.replace('+', " ")).or(place),
            _ => {
                if let Some(at) = s.strip_prefix('@') {
                    let parts: Vec<&str> = at.split(',').collect();
                    if let ([lat, lng, ..], None) = (parts.as_slice(), &place) {
                        place = Some(format!("{lat},{lng}"));
                    }
                    zoom = parts.get(2).and_then(|z| z.strip_suffix('z')).and_then(|z| z.parse::<f64>().ok());
                }
            }
        }
    }
    let mut map = Url::parse("https://maps.google.com/maps").ok()?;
    map.query_pairs_mut().append_pair("q", place.as_deref()?.trim());
    if let Some(z) = zoom {
        map.query_pairs_mut().append_pair("z", &format!("{}", z as u8));
    }
    map.query_pairs_mut().append_pair("output", "embed");
    found(Embed::Map(map.into()))
}

fn decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let [b, tail @ ..] = rest {
        let hex = |i: usize| tail.get(i).and_then(|b| (*b as char).to_digit(16));
        rest = match (b, hex(0), hex(1)) {
            (b'%', Some(h), Some(l)) => {
                bytes.push((h * 16 + l) as u8);
                &tail[2..]
            }
            _ => {
                bytes.push(*b);
                tail
            }
        };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// « 90 », « 90s » ou « 1h2m30s », en secondes.
fn seconds(t: &str) -> u32 {
    let (mut total, mut n) = (0u32, 0u32);
    for c in t.chars() {
        let unit = match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            c => match c.to_digit(10) {
                Some(d) => {
                    n = n.saturating_mul(10).saturating_add(d);
                    continue;
                }
                None => return 0,
            },
        };
        total = total.saturating_add(n.saturating_mul(unit));
        n = 0;
    }
    total.saturating_add(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn embed(link: &str) -> Option<String> {
        match classify(link)?.embed {
            Embed::Video(u) | Embed::Map(u) => Some(u),
            Embed::ShortMap => Some("court".into()),
        }
    }

    #[test]
    fn videos() {
        let player = "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?rel=0";
        for l in ["https://www.youtube.com/watch?v=dQw4w9WgXcQ&feature=share", "https://youtu.be/dQw4w9WgXcQ?si=abc", "https://m.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.google.com/url?q=https%3A%2F%2Fyoutu.be%2FdQw4w9WgXcQ&sa=D"] {
            assert_eq!(embed(l).as_deref(), Some(player), "{l}");
        }
        assert_eq!(embed("https://youtu.be/dQw4w9WgXcQ?t=1m30s").unwrap(), format!("{player}&start=90"));
        assert_eq!(embed("https://www.youtube.com/@chaine"), None);
        assert_eq!(embed("https://youtube.com.exemple.test/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(embed("https://youtu.be/\"><script>"), None);
    }

    #[test]
    fn maps() {
        assert_eq!(embed("https://www.google.fr/maps/place/Tour+Eiffel/@48.8583701,2.2944813,17z/data=x").unwrap(), "https://maps.google.com/maps?q=Tour+Eiffel&z=17&output=embed");
        assert_eq!(embed("https://www.google.com/maps/@48.85,2.29,12.5z").unwrap(), "https://maps.google.com/maps?q=48.85%2C2.29&z=12&output=embed");
        assert_eq!(embed("https://maps.google.com/?q=Gare+de+Lyon").unwrap(), "https://maps.google.com/maps?q=Gare+de+Lyon&output=embed");
        assert_eq!(embed("https://www.google.com/maps/search/?api=1&query=Lille").unwrap(), "https://maps.google.com/maps?q=Lille&output=embed");
        assert_eq!(embed("https://maps.app.goo.gl/AbC123").as_deref(), Some("court"));
        assert_eq!(embed("https://www.google.com/maps/dir/Paris/Lyon"), None);
        assert_eq!(embed("https://www.google.com/search?q=chat"), None);
    }

    #[test]
    fn found_once_in_order() {
        let html = r#"<a href="https://youtu.be/dQw4w9WgXcQ">https://youtu.be/dQw4w9WgXcQ</a>, <a href="https://maps.google.com/?q=Lille&amp;z=3">carte</a> https://exemple.test"#;
        let m = find(html, 3);
        assert_eq!(m.len(), 2);
        assert!(matches!(m[0].embed, Embed::Video(_)) && matches!(m[1].embed, Embed::Map(_)));
        assert_eq!(find(html, 1).len(), 1);
    }
}
