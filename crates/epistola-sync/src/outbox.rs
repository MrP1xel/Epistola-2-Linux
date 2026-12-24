//! Construction des messages sortants et mise en file. Fonctionne hors ligne.

use crate::{Error, Result};
use epistola_core::compose::{Draft, markdown_to_html};
use epistola_core::{AccountId, Address, FolderRole, MessageId, mime, rich, text};
use epistola_store::{BodyUpdate, NewMessage, PendingKind, Scheduled, Store, now};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, Message, MultiPart, SinglePart};
use std::path::{Path, PathBuf};

fn mailbox(a: &Address) -> Result<Mailbox> {
    let addr = a.addr.parse().map_err(|_| Error::Refused(format!("Adresse invalide : {}", a.addr)))?;
    Ok(Mailbox::new(a.name.clone(), addr))
}

/// Construit le message. Avec `keep_bcc`, les Cci restent lisibles (brouillon seulement).
fn build(from: &Address, d: &Draft, header_id: &str, keep_bcc: bool) -> Result<Vec<u8>> {
    let refused = |e: &dyn std::fmt::Display| Error::Refused(e.to_string());
    let mut b = Message::builder()
        .from(mailbox(from)?)
        .message_id(Some(format!("<{header_id}>")))
        .subject(d.subject.clone())
        .date_now();
    for a in &d.to {
        b = b.to(mailbox(a)?);
    }
    for a in &d.cc {
        b = b.cc(mailbox(a)?);
    }
    if let Some(id) = &d.in_reply_to {
        b = b.in_reply_to(format!("<{id}>"));
    }
    if !d.references.is_empty() {
        b = b.references(d.references.iter().map(|r| format!("<{r}>")).collect::<Vec<_>>().join(" "));
    }
    if keep_bcc && !d.bcc.is_empty() {
        b = b.keep_bcc();
        for a in &d.bcc {
            b = b.bcc(mailbox(a)?);
        }
    }
    // Enveloppe fournie à part : un message avec seulement des Cci est valable.
    let everyone = d.to.iter().chain(&d.cc).chain(&d.bcc).map(|a| mailbox(a).map(|m| m.email)).collect::<Result<Vec<_>>>()?;
    let sender = mailbox(from)?.email;
    let to = if everyone.is_empty() { vec![sender.clone()] } else { everyone };
    b = b.envelope(lettre::address::Envelope::new(Some(sender), to).map_err(|e| refused(&e))?);

    let (body, images) = match &d.html {
        Some(h) => rich::detach_images(&rich::clean(h), header_id),
        None => (markdown_to_html(&d.body), Vec::new()),
    };
    let html = format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body>{body}</body></html>");
    let alternative = if images.is_empty() {
        MultiPart::alternative_plain_html(d.body.clone(), html)
    } else {
        let mut related = MultiPart::related().singlepart(SinglePart::html(html));
        for i in images {
            let kind = ContentType::parse(&i.mime).map_err(|e| refused(&e))?;
            related = related.singlepart(Attachment::new_inline(i.cid).body(i.data, kind));
        }
        MultiPart::alternative().singlepart(SinglePart::plain(d.body.clone())).multipart(related)
    };
    let message = if d.attachments.is_empty() {
        b.multipart(alternative)
    } else {
        let mut mixed = MultiPart::mixed().multipart(alternative);
        for path in &d.attachments {
            mixed = mixed.singlepart(attach(path)?);
        }
        b.multipart(mixed)
    };
    Ok(message.map_err(|e| refused(&e))?.formatted())
}

fn attach(path: &Path) -> Result<SinglePart> {
    let data = std::fs::read(path).map_err(|e| Error::Refused(format!("Pièce jointe {} : {e}", path.display())))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "piece-jointe".into());
    let kind = match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("txt" | "md" | "log") => "text/plain; charset=utf-8",
        Some("ics") => "text/calendar; charset=utf-8",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    };
    Ok(Attachment::new(name).body(data, ContentType::parse(kind).expect("type constant valide")))
}

fn new_id(from: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let domain = from.rsplit_once('@').map_or("localhost", |(_, d)| d);
    format!("{nanos:x}.{:x}@{domain}", std::process::id())
}

fn write_eml(dir: &Path, header_id: &str, suffix: &str, eml: &[u8]) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    // Nom unique par version : une file en attente garde la sienne.
    let stamp = new_id("x@x").replace(['@', '/'], "-");
    let name = mime::safe_filename(&format!("{}-{stamp}{suffix}.eml", header_id.replace('@', "-")));
    let path = dir.join(name);
    std::fs::write(&path, eml)?;
    Ok(path)
}

/// Met un message en file d'envoi. Renvoie l'identifiant à annuler dans le délai.
pub fn queue_send(store: &mut Store, dir: &Path, account: AccountId, d: &Draft, draft_id: Option<String>, delay: i64) -> Result<i64> {
    let a = store.account(account)?;
    let recipients: Vec<String> = d.to.iter().chain(&d.cc).chain(&d.bcc).map(|a| a.addr.clone()).collect();
    if recipients.is_empty() {
        return Err(Error::Refused("Ajoute au moins un destinataire".into()));
    }
    let from = Address::new(a.display_name.as_deref(), &a.address);
    let id = new_id(&a.address);
    let path = write_eml(dir, &id, "", &build(&from, d, &id, false)?)?;
    Ok(store.enqueue(
        account,
        None,
        &PendingKind::Send { eml_path: path.to_string_lossy().into_owned(), from: a.address, recipients, not_before: now() + delay, draft_id },
    )?)
}

/// Enregistre un brouillon, localement tout de suite et en file vers le serveur.
/// Renvoie son identifiant, à repasser pour remplacer cette version.
pub fn save_draft(store: &mut Store, dir: &Path, account: AccountId, d: &Draft, previous: Option<String>) -> Result<String> {
    let a = store.account(account)?;
    let from = Address::new(a.display_name.as_deref(), &a.address);
    let id = previous.unwrap_or_else(|| new_id(&a.address));
    let eml = build(&from, d, &id, true)?;
    let path = write_eml(dir, &id, "-brouillon", &eml)?.to_string_lossy().into_owned();
    let folder = store.role_folder(account, FolderRole::Drafts)?;
    store.remove_local_draft(account, &id)?;
    let parsed = mime::parse(&eml).unwrap_or_default();
    let new = NewMessage {
        folder_id: folder,
        snippet: text::snippet(&d.body, 160),
        received: now(),
        size: eml.len() as i64,
        is_read: true,
        is_draft: true,
        headers: parsed.headers,
        ..Default::default()
    };
    if let Some(&row) = store.ingest(account, folder, &[new])?.first() {
        store.save_body(row, &BodyUpdate { text: parsed.text, html: parsed.html, eml_path: Some(path.clone()), attachments: parsed.attachments, authenticated: None })?;
    }
    store.enqueue(account, None, &PendingKind::SaveDraft { eml_path: path, header_id: id.clone() })?;
    Ok(id)
}

pub fn discard_draft(store: &mut Store, account: AccountId, header_id: &str) -> Result<()> {
    store.remove_local_draft(account, header_id)?;
    store.enqueue(account, None, &PendingKind::DeleteDraft { header_id: header_id.to_owned() })?;
    Ok(())
}

/// Reprend un brouillon enregistré. Ses pièces jointes sont extraites dans `dir`.
pub fn read_draft(store: &Store, id: MessageId, dir: &Path) -> Result<(Draft, Option<String>)> {
    let m = store.message(id)?;
    let path = m.eml_path.as_ref().ok_or_else(|| Error::Refused("Ce brouillon n'est pas encore téléchargé".into()))?;
    from_eml(&std::fs::read(path)?, dir, &id.to_string())
}

/// Reprend un envoi programmé, après l'avoir retiré de la file. `None` : trop tard.
pub fn reopen_scheduled(store: &mut Store, s: &Scheduled, dir: &Path) -> Result<Option<Draft>> {
    let raw = std::fs::read(&s.eml_path)?;
    let (mut d, _) = from_eml(&raw, dir, &format!("envoi-{}", s.id))?;
    // Les Cci ne sont que dans l'enveloppe.
    d.bcc = s.recipients.iter().filter(|r| !d.to.iter().chain(&d.cc).any(|a| a.addr == **r)).map(|r| Address::new(None, r)).collect();
    if !store.cancel_pending(s.id)? {
        return Ok(None);
    }
    let _ = std::fs::remove_file(&s.eml_path);
    Ok(Some(d))
}

fn from_eml(raw: &[u8], dir: &Path, key: &str) -> Result<(Draft, Option<String>)> {
    let p = mime::parse(raw).ok_or_else(|| Error::Refused("Brouillon illisible".into()))?;
    let mut attachments = Vec::new();
    for (i, a) in p.attachments.iter().filter(|a| !a.is_inline).enumerate() {
        let sub = dir.join(format!("brouillon-{key}-{i}"));
        std::fs::create_dir_all(&sub)?;
        let file = sub.join(&a.filename);
        std::fs::write(&file, mime::attachment_bytes(raw, a.part).unwrap_or_default())?;
        attachments.push(file);
    }
    let h = p.headers;
    let bcc = mime::bcc(raw);
    let html = p.html.map(|h| rich::clean(&rich::attach_images(&h, &mime::inline_images(raw))));
    let in_reply_to = h.references.last().cloned();
    Ok((
        Draft { to: h.to, cc: h.cc, bcc, subject: h.subject, body: p.text.unwrap_or_default().replace("\r\n", "\n"), html, in_reply_to, references: h.references, attachments },
        h.message_id,
    ))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatted_body_keeps_its_images() {
        let html = "<div style=\"color:red\">Voilà <img src=\"data:image/png;base64,QUJD\"></div>";
        let d = Draft { to: vec![Address::new(None, "a@x.test")], body: "Voilà".into(), html: Some(html.into()), ..Default::default() };
        let sent = build(&Address::new(None, "moi@x.test"), &d, "2@x", false).unwrap();
        let p = mime::parse(&sent).unwrap();
        assert_eq!(p.text.as_deref().map(str::trim), Some("Voilà"));
        assert!(p.attachments.iter().all(|a| a.is_inline), "{:?}", p.attachments);
        let back = rich::clean(&rich::attach_images(&p.html.unwrap(), &mime::inline_images(&sent)));
        assert_eq!(back.trim(), html);
    }

    #[test]
    fn bcc_stays_out_of_sent_mail_but_in_drafts() {
        let d = Draft { bcc: vec![Address::new(None, "secret@x.test")], subject: "Été".into(), body: "**Oui**\nnon".into(), in_reply_to: Some("1@x".into()), references: vec!["0@x".into(), "1@x".into()], ..Default::default() };
        let from = Address::new(Some("Zoé"), "moi@x.test");
        let sent = build(&from, &d, "2@x", false).unwrap();
        assert!(!String::from_utf8_lossy(&sent).contains("secret"));
        let p = mime::parse(&sent).unwrap();
        assert_eq!(p.headers.message_id.as_deref(), Some("2@x"));
        assert_eq!(p.headers.references, ["0@x", "1@x"]);
        assert_eq!(p.headers.subject, "Été");
        assert_eq!(p.headers.from.name.as_deref(), Some("Zoé"));
        assert!(p.html.unwrap().contains("<strong>Oui</strong>"));
        assert_eq!(mime::bcc(&build(&from, &d, "2@x", true).unwrap())[0].addr, "secret@x.test");
    }
}
