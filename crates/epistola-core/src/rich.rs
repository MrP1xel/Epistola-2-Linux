//! Corps mis en forme d'un message qu'on écrit : du HTML limité, relu à chaque étape.

use crate::compose::markdown_to_html;
use crate::html::escape;
use crate::signature::{self, Signature};
use ammonia::Builder;
use base64::Engine;
use std::borrow::Cow;
use std::collections::HashMap;

const QUOTE: &str = "<blockquote style=\"margin:0 0 0 .6ex;border-left:2px solid #c9b48a;padding-left:1.2ex\">";

/// Script de la zone de rédaction. Il annonce ses changements à `webkit.messageHandlers.editor`.
pub const EDITOR_JS: &str = include_str!("../../../data/editor.js");

/// Classe qui dit quelle signature enregistrée se trouve là.
pub fn signature_class(id: i64) -> String {
    format!("ep-signature ep-sig-{id}")
}

/// Contenu du bloc de signature, sans son enveloppe.
pub fn signature_html(body: &str) -> String {
    format!("-- <br>{}", markdown_to_html(body.trim_end()))
}

/// Prépare l'éditeur à partir d'un texte : message, signature, puis citation.
pub fn from_text(body: &str, known: &[Signature]) -> String {
    let (own, quoted) = body.split_at(signature::slot(body));
    let (text, sign) = match signature::find(own) {
        Some(s) => (signature::replace(own, None), Some(s)),
        None => (own.to_owned(), None),
    };
    let mut out = String::new();
    let text = text.trim_end();
    if text.is_empty() {
        out += "<div><br></div>";
    }
    out += &markdown_to_html(text);
    if let Some(s) = sign {
        let class = known.iter().find(|k| k.body.trim_end() == s).map_or("ep-signature".to_owned(), |k| signature_class(k.id));
        out += &format!("<div><br></div><div class=\"{class}\">{}</div>", signature_html(s));
    }
    // De quoi écrire sous la signature sans entrer dedans.
    out += "<div><br></div>";
    out += &quote_html(quoted);
    out
}

/// Citation « > » en blocs imbriqués ; le reste ligne à ligne, sans y lire de Markdown.
fn quote_html(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for line in text.trim_end().lines() {
        let mut rest = line;
        let mut level = 0;
        while let Some(r) = rest.strip_prefix('>') {
            level += 1;
            rest = r.strip_prefix(' ').unwrap_or(r);
        }
        while depth < level {
            out += QUOTE;
            depth += 1;
        }
        while depth > level {
            out += "</blockquote>";
            depth -= 1;
        }
        out += &if rest.trim().is_empty() { "<div><br></div>".to_owned() } else { format!("<div>{}</div>", escape(rest)) };
    }
    out + &"</blockquote>".repeat(depth)
}

/// Garde la mise en forme utile et rien d'actif, que le texte vienne du clavier ou d'un collage.
pub fn clean(html: &str) -> String {
    Builder::default()
        .add_tags(["font", "u", "center"])
        .add_generic_attributes(["style", "align", "dir", "width", "height", "color", "bgcolor"])
        .add_tag_attributes("font", ["face", "size"])
        .add_tag_attributes("div", ["class"])
        .add_url_schemes(["data", "tel"])
        .link_rel(None)
        .attribute_filter(|element, attribute, value| {
            let v = value.trim_start().to_ascii_lowercase();
            if v.starts_with("data:") && !(element == "img" && attribute == "src" && v.starts_with("data:image/")) {
                return None;
            }
            // Du CSS copié d'une page n'a pas à charger quoi que ce soit chez le destinataire.
            if attribute == "style" && v.contains("url(") {
                return None;
            }
            if attribute == "class" && !v.starts_with("ep-signature") {
                return None;
            }
            Some(Cow::Borrowed(value))
        })
        .clean(html)
        .to_string()
}

/// Version texte d'un corps passé par `clean`, avec les citations marquées « > ».
pub fn to_text(html: &str) -> String {
    let mut out = String::new();
    let mut line = String::new();
    let mut depth = 0;
    let mut flush = |line: &mut String, depth: usize| {
        let text = line.trim_end_matches([' ', '\u{a0}']);
        out.push_str(&">".repeat(depth));
        if depth > 0 && !text.is_empty() {
            out.push(' ');
        }
        // L'espace final fait partie du séparateur de signature.
        out.push_str(if text == "--" { "-- " } else { text });
        out.push('\n');
        line.clear();
    };
    let mut rest = html;
    while !rest.is_empty() {
        let (text, tail) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
        for c in unescape(text).chars() {
            let blank = c.is_ascii_whitespace();
            if !blank || !(line.is_empty() || line.ends_with(' ')) {
                line.push(if blank { ' ' } else { c });
            }
        }
        let end = tail.find('>').map_or(tail.len(), |i| i + 1);
        let (tag, after) = tail.split_at(end);
        rest = after;
        let name = tag.trim_matches(['<', '>', '/']).split([' ', '/']).next().unwrap_or("");
        let closing = tag.starts_with("</");
        match name {
            "br" => flush(&mut line, depth),
            "div" | "p" | "ul" | "ol" | "li" | "blockquote" | "table" | "tr" | "pre" | "center" | "hr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if !line.trim().is_empty() {
                    flush(&mut line, depth);
                    if closing && name == "p" {
                        flush(&mut line, depth);
                    }
                }
                line.clear();
                match (name, closing) {
                    ("blockquote", false) => depth += 1,
                    ("blockquote", true) => depth = depth.saturating_sub(1),
                    ("li", false) => line.push_str("- "),
                    _ => {}
                }
            }
            "td" | "th" if closing => line.push(' '),
            _ => {}
        }
    }
    if !line.trim().is_empty() {
        flush(&mut line, depth);
    }
    out.trim_end().to_owned()
}

/// Les seules entités qui restent après `clean`.
fn unescape(s: &str) -> Cow<'_, str> {
    if s.contains('&') {
        s.replace("&nbsp;", "\u{a0}").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&").into()
    } else {
        s.into()
    }
}

pub struct Image {
    pub cid: String,
    pub mime: String,
    pub data: Vec<u8>,
}

/// Sort les images du texte : beaucoup de messageries n'affichent pas une image en `data:`.
pub fn detach_images(html: &str, id: &str) -> (String, Vec<Image>) {
    const START: &str = "src=\"data:";
    let (mut out, mut images, mut rest) = (String::new(), Vec::<Image>::new(), html);
    while let Some(i) = rest.find(START) {
        let uri = &rest[i + START.len()..];
        let Some(end) = uri.find('"') else { break };
        let decoded = uri[..end].split_once(";base64,").and_then(|(m, d)| Some((m, base64::engine::general_purpose::STANDARD.decode(d.trim()).ok()?)));
        out += &rest[..i];
        if let Some((mime, data)) = decoded {
            let cid = match images.iter().find(|x| x.data == data) {
                Some(same) => same.cid.clone(),
                None => {
                    let cid = format!("image{}.{id}", images.len() + 1);
                    images.push(Image { cid: cid.clone(), mime: mime.to_owned(), data });
                    cid
                }
            };
            out += &format!("src=\"cid:{cid}\"");
        }
        rest = &uri[end + 1..];
    }
    out += rest;
    (out, images)
}

/// Remet les images d'un brouillon dans son texte.
pub fn attach_images(html: &str, inline: &HashMap<String, String>) -> String {
    inline.iter().fold(html.to_owned(), |h, (cid, uri)| h.replace(&format!("\"cid:{}\"", escape(cid)), &format!("\"{uri}\"")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_becomes_blocks_and_comes_back_as_text() {
        let known = [Signature { id: 7, name: "A".into(), body: "**Camille**\n06".into() }];
        let html = from_text("Bonjour\n\n-- \n**Camille**\n06\n\nHier, Claire a écrit :\n> Oui <b>\n>\n> > avant\n", &known);
        assert!(html.contains("ep-sig-7") && html.contains("<strong>Camille</strong>"), "{html}");
        assert_eq!(html.matches("<blockquote").count(), 2);
        assert_eq!(html.matches("</blockquote>").count(), 2);
        assert!(html.contains("Oui &lt;b&gt;"));
        let text = to_text(&clean(&html));
        assert!(text.starts_with("Bonjour"), "{text}");
        assert!(text.contains("-- \nCamille\n06"), "{text:?}");
        assert!(text.contains("> Oui <b>\n>\n>> avant"), "{text:?}");
        assert_eq!(to_text("<div>a&nbsp;&amp; b</div><div><br></div><ul><li>un</li><li>deux</li></ul>c<br>d"), "a\u{a0}& b\n\n- un\n- deux\nc\nd");
    }

    #[test]
    fn formatting_stays_and_active_content_goes() {
        let c = clean("<div style=\"color: rgb(1,2,3)\" class=x onclick=y>a<script>z</script><a href=\"javascript:x\">b</a><font face=Arial>c</font></div><p style=\"background:url(http://t.test/x)\">d</p>");
        assert!(c.contains("color: rgb(1,2,3)") && c.contains("face=\"Arial\""), "{c}");
        for bad in ["onclick", "script", "class", "url("] {
            assert!(!c.contains(bad), "{bad} dans {c}");
        }
    }

    #[test]
    fn images_go_out_as_parts_once() {
        let html = "<img src=\"data:image/png;base64,QUJD\"> et <img src=\"data:image/png;base64,QUJD\" width=\"10\">";
        let (out, images) = detach_images(html, "x@y");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].data, b"ABC");
        assert_eq!(out.matches("cid:image1.x@y").count(), 2);
        let map = HashMap::from([("image1.x@y".to_owned(), "data:image/png;base64,QUJD".to_owned())]);
        assert_eq!(attach_images(&out, &map), html);
    }
}
