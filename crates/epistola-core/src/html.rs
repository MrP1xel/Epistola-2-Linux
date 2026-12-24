//! Préparation d'un corps HTML, toujours considéré comme hostile.
//!
//! Trois barrières indépendantes : le nettoyage ici, la politique de contenu
//! (CSP) ajoutée au document, et les réglages de la vue web côté interface.

use ammonia::Builder;
use std::borrow::Cow;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOptions {
    pub remote_images: bool,
    pub dark: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub html: String,
    /// Des images distantes existent et n'ont pas été chargées.
    pub blocked_images: bool,
}

static CID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\bcid:([^"'\s<>)]+)"#).expect("motif constant"));

/// Identifiant tel que l'écrit l'en-tête : sans entité HTML ni encodage d'adresse.
fn cid(reference: &str) -> String {
    let text = reference.replace("&amp;", "&").replace("&quot;", "");
    percent_encoding::percent_decode_str(&text).decode_utf8_lossy().into_owned()
}

/// Images que ce HTML va chercher dans le message.
pub fn used_cids(html: &str) -> HashSet<String> {
    CID.captures_iter(html).map(|c| cid(&c[1])).collect()
}

/// `inline` associe un Content-ID (sans chevrons) à une URI `data:`.
pub fn render(raw: &str, inline: &HashMap<String, String>, opts: RenderOptions) -> Rendered {
    let mut builder = Builder::default();
    builder
        .add_tags(["style", "font", "center", "u", "map", "area"])
        .rm_clean_content_tags(["style"])
        .add_generic_attributes([
            "style", "class", "id", "align", "valign", "width", "height", "bgcolor", "background", "border",
            "cellpadding", "cellspacing", "color", "dir",
        ])
        .add_tag_attributes("font", ["face", "size"])
        .add_url_schemes(["cid", "data", "tel"])
        .link_rel(Some("noreferrer noopener"))
        .attribute_filter(|element, attribute, value| {
            let v = value.trim_start().to_ascii_lowercase();
            // `data:` n'a de sens que pour une image, jamais pour un lien.
            if v.starts_with("data:") && !(element == "img" && attribute == "src" && v.starts_with("data:image/")) {
                return None;
            }
            Some(Cow::Borrowed(value))
        });
    let mut body = builder.clean(raw).to_string();

    if !inline.is_empty() {
        body = CID.replace_all(&body, |c: &regex::Captures| inline.get(&cid(&c[1])).cloned().unwrap_or_else(|| c[0].to_owned())).into_owned();
    }

    let lower = body.to_ascii_lowercase();
    let remote = ["src=\"http", "src=\"//", "background=\"http", "background=\"//", "url(http", "url('http", "url(\"http", "url(&quot;http", "url(//"]
        .iter()
        .any(|p| lower.contains(p));
    let own_background = lower.contains("bgcolor=") || lower.contains("background-color") || lower.contains("background:");

    let images = if opts.remote_images { "img-src data: https: http:" } else { "img-src data:" };
    let theme = match (opts.dark, own_background) {
        (false, _) => "html{background:#FFFDF6;color:#3A2C1E}a{color:#B3312A}",
        (true, false) => "html{background:#1C1611;color:#EFE3CB}a{color:#E0785F}",
        // Mail à fond imposé : inversion des couleurs, images laissées intactes.
        (true, true) => {
            "html{background:#1C1611}body{background:#fff;color:#222;filter:invert(.9) hue-rotate(180deg)}\
             img{filter:invert(1) hue-rotate(180deg)}"
        }
    };
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; {images}\">\
         <style>html{{font:15px/1.5 Cantarell,Inter,sans-serif}}body{{margin:0;padding:4px;overflow-wrap:anywhere}}\
         img{{max-width:100%;height:auto}}{theme}</style></head><body>{body}</body></html>"
    );
    Rendered { html, blocked_images: remote && !opts.remote_images }
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCKED: RenderOptions = RenderOptions { remote_images: false, dark: false };

    fn clean(raw: &str) -> Rendered {
        render(raw, &HashMap::new(), BLOCKED)
    }

    #[test]
    fn active_content_is_removed() {
        let r = clean(
            "<p onclick=\"x()\">ok</p><script>alert(1)</script><iframe src=\"https://e.test\"></iframe>\
             <form action=\"https://e.test\"><input name=p></form><a href=\"javascript:x()\">l</a>\
             <object data=x></object><meta http-equiv=refresh content=\"0;url=https://e.test\"><base href=\"https://e.test\">\
             <a href=\"data:text/html,x\">d</a><svg onload=x()></svg>",
        );
        let body = r.html.split("<body>").nth(1).unwrap();
        for bad in ["onclick", "alert", "iframe", "<form", "<input", "javascript", "<object", "<meta", "<base", "data:", "onload"] {
            assert!(!body.contains(bad), "{bad} dans {body}");
        }
        assert!(body.contains("ok"));
    }

    #[test]
    fn a_style_block_cannot_escape() {
        let r = clean("<style>p{color:red}</style><style></style><script>x</script></style><p>a</p>");
        assert!(!r.html.contains("<script"));
        assert!(r.html.contains("p{color:red}"));
    }

    #[test]
    fn remote_images_are_blocked_and_reported() {
        let raw = "<img src=\"https://t.test/pixel.gif\">";
        let r = clean(raw);
        assert!(r.blocked_images);
        assert!(!r.html.contains("img-src data: https:"));
        let r = render(raw, &HashMap::new(), RenderOptions { remote_images: true, dark: false });
        assert!(!r.blocked_images && r.html.contains("img-src data: https:"));
        assert!(clean("<div style=\"background:url(https://t.test/a.png)\">").blocked_images);
        assert!(!clean("<a href=\"https://t.test\">lien</a>").blocked_images);
    }

    #[test]
    fn inline_images_are_substituted() {
        let map = HashMap::from([("logo@x".to_owned(), "data:image/png;base64,AA".to_owned())]);
        assert!(render("<img src=\"cid:logo@x\">", &map, BLOCKED).html.contains("src=\"data:image/png;base64,AA\""));
        assert!(render("<img src='CID:logo%40x'>", &map, BLOCKED).html.contains("src=\"data:image/png;base64,AA\""));
        assert!(render("<img src=\"cid:logo@xy\">", &map, BLOCKED).html.contains("cid:logo@xy"));
    }
}
