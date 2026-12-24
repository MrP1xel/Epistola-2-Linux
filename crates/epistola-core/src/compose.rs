//! Préparation d'une réponse, d'un transfert et du corps HTML envoyé.

use crate::model::Address;
use crate::text;
use pulldown_cmark::{Event, Options, Parser, html as md};
use serde::{Deserialize, Serialize};

/// Brouillon en cours de rédaction, indépendant de l'interface.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub subject: String,
    /// Version texte. Sans `html`, du Markdown léger mis en forme à l'envoi.
    pub body: String,
    /// Corps mis en forme dans la fenêtre de rédaction, images comprises en `data:`.
    #[serde(default)]
    pub html: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub attachments: Vec<std::path::PathBuf>,
}

/// Message auquel on répond.
#[derive(Debug, Clone, Default)]
pub struct Original {
    pub message_id: Option<String>,
    pub references: Vec<String>,
    pub from: Address,
    pub reply_to: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub date: i64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyKind {
    Sender,
    All,
    Forward,
}

pub fn reply(o: &Original, kind: ReplyKind, own_addresses: &[String], now: i64) -> Draft {
    let own = |a: &Address| own_addresses.iter().any(|m| m.eq_ignore_ascii_case(&a.addr));
    let base = text::normalize_subject(&o.subject);
    let when = text::full_time(o.date, now);
    if kind == ReplyKind::Forward {
        let to = o.to.iter().map(|a| a.addr.as_str()).collect::<Vec<_>>().join(", ");
        return Draft {
            subject: format!("Tr: {base}"),
            body: format!(
                "\n\n---------- Message transféré ----------\nDe : {} <{}>\nDate : {when}\nObjet : {}\nÀ : {to}\n\n{}",
                o.from.display(), o.from.addr, o.subject, o.text
            ),
            ..Default::default()
        };
    }
    let mut to = if o.reply_to.is_empty() { vec![o.from.clone()] } else { o.reply_to.clone() };
    // Répondre à son propre message, c'est relancer son destinataire.
    if to.iter().all(own) && !o.to.is_empty() {
        to = o.to.clone();
    }
    let mut cc: Vec<Address> = Vec::new();
    if kind == ReplyKind::All {
        for a in o.to.iter().chain(&o.cc) {
            let seen = to.iter().chain(&cc).any(|t| t.addr.eq_ignore_ascii_case(&a.addr));
            if !own(a) && !seen {
                cc.push(a.clone());
            }
        }
    }
    let mut references = o.references.clone();
    references.extend(o.message_id.clone());
    let quoted: String = o.text.trim_end().lines().map(|l| if l.starts_with('>') { format!(">{l}\n") } else { format!("> {l}\n") }).collect();
    Draft {
        to,
        cc,
        subject: format!("Re: {base}"),
        body: format!("\n\n{}, {} a écrit :\n{quoted}", capitalize(&when), o.from.display()),
        in_reply_to: o.message_id.clone(),
        references,
        ..Default::default()
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// Lit une liste d'adresses saisie. Renvoie la première entrée invalide en erreur.
pub fn parse_addresses(input: &str) -> Result<Vec<Address>, String> {
    let mut out = Vec::new();
    let (mut start, mut quoted) = (0, false);
    let mut pieces = Vec::new();
    for (i, c) in input.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' | ';' if !quoted => {
                pieces.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&input[start..]);
    for piece in pieces.into_iter().map(str::trim).filter(|p| !p.is_empty()) {
        let (name, addr) = match piece.rsplit_once('<') {
            Some((n, a)) => (Some(n.trim().trim_matches('"')), a.trim_end_matches('>').trim()),
            None => (None, piece),
        };
        let valid = addr.split_once('@').is_some_and(|(l, d)| !l.is_empty() && !d.is_empty() && !d.contains('@'))
            && !addr.contains(|c: char| c.is_whitespace() || c.is_control());
        if !valid {
            return Err(piece.to_owned());
        }
        out.push(Address::new(name, addr));
    }
    Ok(out)
}

pub fn format_addresses(list: &[Address]) -> String {
    list.iter()
        .map(|a| match &a.name {
            Some(n) if n.contains([',', ';', '<']) => format!("\"{}\" <{}>", n.replace('"', ""), a.addr),
            Some(n) => format!("{} <{}>", n.replace('"', ""), a.addr),
            None => a.addr.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Markdown léger vers HTML. Le HTML tapé à la main reste du texte.
pub fn markdown_to_html(body: &str) -> String {
    // Collée au texte, la ligne « -- » d'une signature en ferait un titre.
    let body = body.replace("\n-- \n", "\n\n-- \n");
    let events = Parser::new_ext(&body, Options::ENABLE_STRIKETHROUGH).map(|e| match e {
        Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
        // Un retour à la ligne dans un mail est voulu.
        Event::SoftBreak => Event::HardBreak,
        e => e,
    });
    let mut out = String::new();
    md::push_html(&mut out, events);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original() -> Original {
        Original {
            message_id: Some("3@x".into()),
            references: vec!["1@x".into()],
            from: Address::new(Some("Claire"), "claire@exemple.test"),
            to: vec![Address::new(None, "moi@exemple.test"), Address::new(None, "luc@exemple.test")],
            cc: vec![Address::new(None, "CLAIRE@exemple.test")],
            subject: "Re: Réunion".into(),
            text: "Bonjour\n> avant".into(),
            ..Default::default()
        }
    }

    #[test]
    fn reply_all_excludes_self_and_duplicates() {
        let d = reply(&original(), ReplyKind::All, &["Moi@exemple.test".into()], 0);
        assert_eq!(d.subject, "Re: Réunion");
        assert_eq!(d.to[0].addr, "claire@exemple.test");
        assert_eq!(d.cc.iter().map(|a| a.addr.as_str()).collect::<Vec<_>>(), ["luc@exemple.test"]);
        assert_eq!(d.references, ["1@x", "3@x"]);
        assert!(d.body.ends_with("> Bonjour\n>> avant\n"), "{}", d.body);
    }

    #[test]
    fn replying_to_own_message_targets_recipient() {
        let d = reply(&original(), ReplyKind::Sender, &["claire@exemple.test".into()], 0);
        assert_eq!(d.to[0].addr, "moi@exemple.test");
    }

    #[test]
    fn address_input() {
        let l = parse_addresses("a@b.fr; \"Durand, Paul\" <p@d.fr>, ").unwrap();
        assert_eq!(l[1], Address::new(Some("Durand, Paul"), "p@d.fr"));
        assert_eq!(parse_addresses(&format_addresses(&l)).unwrap(), l);
        assert_eq!(parse_addresses("a@b.fr, nope"), Err("nope".into()));
        assert!(parse_addresses("a@b.fr\nBcc: x@y.fr").is_err());
    }

    #[test]
    fn signature_delimiter_is_not_a_heading() {
        let html = markdown_to_html("À demain\n-- \nCamille");
        assert!(!html.contains("<h2") && html.contains("--<br"), "{html}");
    }

    #[test]
    fn markdown_keeps_line_breaks_and_escapes_html() {
        let h = markdown_to_html("**Oui**\nà demain\n\n<script>x</script> et <b>y</b>");
        assert!(h.contains("<strong>Oui</strong><br"), "{h}");
        assert!(!h.contains("<b>"));
        assert!(!h.contains("<script>"));
    }
}
