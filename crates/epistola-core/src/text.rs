//! Petits traitements de texte partagés : normalisation, extraits, dates.

use chrono::{DateTime, Datelike, Local, TimeZone};
use regex::Regex;
use std::sync::LazyLock;

/// Minuscules sans accents, pour comparer des mots français.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'î' | 'ï' | 'í' => out.push('i'),
            'ô' | 'ö' | 'ó' => out.push('o'),
            'ù' | 'û' | 'ü' | 'ú' => out.push('u'),
            'ç' => out.push('c'),
            'œ' => out.push_str("oe"),
            '’' => out.push('\''),
            '\u{a0}' | '\u{202f}' => out.push(' '),
            // Accents combinants (texte en forme décomposée).
            '\u{300}'..='\u{36f}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Objet sans ses préfixes de réponse ou de transfert.
pub fn normalize_subject(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let folded = s.to_ascii_lowercase();
        let Some(prefix) = ["re", "tr", "fwd", "fw", "ref"].iter().find(|p| {
            folded.strip_prefix(**p).is_some_and(|r| r.trim_start().starts_with(':'))
        }) else {
            return s.to_owned();
        };
        let colon = s[prefix.len()..].find(':').expect("vérifié ci-dessus") + prefix.len();
        s = s[colon + 1..].trim_start();
    }
}

/// Extrait d'une ligne pour la liste, sans citations ni blancs répétés.
pub fn snippet(body: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in body
        .lines()
        .filter(|l| !l.trim_start().starts_with('>'))
        .flat_map(str::split_whitespace)
    {
        // Caractères invisibles utilisés par les newsletters pour remplir l'aperçu.
        let word: String = word
            .chars()
            .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{34f}' | '\u{ad}' | '\u{feff}' | '\u{2060}'))
            .collect();
        if word.is_empty() {
            continue;
        }
        let len = word.chars().count() + 1;
        if count + len > max_chars {
            if count == 0 {
                out.extend(word.chars().take(max_chars));
            }
            out.push('…');
            break;
        }
        if count > 0 {
            out.push(' ');
        }
        out.push_str(&word);
        count += len;
    }
    out
}

/// Ce qu'un extrait contenait et qui se montre mieux en pastille qu'en adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Image,
    Map,
    Video,
    Link,
}

/// Retire d'un extrait les adresses web et les noms d'images.
pub fn tidy(snippet: &str) -> (String, Vec<Hint>) {
    static NOISE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\[(?:image|cid|inline)\s*:[^\]]*(?:\]|$)|[<(\[]*(?:https?://|www\.)[^\s<>\]]+[>)\]]*|\b[\w%.-]+\.(?:png|jpe?g|gif|webp|heic)\b").expect("motif constant")
    });
    let mut hints = Vec::new();
    let text = NOISE.replace_all(snippet, |c: &regex::Captures| {
        let found = c[0].to_ascii_lowercase();
        let url = found.trim_start_matches(['<', '(', '[']);
        let hint = if !(url.starts_with("http") || url.starts_with("www.")) {
            Hint::Image
        } else if ["maps.app.goo.gl", "goo.gl/maps", "/maps/", "maps.google.", "/maps?"].iter().any(|m| url.contains(m)) {
            Hint::Map
        } else if ["youtube.com", "youtu.be", "youtube-nocookie.com"].iter().any(|m| url.contains(m)) || (url.ends_with('…') && url.contains("www.youtub")) {
            Hint::Video
        } else {
            Hint::Link
        };
        if !hints.contains(&hint) {
            hints.push(hint);
        }
        " "
    });
    let mut out = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for (a, b) in [(" ,", ","), (" .", "."), ("()", ""), ("[]", ""), ("<>", "")] {
        out = out.replace(a, b);
    }
    let out = out.trim_matches([' ', '|', '-', '…']).to_owned();
    // Un lien ordinaire n'apprend rien quand il reste du texte à lire.
    if !out.is_empty() {
        hints.retain(|h| *h != Hint::Link);
    }
    let cut = snippet.ends_with('…') && !out.is_empty();
    (if cut { out + "…" } else { out }, hints)
}

/// Répare un extrait enregistré avec son encodage (« bo=C3=AEte », « utilis= é »).
pub fn unquote(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let hex = |b: u8| char::from(b).to_digit(16).filter(|_| !b.is_ascii_lowercase()).map(|d| d as u8);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' {
            if let (Some(a), Some(b)) = (bytes.get(i + 1).and_then(|b| hex(*b)), bytes.get(i + 2).and_then(|b| hex(*b))) {
                out.push(a << 4 | b);
                i += 3;
                continue;
            }
            // Coupure de ligne de l'encodage.
            if bytes.get(i + 1) == Some(&b' ') {
                i += 2;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    // Une suite coupée en plein caractère n'a pas à s'afficher.
    String::from_utf8_lossy(&out).trim_end_matches('\u{fffd}').split_whitespace().collect::<Vec<_>>().join(" ")
}

const MONTHS: [&str; 12] = [
    "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre",
    "octobre", "novembre", "décembre",
];

pub fn local(ts: i64) -> DateTime<Local> {
    Local.timestamp_opt(ts, 0).single().unwrap_or_else(Local::now)
}

fn days_ago(ts: i64, now: i64) -> i64 {
    (local(now).date_naive() - local(ts).date_naive()).num_days()
}

/// Titre de groupe dans la liste : AUJOURD'HUI, HIER, puis la date.
pub fn day_label(ts: i64, now: i64) -> String {
    match days_ago(ts, now) {
        0 => "AUJOURD'HUI".into(),
        1 => "HIER".into(),
        _ => long_date(ts, now).to_uppercase(),
    }
}

fn long_date(ts: i64, now: i64) -> String {
    let d = local(ts);
    let month = MONTHS[d.month0() as usize];
    let day = if d.day() == 1 { "1er".to_owned() } else { d.day().to_string() };
    if d.year() == local(now).year() {
        format!("{day} {month}")
    } else {
        format!("{day} {month} {}", d.year())
    }
}

/// Heure courte à droite d'une ligne : 09:05, hier, 12/11, 12/11/25.
pub fn short_time(ts: i64, now: i64) -> String {
    let d = local(ts);
    match days_ago(ts, now) {
        0 => d.format("%H:%M").to_string(),
        1 => "hier".into(),
        _ if d.year() == local(now).year() => d.format("%d/%m").to_string(),
        _ => d.format("%d/%m/%y").to_string(),
    }
}

/// Date lisible dans l'en-tête de lecture.
pub fn full_time(ts: i64, now: i64) -> String {
    let time = local(ts).format("%H:%M");
    match days_ago(ts, now) {
        0 => format!("aujourd'hui à {time}"),
        1 => format!("hier à {time}"),
        -1 => format!("demain à {time}"),
        _ => format!("{} à {time}", long_date(ts, now)),
    }
}

pub fn human_size(bytes: i64) -> String {
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{bytes} o")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.0} Ko", b / 1024.0)
    } else {
        format!("{:.1} Mo", b / 1024.0 / 1024.0).replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_hide_addresses() {
        assert_eq!(tidy("[image: Capture_2026.jpg] https://maps.app.goo.gl/GaVV2r https://www.youtub…"), (String::new(), vec![Hint::Image, Hint::Map, Hint::Video]));
        assert_eq!(tidy("Voir le site <https://x.test/a?b=c> , merci"), ("Voir le site, merci".into(), vec![]));
        assert_eq!(tidy("https://x.test/a"), (String::new(), vec![Hint::Link]));
        assert_eq!(tidy("Photo IMG_12.png et la suite…"), ("Photo et la suite…".into(), vec![Hint::Image]));
    }

    #[test]
    fn stored_encoding_is_repaired() {
        assert_eq!(unquote("Infomaniak =C2=A0 Bienvenue sur votre bo=C3=AEte ! Cloudflare= user"), "Infomaniak Bienvenue sur votre boîte ! Cloudflareuser");
    }

    #[test]
    fn subject_prefixes_are_removed() {
        assert_eq!(normalize_subject("Re: RE : Tr: Réunion"), "Réunion");
        assert_eq!(normalize_subject("Retour colis : demain"), "Retour colis : demain");
        assert_eq!(normalize_subject("Été: re: x"), "Été: re: x");
    }

    #[test]
    fn snippet_skips_quotes_and_truncates() {
        assert_eq!(snippet("Bonjour\n\n> cité\n  à   demain", 100), "Bonjour à demain");
        assert_eq!(snippet("un deux trois quatre", 10), "un deux…");
        assert_eq!(snippet(&"é".repeat(50), 5), "ééééé…");
    }

    #[test]
    fn day_labels() {
        let now = Local.with_ymd_and_hms(2026, 12, 24, 9, 0, 0).unwrap().timestamp();
        assert_eq!(day_label(now - 60, now), "AUJOURD'HUI");
        assert_eq!(day_label(now - 86_400, now), "HIER");
        assert_eq!(short_time(now - 86_400, now), "hier");
        assert_eq!(day_label(now - 23 * 86_400, now), "1ER DÉCEMBRE");
    }
}
