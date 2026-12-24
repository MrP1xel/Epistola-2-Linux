//! Analyse MIME, au-dessus de `mail-parser`.

use crate::model::{Address, Attachment};
use crate::{ics, text};
use base64::Engine;
use mail_parser::{HeaderValue, Message, MessageParser, MimeHeaders, PartType};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Headers {
    pub message_id: Option<String>,
    pub references: Vec<String>,
    pub from: Address,
    pub reply_to: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub date: Option<i64>,
    pub list_unsubscribe: Option<String>,
    pub automatic: bool,
    /// Expéditeur vérifié par le serveur (DMARC ou DKIM). `None` : il n'en dit rien.
    pub authenticated: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub headers: Headers,
    pub text: Option<String>,
    pub html: Option<String>,
    pub attachments: Vec<Attachment>,
    pub invitation: Option<ics::Invitation>,
}

fn addresses(list: Option<&mail_parser::Address>) -> Vec<Address> {
    list.map(|l| {
        l.iter()
            .filter_map(|a| Some(Address::new(a.name.as_deref(), a.address.as_deref()?.trim())))
            .collect()
    })
    .unwrap_or_default()
}

fn ids(value: &HeaderValue) -> Vec<String> {
    match value {
        HeaderValue::Text(t) => vec![t.to_string()],
        HeaderValue::TextList(l) => l.iter().map(|t| t.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// Lit le verdict du serveur de réception pour le domaine de l'expéditeur.
fn authenticated(results: &str, domain: &str) -> Option<bool> {
    // Les commentaires « (2048-bit key; secure) » contiennent des points-virgules.
    let mut depth = 0;
    let clean: String = results
        .to_ascii_lowercase()
        .chars()
        .filter(|c| {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    return false;
                }
                _ => {}
            }
            depth <= 0
        })
        .collect();
    let domain = domain.to_ascii_lowercase();
    let aligned = |d: &str| d == domain || d.ends_with(&format!(".{domain}")) || domain.ends_with(&format!(".{d}"));
    let mut dkim = None;
    for part in clean.split(';').map(str::trim) {
        let property = |name: &str| part.split_whitespace().find_map(|t| t.strip_prefix(name)).map(|v| v.trim_matches('"').rsplit('@').next().unwrap_or(v));
        if let Some(verdict) = part.strip_prefix("dmarc=") {
            match verdict.split_whitespace().next() {
                Some("pass") if property("header.from=").is_none_or(aligned) => return Some(true),
                Some("fail") => return Some(false),
                _ => {}
            }
        } else if part.starts_with("dkim=pass") {
            let signer = property("header.d=").or_else(|| property("header.i="));
            dkim = Some(dkim == Some(true) || signer.is_some_and(aligned));
        }
    }
    dkim
}

fn headers_of(m: &Message) -> Headers {
    let mut references = ids(m.references());
    for id in ids(m.in_reply_to()) {
        if !references.contains(&id) {
            references.push(id);
        }
    }
    let raw = |name: &str| m.header_raw(name).map(|v| v.trim().to_ascii_lowercase());
    let from = addresses(m.from()).into_iter().next().unwrap_or_default();
    // Le premier est celui de notre serveur ; les suivants ont pu être écrits par l'expéditeur.
    let results = m.headers_raw().find(|(name, _)| name.eq_ignore_ascii_case("Authentication-Results")).map(|(_, v)| v);
    Headers {
        authenticated: results.and_then(|r| authenticated(r, from.domain())),
        message_id: m.message_id().map(str::to_owned),
        references,
        from,
        reply_to: addresses(m.reply_to()),
        to: addresses(m.to()),
        cc: addresses(m.cc()),
        subject: m.subject().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "),
        date: m.date().map(|d| d.to_timestamp()),
        list_unsubscribe: m.header_raw("List-Unsubscribe").map(|v| v.trim().to_owned()),
        automatic: raw("Auto-Submitted").is_some_and(|v| v != "no")
            || raw("Precedence").is_some_and(|v| matches!(v.as_str(), "bulk" | "junk" | "auto_reply")),
    }
}

/// Analyse un bloc d'en-têtes seul.
pub fn parse_headers(raw: &[u8]) -> Headers {
    MessageParser::default().parse_headers(raw).map(|m| headers_of(&m)).unwrap_or_default()
}

/// Destinataires cachés, présents seulement dans un brouillon.
pub fn bcc(raw: &[u8]) -> Vec<Address> {
    MessageParser::default().parse_headers(raw).map(|m| addresses(m.bcc())).unwrap_or_default()
}

fn body(m: &Message, html: bool) -> Option<String> {
    let parts: Vec<String> = if html { m.html_bodies().collect::<Vec<_>>() } else { m.text_bodies().collect() }
        .into_iter()
        .filter_map(|p| match (&p.body, html) {
            (PartType::Html(t), true) | (PartType::Text(t), false) => Some(t.to_string()),
            _ => None,
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Texte lisible, dérivé du HTML quand il n'y a pas de version texte.
pub fn plain_text(m: &Message) -> String {
    body(m, false)
        .filter(|t| !t.trim().is_empty())
        .or_else(|| body(m, true).map(|h| html_text(&h)))
        .unwrap_or_default()
}

/// Extrait à partir des en-têtes de contenu et du début, tronqué, du corps.
pub fn preview(headers: &[u8], partial_body: &[u8]) -> String {
    let mut raw = headers.to_vec();
    if !raw.ends_with(b"\r\n\r\n") {
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(partial_body);
    // Sans ses séparateurs de fin, une partie coupée en route resterait encodée.
    let text = String::from_utf8_lossy(&raw).into_owned();
    let boundaries: Vec<&str> = text
        .match_indices("oundary=")
        .map(|(i, m)| &text[i + m.len()..])
        .filter_map(|b| b.strip_prefix('"').map_or_else(|| b.split([';', '\r', '\n', ' ']).next(), |b| b.split('"').next()))
        .collect();
    for b in boundaries.iter().rev() {
        raw.extend_from_slice(format!("\r\n--{b}--\r\n").as_bytes());
    }
    MessageParser::default().parse(&raw).map(|m| text::snippet(&plain_text(&m), 160)).unwrap_or_default()
}

fn mime_type(p: &mail_parser::MessagePart) -> String {
    match (p.content_type(), &p.body) {
        (Some(ct), _) => format!("{}/{}", ct.ctype(), ct.subtype().unwrap_or("octet-stream")).to_ascii_lowercase(),
        (None, PartType::Message(_)) => "message/rfc822".into(),
        _ => "application/octet-stream".into(),
    }
}

/// Type d'une image, retrouvé dans son contenu quand l'expéditeur annonce autre chose.
fn image_type(p: &mail_parser::MessagePart) -> Option<String> {
    let mime = mime_type(p);
    if mime.starts_with("image/") {
        return Some(mime);
    }
    let real = match p.contents() {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => return None,
    };
    Some(real.to_owned())
}

fn part_bytes<'a>(m: &'a Message, index: usize) -> Option<&'a [u8]> {
    let part = m.parts.get(index)?;
    Some(match &part.body {
        PartType::Message(inner) => inner.raw_message(),
        _ => part.contents(),
    })
}

pub fn parse(raw: &[u8]) -> Option<Parsed> {
    let m = MessageParser::default().parse(raw)?;
    let html = body(&m, true);
    let mut out = Parsed { headers: headers_of(&m), text: body(&m, false), ..Default::default() };
    if out.text.as_deref().is_none_or(|t| t.trim().is_empty()) {
        out.text = Some(plain_text(&m));
    }

    let shown = html.as_deref().map(crate::html::used_cids).unwrap_or_default();
    for (index, part) in m.parts.iter().enumerate() {
        let mime = mime_type(part);
        if out.invitation.is_none() && matches!(mime.as_str(), "text/calendar" | "application/ics") {
            out.invitation = ics::parse(&String::from_utf8_lossy(part.contents()));
        }
        if !m.attachments.contains(&(index as u32)) {
            continue;
        }
        let content_id = part.content_id().map(|c| c.trim_matches(['<', '>']).to_owned());
        // Une image n'est « dans le texte » que si le HTML l'affiche vraiment.
        let is_inline = content_id.as_ref().is_some_and(|c| shown.contains(c)) && image_type(part).is_some();
        let filename = part.attachment_name().map(safe_filename).unwrap_or_else(|| match mime.as_str() {
            "text/calendar" => "invitation.ics".into(),
            "message/rfc822" => "message.eml".into(),
            _ => format!("piece-{}.{}", index, mime.rsplit('/').next().unwrap_or("bin")),
        });
        out.attachments.push(Attachment {
            id: 0,
            filename,
            size: part_bytes(&m, index).map_or(0, <[u8]>::len) as i64,
            mime_type: mime,
            part: index,
            content_id,
            is_inline,
        });
    }
    out.html = html;
    Some(out)
}

/// Un nom de pièce jointe ne doit jamais pouvoir désigner un autre dossier.
pub fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { '_' } else { c })
        .collect();
    let mut cleaned = cleaned.trim().trim_start_matches('.').to_owned();
    // Limite des systèmes de fichiers : 255 octets, extension conservée.
    if cleaned.len() > 200 {
        let ext = cleaned.rsplit_once('.').map(|(_, e)| e.to_owned()).filter(|e| e.len() <= 10);
        let mut end = 180;
        while !cleaned.is_char_boundary(end) {
            end -= 1;
        }
        cleaned.truncate(end);
        if let Some(e) = ext {
            cleaned = format!("{cleaned}.{e}");
        }
    }
    if cleaned.is_empty() { "piece-jointe".into() } else { cleaned }
}

/// Contenu décodé d'une pièce jointe.
pub fn attachment_bytes(raw: &[u8], part: usize) -> Option<Vec<u8>> {
    let m = MessageParser::default().parse(raw)?;
    part_bytes(&m, part).map(<[u8]>::to_vec)
}

/// Images intégrées, prêtes à remplacer les liens `cid:`.
pub fn inline_images(raw: &[u8]) -> HashMap<String, String> {
    let Some(m) = MessageParser::default().parse(raw) else { return HashMap::new() };
    m.parts
        .iter()
        .filter_map(|p| {
            let cid = p.content_id()?.trim_matches(['<', '>']).to_owned();
            let mime = image_type(p)?;
            Some((cid, format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(p.contents()))))
        })
        .collect()
}

/// Texte seul d'une version HTML.
pub fn html_text(html: &str) -> String {
    mail_parser::decoders::html::html_to_text(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_verdict() {
        let ok = "mx.test; dkim=pass (2048-bit key; secure) header.d=news.shop.test; dmarc=pass (p=REJECT) header.from=shop.test";
        assert_eq!(authenticated(ok, "shop.test"), Some(true));
        assert_eq!(authenticated("mx; dkim=pass header.d=evil.test; dmarc=none", "shop.test"), Some(false));
        assert_eq!(authenticated("mx; dmarc=fail header.from=shop.test", "shop.test"), Some(false));
        assert_eq!(authenticated("mx; spf=pass", "shop.test"), None);
        let h = parse_headers(b"Authentication-Results: mx; dmarc=fail\r\nAuthentication-Results: faux; dmarc=pass\r\nFrom: a@shop.test\r\n\r\n");
        assert_eq!(h.authenticated, Some(false));
    }

    #[test]
    fn a_truncated_part_is_still_decoded() {
        let head = b"Content-Type: multipart/mixed; boundary=\"ext\"\r\n\r\n";
        let body = b"--ext\r\nContent-Type: multipart/alternative; boundary=in1\r\n\r\n--in1\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nVotre bo=C3=AEte est pr=\r\n=C3=AAte et la sui";
        assert_eq!(preview(head, body), "Votre bo\u{ee}te est pr\u{ea}te et la sui");
    }

    const NESTED: &str = "From: =?ISO-8859-1?Q?H=E9l=E8ne?= <h@exemple.test>\r\nTo: a@b.test, B <c@d.test>\r\n\
Subject: =?utf-8?B?UsOpdW5pb24=?=\r\nMessage-ID: <3@x>\r\nReferences: <1@x> <2@x>\r\nIn-Reply-To: <2@x>\r\n\
Date: Thu, 24 Dec 2026 09:05:00 +0100\r\nContent-Type: multipart/mixed; boundary=A\r\n\r\n\
--A\r\nContent-Type: multipart/related; boundary=B\r\n\r\n\
--B\r\nContent-Type: text/html; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<p>D=E9j=E0 vu</p><img src=\"cid:l@x\">\r\n\
--B\r\nContent-Type: image/png\r\nContent-ID: <l@x>\r\nContent-Transfer-Encoding: base64\r\n\r\nQUJD\r\n--B--\r\n\
--A\r\nContent-Type: application/pdf; name=\"../../facture.pdf\"\r\nContent-Disposition: attachment; filename=\"../../facture.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nUERG\r\n\
--A\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment\r\n\r\nFrom: z@z.test\r\nSubject: dedans\r\n\r\ncorps\r\n\
--A--\r\n";

    #[test]
    fn nested_message() {
        let p = parse(NESTED.as_bytes()).unwrap();
        assert_eq!(p.headers.from, Address::new(Some("Hélène"), "h@exemple.test"));
        assert_eq!(p.headers.subject, "Réunion");
        assert_eq!(p.headers.references, ["1@x", "2@x"]);
        assert_eq!(p.headers.to.len(), 2);
        assert!(p.text.unwrap().contains("Déjà vu"));
        assert!(p.html.unwrap().contains("Déjà vu"));
        let names: Vec<_> = p.attachments.iter().filter(|a| !a.is_inline).map(|a| a.filename.as_str()).collect();
        assert_eq!(names.len(), 2, "{:?}", p.attachments);
        assert!(names.iter().all(|n| !n.contains('/')));
        let pdf = p.attachments.iter().find(|a| a.mime_type == "application/pdf").unwrap();
        assert_eq!(attachment_bytes(NESTED.as_bytes(), pdf.part).unwrap(), b"PDF");
        assert_eq!(inline_images(NESTED.as_bytes())["l@x"], "data:image/png;base64,QUJD");
    }

    /// Structures vues dans de vrais messages : l'image jointe ne doit jamais se perdre.
    #[test]
    fn joined_images_are_never_lost() {
        let image = |headers: &str| format!("Content-Type: image/jpeg; name=\"photo.jpg\"\r\n{headers}Content-Transfer-Encoding: base64\r\n\r\nQUJD\r\n");
        let mixed = |parts: &[&str]| format!("From: a@b.test\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=A\r\n\r\n--A\r\n{}--A--\r\n", parts.join("--A\r\n"));
        let text = "Content-Type: text/plain\r\n\r\nBonjour\r\n";
        let html = "Content-Type: text/html\r\n\r\n<p>Bonjour</p>\r\n";
        let inline = image("Content-Disposition: inline; filename=\"photo.jpg\"\r\n");
        let unread_id = image("Content-Disposition: inline; filename=\"photo.jpg\"\r\nContent-ID: <1@x>\r\n");
        let bare = image("");
        let attached = image("Content-Disposition: attachment; filename=\"photo.jpg\"\r\n");
        for (name, raw) in [
            ("jointe", mixed(&[text, &attached])),
            ("entre deux textes", mixed(&[text, &inline, text])),
            ("après du HTML", mixed(&[html, &inline])),
            ("identifiant jamais utilisé", mixed(&[html, &unread_id])),
            ("sans disposition", mixed(&[text, &bare])),
            ("seule", format!("From: a@b.test\r\nMIME-Version: 1.0\r\n{inline}")),
        ] {
            let p = parse(raw.as_bytes()).unwrap();
            let files: Vec<_> = p.attachments.iter().filter(|a| !a.is_inline).collect();
            assert_eq!(files.len(), 1, "{name} : {:?}", p.attachments);
            assert_eq!(files[0].filename, "photo.jpg", "{name}");
            assert_eq!(attachment_bytes(raw.as_bytes(), files[0].part).unwrap(), b"ABC", "{name}");
        }
    }

    #[test]
    fn preview_from_truncated_body() {
        let h = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n";
        assert_eq!(preview(h, b"Parfait, =C3=A0 14 h alors"), "Parfait, à 14 h alors");
        let h = b"Content-Type: multipart/alternative; boundary=\"b\"\r\n\r\n";
        assert_eq!(preview(h, b"--b\r\nContent-Type: text/plain\r\n\r\nBonjour Je"), "Bonjour Je");
    }

    #[test]
    fn filenames_are_safe() {
        assert_eq!(safe_filename("..\\..//x"), "_..__x");
        assert_eq!(safe_filename("  "), "piece-jointe");
        let long = safe_filename(&format!("{}.pdf", "é".repeat(300)));
        assert!(long.len() < 255 && long.ends_with(".pdf"));
    }
}
