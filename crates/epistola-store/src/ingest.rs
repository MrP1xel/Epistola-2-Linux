//! Arrivée des messages du serveur : insertion, fils, classement.

use crate::{Result, Store, now, recount};
use epistola_core::classify::{self, Classification, LearnedRule, Signals};
use epistola_core::mime::Headers;
use epistola_core::*;
use rusqlite::{Connection, OptionalExtension, params};

/// Motif d'un classement fait à la main, jamais recalculé.
const MANUAL: &str = "Classé à la main";

#[derive(Debug, Clone, Default)]
pub struct NewMessage {
    pub folder_id: FolderId,
    pub uid: Option<u32>,
    pub gmail_msgid: Option<u64>,
    pub headers: Headers,
    /// Date de réception, utilisée si l'en-tête Date manque.
    pub received: i64,
    pub snippet: String,
    pub size: i64,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub is_draft: bool,
    pub attachment_names: Vec<String>,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlagUpdate {
    pub uid: u32,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    /// Étiquettes posées sur le message (libellés Gmail ou mots-clés).
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct BodyUpdate {
    pub text: Option<String>,
    pub html: Option<String>,
    pub eml_path: Option<String>,
    pub attachments: Vec<Attachment>,
    pub authenticated: Option<bool>,
}

impl Store {
    /// Enregistre un lot d'un même dossier. Renvoie les messages réellement nouveaux.
    pub fn ingest(&mut self, account: AccountId, folder: FolderId, batch: &[NewMessage]) -> Result<Vec<MessageId>> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let role: Option<String> = tx.query_row("SELECT COALESCE(role, alias) FROM folders WHERE id = ?1", [folder], |r| r.get(0))?;
        let mut added = Vec::new();
        for m in batch {
            if let Some(id) = ingest_one(&tx, account, folder, role.as_deref(), m)? {
                added.push(id);
            }
        }
        recount(&tx, folder)?;
        tx.commit()?;
        Ok(added)
    }

    /// Reporte les drapeaux du serveur, sauf sur un message dont une action locale attend.
    pub fn update_flags(&mut self, folder: FolderId, updates: &[FlagUpdate]) -> Result<bool> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut changed = 0;
        for u in updates {
            changed += tx
                .prepare_cached(
                    "UPDATE messages SET is_read = ?3, is_flagged = ?4, is_answered = ?5
                     WHERE folder_id = ?1 AND uid = ?2 AND (is_read <> ?3 OR is_flagged <> ?4 OR is_answered <> ?5)
                       AND NOT EXISTS (SELECT 1 FROM pending_actions p WHERE p.message_id = messages.id AND p.state IN ('pending','applying'))",
                )?
                .execute(params![folder, u.uid, u.is_read, u.is_flagged, u.is_answered])?;
            changed += sync_labels(&tx, folder, u)?;
        }
        if changed > 0 {
            recount(&tx, folder)?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Retire les messages absents du serveur. `present` doit être triée.
    pub fn remove_missing(&mut self, folder: FolderId, present: &[u32]) -> Result<bool> {
        let gone: Vec<u32> = self.known_uids(folder)?.into_iter().filter(|u| present.binary_search(u).is_err()).collect();
        if gone.is_empty() {
            return Ok(false);
        }
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for uid in gone {
            tx.prepare_cached("DELETE FROM messages WHERE folder_id = ?1 AND uid = ?2")?.execute(params![folder, uid])?;
        }
        recount(&tx, folder)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn known_uids(&self, folder: FolderId) -> Result<Vec<u32>> {
        self.db
            .prepare_cached("SELECT uid FROM messages WHERE folder_id = ?1 AND uid IS NOT NULL ORDER BY uid")?
            .query_map([folder], |r| r.get(0))?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    pub fn save_body(&mut self, id: MessageId, body: &BodyUpdate) -> Result<()> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let snippet = body.text.as_deref().map(|t| text::snippet(t, 160));
        tx.execute(
            "UPDATE messages SET body_text = ?2, body_html = ?3, eml_path = COALESCE(?4, eml_path), body_state = 'cached',
               has_attachment = ?5, snippet = COALESCE(NULLIF(?6, ''), snippet),
               authenticated = COALESCE(?7, authenticated) WHERE id = ?1",
            params![id, body.text, body.html, body.eml_path, body.attachments.iter().any(|a| !a.is_inline), snippet, body.authenticated],
        )?;
        tx.execute("DELETE FROM attachments WHERE message_id = ?1", [id])?;
        for a in &body.attachments {
            tx.execute(
                "INSERT INTO attachments (message_id, filename, mime_type, size, imap_part, content_id, is_inline) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![id, a.filename, a.mime_type, a.size, a.part.to_string(), a.content_id, a.is_inline],
            )?;
        }
        // Le corps peut contenir un signal plus fort que l'en-tête.
        reclassify(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_body_state(&self, id: MessageId, state: &str) -> Result<()> {
        self.db.execute("UPDATE messages SET body_state = ?2 WHERE id = ?1", params![id, state])?;
        Ok(())
    }

    /// Classement choisi à la main pour un message.
    pub fn classify_manually(&mut self, id: MessageId, category: Category, mailbox: Option<SmartMailbox>) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET category = ?2, smart_mailbox = ?3, category_reason = ?4 WHERE id = ?1",
            params![id, category.as_str(), mailbox.map(SmartMailbox::as_str), MANUAL],
        )?;
        Ok(())
    }

    /// Retient une règle pour un expéditeur, après accord explicite.
    pub fn learn_sender(&mut self, address: &str, category: Category, mailbox: Option<SmartMailbox>) -> Result<()> {
        let address = address.to_lowercase();
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO sender_rules (match_kind, pattern, category, smart_mailbox, created_at) VALUES ('address', ?1, ?2, ?3, ?4)
             ON CONFLICT (match_kind, pattern) DO UPDATE SET category = excluded.category, smart_mailbox = excluded.smart_mailbox",
            params![address, category.as_str(), mailbox.map(SmartMailbox::as_str), now()],
        )?;
        reclassify_sender(&tx, &address)?;
        tx.commit()?;
        Ok(())
    }

    /// Règles apprises : motif, catégorie, nombre de mails actuellement concernés.
    pub fn learned_rules(&self) -> Result<Vec<(String, Category, i64)>> {
        let mut st = self.db.prepare(
            "SELECT pattern, category, (SELECT COUNT(*) FROM messages m WHERE m.category_reason = 'Règle apprise : ' || pattern) FROM sender_rules ORDER BY pattern",
        )?;
        let rows = st.query_map([], |r| {
            Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.as_deref().and_then(Category::parse).unwrap_or(Category::Primary), r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn forget_rule(&mut self, pattern: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM sender_rules WHERE pattern = ?1", [pattern])?;
        reclassify_sender(&tx, pattern)?;
        tx.commit()?;
        Ok(())
    }

    /// Après la synchro des envoyés, ressort de l'ombre les correspondants connus.
    pub fn reclassify_known_senders(&mut self) -> Result<bool> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let ids: Vec<MessageId> = tx
            .prepare(
                "SELECT id FROM messages WHERE lower(from_addr) IN (SELECT address FROM known_addresses)
                   AND category IN ('updates','promotions') AND category_reason <> ?1",
            )?
            .query_map([MANUAL], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut changed = false;
        for id in ids {
            changed |= reclassify(&tx, id)?;
        }
        tx.commit()?;
        Ok(changed)
    }
}

fn sync_labels(tx: &Connection, folder: FolderId, u: &FlagUpdate) -> Result<usize> {
    let id: Option<MessageId> = tx
        .prepare_cached(
            "SELECT id FROM messages WHERE folder_id = ?1 AND uid = ?2
               AND NOT EXISTS (SELECT 1 FROM pending_actions p WHERE p.message_id = messages.id AND p.state IN ('pending','applying'))",
        )?
        .query_row(params![folder, u.uid], |r| r.get(0))
        .optional()?;
    let Some(id) = id else { return Ok(0) };
    let wanted = serde_json::to_string(&u.labels)?;
    let removed = tx
        .prepare_cached("DELETE FROM message_labels WHERE message_id = ?1 AND label_id NOT IN (SELECT id FROM labels WHERE name IN (SELECT value FROM json_each(?2)))")?
        .execute(params![id, wanted])?;
    let added = tx
        .prepare_cached(
            "INSERT OR IGNORE INTO message_labels (message_id, label_id)
             SELECT m.id, l.id FROM messages m JOIN labels l ON l.account_id = m.account_id WHERE m.id = ?1 AND l.name IN (SELECT value FROM json_each(?2))",
        )?
        .execute(params![id, wanted])?;
    if added + removed > 0 {
        reclassify(tx, id)?;
    }
    Ok(added + removed)
}

fn ingest_one(tx: &Connection, account: AccountId, folder: FolderId, role: Option<&str>, m: &NewMessage) -> Result<Option<MessageId>> {
    let h = &m.headers;
    if let Some(uid) = m.uid {
        let known: bool = tx.prepare_cached("SELECT EXISTS (SELECT 1 FROM messages WHERE folder_id = ?1 AND uid = ?2)")?.query_row(params![folder, uid], |r| r.get(0))?;
        // Déplacé localement, mais le serveur ne le sait pas encore.
        let leaving: bool = tx
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM pending_actions WHERE account_id = ?1 AND state IN ('pending','applying')
                   AND kind IN ('move','delete_forever') AND json_extract(payload, '$.folder') = ?2 AND json_extract(payload, '$.uid') = ?3)",
            )?
            .query_row(params![account, folder, uid], |r| r.get(0))?;
        if known || leaving {
            return Ok(None);
        }
        // Un message déplacé ou envoyé d'ici attend son nouvel UID.
        if let Some(mid) = &h.message_id {
            let waiting: Option<MessageId> = tx
                .prepare_cached("SELECT id FROM messages WHERE folder_id = ?1 AND uid IS NULL AND message_id = ?2 LIMIT 1")?
                .query_row(params![folder, mid], |r| r.get(0))
                .optional()?;
            if let Some(id) = waiting {
                tx.execute("UPDATE messages SET uid = ?2, gmail_msgid = COALESCE(?3, gmail_msgid) WHERE id = ?1", params![id, uid, m.gmail_msgid.map(|g| g as i64)])?;
                return Ok(None);
            }
        }
    }

    let date = h.date.filter(|d| *d > 0).unwrap_or(m.received);
    // Une date d'en-tête dans le futur ne doit pas bloquer le haut de la liste.
    let date = if m.received > 0 && date > m.received + 86_400 { m.received } else { date };
    let thread = find_thread(tx, account, h, date)?;
    tx.prepare_cached(
        "INSERT INTO messages (account_id, folder_id, uid, gmail_msgid, message_id, thread_id, from_name, from_addr, to_addrs, cc_addrs,
           subject, date, snippet, size, is_read, is_flagged, is_answered, is_draft, has_attachment, list_unsubscribe, authenticated)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
    )?
    .execute(params![
        account, folder, m.uid, m.gmail_msgid.map(|g| g as i64), h.message_id, thread, h.from.name, h.from.addr,
        serde_json::to_string(&h.to)?, serde_json::to_string(&h.cc)?, h.subject, date, m.snippet, m.size,
        m.is_read, m.is_flagged, m.is_answered, m.is_draft, !m.attachment_names.is_empty(), h.list_unsubscribe, h.authenticated,
    ])?;
    let id = tx.last_insert_rowid();
    for (i, r) in h.references.iter().chain(&h.message_id).enumerate() {
        tx.prepare_cached("INSERT OR IGNORE INTO message_refs (message_id, ref, position) VALUES (?1,?2,?3)")?.execute(params![id, r, i as i64])?;
    }
    for label in &m.labels {
        tx.prepare_cached("INSERT OR IGNORE INTO message_labels (message_id, label_id) SELECT ?1, id FROM labels WHERE account_id = ?2 AND name = ?3")?
            .execute(params![id, account, label])?;
    }
    if role == Some("sent") {
        for a in h.to.iter().chain(&h.cc) {
            tx.prepare_cached(
                "INSERT INTO known_addresses (address, name, sent_count) VALUES (?1, ?2, 1)
                 ON CONFLICT (address) DO UPDATE SET sent_count = sent_count + 1, name = COALESCE(name, excluded.name)",
            )?
            .execute(params![a.addr.to_lowercase(), a.name])?;
        }
    } else if !matches!(role, Some("spam" | "drafts" | "trash")) {
        let c = classification(tx, id, h.automatic, &m.attachment_names)?;
        store_classification(tx, id, &c)?;
    }
    Ok(Some(id))
}

fn find_thread(tx: &Connection, account: AccountId, h: &Headers, date: i64) -> Result<i64> {
    let mut threads: Vec<i64> = Vec::new();
    for r in h.references.iter().chain(&h.message_id) {
        let mut st = tx.prepare_cached(
            "SELECT DISTINCT m.thread_id FROM message_refs r JOIN messages m ON m.id = r.message_id
             WHERE r.ref = ?1 AND m.account_id = ?2 AND m.thread_id IS NOT NULL",
        )?;
        for t in st.query_map(params![r, account], |r| r.get(0))? {
            let t = t?;
            if !threads.contains(&t) {
                threads.push(t);
            }
        }
    }
    let Some((&main, others)) = threads.split_first() else {
        tx.prepare_cached("INSERT INTO threads (account_id, subject_norm, last_date) VALUES (?1,?2,?3)")?
            .execute(params![account, text::normalize_subject(&h.subject), date])?;
        return Ok(tx.last_insert_rowid());
    };
    // Ce message relie des morceaux jusque-là séparés.
    for other in others {
        tx.execute("UPDATE messages SET thread_id = ?1 WHERE thread_id = ?2", [main, *other])?;
        tx.execute("DELETE FROM threads WHERE id = ?1", [other])?;
    }
    tx.execute("UPDATE threads SET last_date = MAX(last_date, ?2) WHERE id = ?1", params![main, date])?;
    Ok(main)
}

fn classification(tx: &Connection, id: MessageId, automatic: bool, attachments: &[String]) -> Result<Classification> {
    struct Raw {
        name: Option<String>,
        addr: String,
        subject: String,
        text: String,
        unsubscribe: bool,
    }
    let m = tx
        .prepare_cached("SELECT from_name, from_addr, subject, COALESCE(body_text, snippet), list_unsubscribe IS NOT NULL FROM messages WHERE id = ?1")?
        .query_row([id], |r| {
            Ok(Raw { name: r.get(0)?, addr: r.get(1)?, subject: r.get(2)?, text: r.get(3)?, unsubscribe: r.get(4)? })
        })?;
    let addr = m.addr.to_lowercase();
    let domain = addr.rsplit_once('@').map_or("", |(_, d)| d);
    let learned = tx
        .prepare_cached(
            "SELECT pattern, category, smart_mailbox FROM sender_rules
             WHERE (match_kind = 'address' AND pattern = ?1) OR (match_kind = 'domain' AND pattern = ?2) ORDER BY match_kind LIMIT 1",
        )?
        .query_row([addr.as_str(), domain], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)))
        .optional()?
        .and_then(|(pattern, c, b)| {
            Some(LearnedRule { pattern, category: Category::parse(&c?)?, mailbox: b.as_deref().and_then(SmartMailbox::parse) })
        });
    let labels = labels_of(tx, id)?;
    let exists = |sql: &str| -> Result<bool> { Ok(tx.prepare_cached(sql)?.query_row([&addr], |r| r.get(0))?) };
    // Au-delà, un mot isolé dans un long fil cité ne dit plus rien du message.
    let text: String = m.text.lines().filter(|l| !l.starts_with('>')).flat_map(|l| l.chars().chain(['\n'])).take(4000).collect();
    Ok(classify::classify(&Signals {
        from_name: m.name.as_deref().unwrap_or(""),
        from_addr: &addr,
        subject: &m.subject,
        text: &text,
        attachment_names: attachments,
        labels: &labels,
        list_unsubscribe: m.unsubscribe,
        automatic,
        known_sender: exists("SELECT EXISTS (SELECT 1 FROM known_addresses WHERE address = ?1)")?,
        vip: exists("SELECT EXISTS (SELECT 1 FROM vip_senders WHERE address = ?1)")?,
        learned,
    }))
}

/// Étiquettes d'un message : mots-clés posés, ou dossiers-libellés où il se trouve.
pub(crate) fn labels_of(db: &Connection, id: MessageId) -> Result<Vec<String>> {
    db.prepare_cached(
        "SELECT l.name FROM message_labels ml JOIN labels l ON l.id = ml.label_id WHERE ml.message_id = ?1
         UNION SELECT l.name FROM messages m JOIN labels l ON l.folder_id = m.folder_id WHERE m.id = ?1
         UNION SELECT l.name FROM messages m JOIN messages s ON s.account_id = m.account_id AND s.gmail_msgid = m.gmail_msgid
               JOIN labels l ON l.folder_id = s.folder_id WHERE m.id = ?1",
    )?
    .query_map([id], |r| r.get(0))?
    .map(|r| r.map_err(Into::into))
    .collect()
}

fn store_classification(tx: &Connection, id: MessageId, c: &Classification) -> Result<bool> {
    Ok(tx
        .prepare_cached(
            "UPDATE messages SET category = ?2, smart_mailbox = ?3, category_reason = ?4
             WHERE id = ?1 AND (category IS NOT ?2 OR smart_mailbox IS NOT ?3 OR category_reason IS NOT ?4)",
        )?
        .execute(params![id, c.category.as_str(), c.mailbox.map(SmartMailbox::as_str), c.reason])?
        > 0)
}

pub(crate) fn reclassify(tx: &Connection, id: MessageId) -> Result<bool> {
    let reason: Option<String> = tx.query_row("SELECT category_reason FROM messages WHERE id = ?1", [id], |r| r.get(0))?;
    // Sans motif : message d'un dossier qui n'est pas classé (envoyés, pourriel…).
    let Some(reason) = reason.filter(|r| r != MANUAL) else { return Ok(false) };
    let names: Vec<String> = tx
        .prepare_cached("SELECT filename FROM attachments WHERE message_id = ?1")?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    // L'en-tête d'automatisme n'est pas stocké : son motif en garde la trace.
    let c = classification(tx, id, reason == "Notification automatique", &names)?;
    store_classification(tx, id, &c)
}

fn reclassify_sender(tx: &Connection, address: &str) -> Result<()> {
    let ids: Vec<MessageId> = tx.prepare("SELECT id FROM messages WHERE lower(from_addr) = ?1")?.query_map([address], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for id in ids {
        reclassify(tx, id)?;
    }
    Ok(())
}
