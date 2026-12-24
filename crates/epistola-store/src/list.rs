//! Lectures de l'interface : listes, détail, compteurs, recherche.

use crate::ingest::labels_of;
use crate::scans::INFECTED;
use crate::{Result, Store, now};
use chrono::Local;
use epistola_core::query::{Expr, Flag};
use epistola_core::*;
use rusqlite::types::Value;
use rusqlite::{Row, params, params_from_iter};
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone)]
pub struct ListQuery {
    /// `None` : tous les comptes.
    pub account: Option<AccountId>,
    pub view: View,
    pub category: Option<Category>,
    pub search: String,
    pub limit: usize,
    pub sort: Sort,
    pub only: Only,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Sender,
    Subject,
    Size,
}

impl Sort {
    pub const ALL: [(Sort, &str, &str); 5] = [
        (Sort::Newest, "newest", "Plus récents d'abord"), (Sort::Oldest, "oldest", "Plus anciens d'abord"), (Sort::Sender, "sender", "Expéditeur"),
        (Sort::Subject, "subject", "Objet"), (Sort::Size, "size", "Plus volumineux d'abord"),
    ];

    fn sql(self) -> &'static str {
        match self {
            Sort::Newest => "m.date DESC, m.id DESC",
            Sort::Oldest => "m.date, m.id",
            Sort::Sender => "lower(COALESCE(NULLIF(m.from_name, ''), m.from_addr)), m.date DESC, m.id DESC",
            Sort::Subject => "lower(m.subject), m.date DESC, m.id DESC",
            Sort::Size => "m.size DESC, m.id DESC",
        }
    }
}

/// Filtres rapides de la liste ; plusieurs se cumulent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Only {
    pub unread: bool,
    pub attachment: bool,
    pub flagged: bool,
}

impl Only {
    pub fn any(self) -> bool {
        self != Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub id: MessageId,
    pub account_id: AccountId,
    pub from: Address,
    pub to: Vec<Address>,
    pub subject: String,
    pub snippet: String,
    pub date: i64,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub has_attachment: bool,
    pub category: Option<Category>,
    pub reason: Option<String>,
    pub thread_count: i64,
    pub is_vip: bool,
    pub snoozed_until: Option<i64>,
    pub authenticated: Option<bool>,
    /// Où en est le colis dont parle ce message.
    pub parcel: Option<parcel::Badge>,
    /// Une pièce jointe contient un virus connu.
    pub infected: bool,
}

#[derive(Debug, Clone)]
pub struct MessageDetail {
    pub row: MessageRow,
    pub folder: Folder,
    pub message_id: Option<String>,
    pub references: Vec<String>,
    pub cc: Vec<Address>,
    pub text: Option<String>,
    pub html: Option<String>,
    pub eml_path: Option<String>,
    pub body_state: String,
    pub attachments: Vec<Attachment>,
    pub labels: Vec<String>,
    pub thread_id: Option<i64>,
    /// En-tête `List-Unsubscribe` brut.
    pub list_unsubscribe: Option<String>,
}

/// Message d'un fil, sans son corps complet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadItem {
    pub id: MessageId,
    pub from: Address,
    pub date: i64,
    pub snippet: String,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub inbox_by_account: HashMap<AccountId, i64>,
    pub views: HashMap<View, i64>,
    /// Non lus de la réception, par onglet.
    pub categories: HashMap<Category, i64>,
    /// Nom, couleur, nombre de messages.
    pub labels: Vec<(String, String, i64)>,
}

/// Une copie par message, même si Gmail l'expose sous plusieurs libellés.
const DEDUP: &str = "m.account_id, COALESCE(m.gmail_msgid, -m.id)";

/// Premier tri, large : `parcel::Notice::recognise` vérifie ensuite le domaine exact.
static PARCEL_SENDERS: LazyLock<String> =
    LazyLock::new(|| parcel::domains().map(|d| format!("m.from_addr LIKE '%{d}'")).collect::<Vec<_>>().join(" OR "));

fn role(r: &str) -> String {
    format!("m.folder_id IN (SELECT id FROM folders WHERE COALESCE(role, alias) = '{r}')")
}

fn midnight() -> i64 {
    let start = Local::now().date_naive().and_hms_opt(0, 0, 0).expect("minuit existe");
    start.and_local_timezone(Local).earliest().map_or(0, |d| d.timestamp())
}

/// Condition SQL d'une vue. `:now` est inséré comme nombre.
fn view_sql(view: &View, args: &mut Vec<Value>) -> String {
    let inbox = format!("{} AND (m.snoozed_until IS NULL OR m.snoozed_until <= {})", role("inbox"), now());
    let visible = "m.folder_id NOT IN (SELECT id FROM folders WHERE COALESCE(role, alias) IN ('trash','spam'))";
    let mut label = |name: &str| {
        args.push(Value::Text(name.to_owned()));
        let n = args.len();
        format!(
            "{visible} AND (m.folder_id IN (SELECT folder_id FROM labels WHERE name = ?{n})
               OR m.id IN (SELECT ml.message_id FROM message_labels ml JOIN labels l ON l.id = ml.label_id WHERE l.name = ?{n}))"
        )
    };
    match view {
        View::Inbox => inbox,
        View::Vip => format!("{inbox} AND lower(m.from_addr) IN (SELECT address FROM vip_senders)"),
        View::Flagged => format!("m.is_flagged = 1 AND {visible}"),
        View::Sent => role("sent"),
        View::Drafts => role("drafts"),
        View::Archive => role("archive"),
        View::All => format!("{visible} AND m.is_draft = 0"),
        View::Trash => role("trash"),
        View::Spam => role("spam"),
        View::Reminders => format!("m.snoozed_until > {}", now()),
        View::Today => format!("{inbox} AND m.date >= {}", midnight()),
        View::Unread => format!("{inbox} AND m.is_read = 0"),
        View::Parcels => format!("{inbox} AND m.smart_mailbox = 'colis'"),
        View::Invoices => format!("{inbox} AND m.smart_mailbox = 'factures'"),
        View::ToKeep => label(LABEL_KEEP),
        View::Threats => format!("{INFECTED} AND NOT {}", role("trash")),
        View::Label(name) => label(name),
    }
}

/// Terme FTS5 toujours entre guillemets : la saisie ne peut pas en changer la syntaxe.
fn fts(column: &str, term: &str, prefix: bool) -> Value {
    Value::Text(format!("{column}\"{}\"{}", term.replace('"', "\"\""), if prefix { "*" } else { "" }))
}

fn like(v: &str) -> Value {
    Value::Text(format!("%{}%", v.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
}

fn expr_sql(e: &Expr, args: &mut Vec<Value>) -> String {
    let mut bind = |v: Value| {
        args.push(v);
        args.len()
    };
    let matches = |n: usize| format!("m.id IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?{n})");
    match e {
        Expr::Text { term, prefix } => matches(bind(fts("", term, *prefix))),
        Expr::From(v) => matches(bind(fts("{from_name from_addr} : ", v, true))),
        Expr::Subject(v) => matches(bind(fts("subject : ", v, true))),
        Expr::To(v) => {
            let n = bind(like(v));
            format!("(m.to_addrs LIKE ?{n} ESCAPE '\\' OR m.cc_addrs LIKE ?{n} ESCAPE '\\')")
        }
        Expr::Label(v) => {
            let n = bind(like(v));
            format!(
                "(m.folder_id IN (SELECT folder_id FROM labels WHERE name LIKE ?{n} ESCAPE '\\')
                  OR m.id IN (SELECT ml.message_id FROM message_labels ml JOIN labels l ON l.id = ml.label_id WHERE l.name LIKE ?{n} ESCAPE '\\'))"
            )
        }
        Expr::In(v) => {
            let v = match v.as_str() {
                "reception" => "inbox",
                "envoyes" => "sent",
                "brouillons" => "drafts",
                "corbeille" => "trash",
                "pourriel" | "junk" => "spam",
                v => v,
            };
            let n = bind(Value::Text(v.to_owned()));
            let p = bind(like(v));
            format!("m.folder_id IN (SELECT id FROM folders WHERE COALESCE(role, alias) = ?{n} OR (role IS NULL AND display_name LIKE ?{p} ESCAPE '\\'))")
        }
        Expr::Account(v) => {
            let n = bind(like(v));
            format!("m.account_id IN (SELECT id FROM accounts WHERE short_label LIKE ?{n} ESCAPE '\\' OR address LIKE ?{n} ESCAPE '\\')")
        }
        Expr::Category(v) => {
            let v = match v.as_str() {
                "principale" => "primary",
                "mises-a-jour" => "updates",
                v => v,
            };
            format!("m.category = ?{}", bind(Value::Text(v.to_owned())))
        }
        Expr::Flag(f) => match f {
            Flag::Unread => "m.is_read = 0",
            Flag::Read => "m.is_read = 1",
            Flag::Flagged => "m.is_flagged = 1",
            Flag::Answered => "m.is_answered = 1",
            Flag::Draft => "m.is_draft = 1",
            Flag::Attachment => "m.has_attachment = 1",
        }
        .to_owned(),
        Expr::Before(t) => format!("m.date < ?{}", bind(Value::Integer(*t))),
        Expr::After(t) => format!("m.date >= ?{}", bind(Value::Integer(*t))),
        Expr::Larger(s) => format!("m.size > ?{}", bind(Value::Integer(*s))),
        Expr::Smaller(s) => format!("m.size < ?{}", bind(Value::Integer(*s))),
        // `IS NOT TRUE` : une valeur absente ne satisfait pas la condition niée.
        Expr::Not(e) => format!("(({}) IS NOT TRUE)", expr_sql(e, args)),
        Expr::And(l) | Expr::Or(l) => {
            let sep = if matches!(e, Expr::And(_)) { " AND " } else { " OR " };
            let parts: Vec<String> = l.iter().map(|e| expr_sql(e, args)).collect();
            format!("({})", parts.join(sep))
        }
    }
}

/// Dossiers qu'Exchange expose en IMAP alors qu'ils ne contiennent pas de courrier.
fn not_mail(name: &str) -> bool {
    let first = text::fold(name.split(" / ").next().unwrap_or(name));
    ["calendrier", "calendar", "contacts", "taches", "tasks", "notes", "journal", "boite d'envoi", "outbox"].contains(&first.replace('\u{2019}', "'").as_str())
}

fn mentions_folder(e: &Expr) -> bool {
    match e {
        Expr::In(_) => true,
        Expr::Not(e) => mentions_folder(e),
        Expr::And(l) | Expr::Or(l) => l.iter().any(mentions_folder),
        _ => false,
    }
}

static ROW: LazyLock<String> = LazyLock::new(|| format!("{INFECTED} AS infected, {COLUMNS}"));
const COLUMNS: &str = "m.id, m.account_id, m.from_name, m.from_addr, m.to_addrs, m.subject, m.snippet, m.date, m.is_read, m.is_flagged,
  m.is_answered, m.has_attachment, m.category, m.category_reason, m.snoozed_until, m.authenticated,
  EXISTS (SELECT 1 FROM vip_senders v WHERE v.address = lower(m.from_addr)) AS is_vip,
  (SELECT COUNT(DISTINCT COALESCE(t.message_id, t.id)) FROM messages t WHERE t.thread_id = m.thread_id AND t.is_draft = 0) AS thread_count";

fn message_row(r: &Row) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        id: r.get("id")?,
        account_id: r.get("account_id")?,
        from: Address { name: r.get("from_name")?, addr: r.get("from_addr")? },
        to: json(r, "to_addrs")?,
        subject: r.get("subject")?,
        snippet: r.get("snippet")?,
        date: r.get("date")?,
        is_read: r.get("is_read")?,
        is_flagged: r.get("is_flagged")?,
        is_answered: r.get("is_answered")?,
        has_attachment: r.get("has_attachment")?,
        category: r.get::<_, Option<String>>("category")?.as_deref().and_then(Category::parse),
        reason: r.get("category_reason")?,
        thread_count: r.get("thread_count")?,
        is_vip: r.get("is_vip")?,
        snoozed_until: r.get("snoozed_until")?,
        authenticated: r.get("authenticated")?,
        parcel: None,
        infected: r.get("infected")?,
    })
}

fn json(r: &Row, column: &str) -> rusqlite::Result<Vec<Address>> {
    Ok(serde_json::from_str(&r.get::<_, String>(column)?).unwrap_or_default())
}

impl Store {
    pub fn list(&self, q: &ListQuery) -> Result<Vec<MessageRow>> {
        let mut args = Vec::new();
        let mut conditions = Vec::new();
        if let Some(a) = q.account {
            conditions.push(format!("m.account_id = {a}"));
        }
        match query::parse(&q.search, now()) {
            Some(e) => {
                conditions.push(expr_sql(&e, &mut args));
                if !mentions_folder(&e) {
                    conditions.push("m.folder_id NOT IN (SELECT id FROM folders WHERE COALESCE(role, alias) IN ('trash','spam'))".into());
                }
            }
            None => {
                conditions.push(view_sql(&q.view, &mut args));
                if let Some(c) = q.category {
                    // Un message pas encore classé doit rester visible quelque part.
                    conditions.push(format!("COALESCE(m.category, 'primary') = '{}'", c.as_str()));
                }
            }
        }
        for (on, condition) in [(q.only.unread, "m.is_read = 0"), (q.only.attachment, "m.has_attachment = 1"), (q.only.flagged, "m.is_flagged = 1")] {
            if on {
                conditions.push(condition.into());
            }
        }
        let row = &*ROW;
        let sql = format!(
            "SELECT {row}, MIN(CASE WHEN f.role = 'inbox' THEN 0 ELSE m.id END) FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE {} GROUP BY {DEDUP} ORDER BY {} LIMIT {}",
            conditions.join(" AND "),
            q.sort.sql(),
            q.limit
        );
        let mut st = self.db.prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(args), message_row)?;
        let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut parcels = self.parcels(now())?;
        for r in &mut rows {
            r.parcel = parcels.remove(&r.id);
        }
        Ok(rows)
    }

    /// Mails de colis récents, avec l'état actuel du colis.
    fn parcels(&self, now: i64) -> Result<HashMap<MessageId, parcel::Badge>> {
        const MAX_AGE: i64 = 120 * 86_400;
        let sql = format!(
            "SELECT m.id, m.account_id, m.from_addr, m.subject, m.date, m.body_state = 'cached' FROM messages m
             WHERE m.date > ?1 AND m.is_draft = 0 AND ({}) AND m.folder_id NOT IN (SELECT id FROM folders WHERE COALESCE(role, alias) = 'spam')",
            *PARCEL_SENDERS
        );
        let mut known = self.parcels.borrow_mut();
        let mut by_account: HashMap<AccountId, (Vec<MessageId>, Vec<parcel::Notice>)> = HashMap::new();
        let mut st = self.db.prepare_cached(&sql)?;
        let mut rows = st.query([now - MAX_AGE])?;
        while let Some(r) = rows.next()? {
            let (id, cached): (MessageId, bool) = (r.get(0)?, r.get(5)?);
            if known.get(&id).is_none_or(|(read, _)| *read != cached) {
                let mut notice = parcel::Notice::recognise(&r.get::<_, String>(2)?, &r.get::<_, String>(3)?, r.get(4)?);
                if let Some(n) = &mut notice {
                    n.read_body(&self.parcel_text(id)?);
                }
                known.insert(id, (cached, notice));
            }
            if let Some((_, Some(n))) = known.get(&id) {
                let (ids, notices) = by_account.entry(r.get(1)?).or_default();
                ids.push(id);
                notices.push(n.clone());
            }
        }
        Ok(by_account.into_values().flat_map(|(ids, notices)| ids.into_iter().zip(parcel::badges(&notices, now))).collect())
    }

    /// Les versions texte et HTML d'un même mail n'ont pas toujours les mêmes détails.
    fn parcel_text(&self, id: MessageId) -> Result<String> {
        let (text, html): (String, Option<String>) = self
            .db
            .prepare_cached("SELECT COALESCE(body_text, snippet), body_html FROM messages WHERE id = ?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(html.map_or(text.clone(), |h| format!("{text}\n{}", mime::html_text(&h))))
    }

    pub fn count(&self, account: Option<AccountId>, view: &View, unread_only: bool) -> Result<i64> {
        let mut args = Vec::new();
        let mut sql = view_sql(view, &mut args);
        if let Some(a) = account {
            sql.push_str(&format!(" AND m.account_id = {a}"));
        }
        if unread_only {
            sql.push_str(" AND m.is_read = 0");
        }
        let sql = format!("SELECT COUNT(*) FROM (SELECT 1 FROM messages m WHERE {sql} GROUP BY {DEDUP})");
        Ok(self.db.prepare_cached(&sql)?.query_row(params_from_iter(args), |r| r.get(0))?)
    }

    /// Messages de la réception présents sur le serveur mais pas encore ici.
    pub fn inbox_absent(&self, account: Option<AccountId>) -> Result<i64> {
        Ok(self.db.prepare_cached(
            "SELECT COALESCE(SUM(MAX(server_count - total_count, 0)), 0) FROM folders WHERE role = 'inbox' AND (?1 IS NULL OR account_id = ?1)",
        )?.query_row([account], |r| r.get(0))?)
    }

    /// Compteurs de la colonne de gauche. Non lus pour les flux, total pour les piles à vider.
    pub fn counts(&self, account: Option<AccountId>) -> Result<Counts> {
        let mut out = Counts::default();
        for a in self.accounts()? {
            out.inbox_by_account.insert(a.id, self.count(Some(a.id), &View::Inbox, true)?);
        }
        for view in [View::Inbox, View::Vip, View::Unread, View::Parcels, View::Invoices, View::Spam] {
            let n = self.count(account, &view, true)?;
            out.views.insert(view, n);
        }
        for view in [View::Flagged, View::Drafts, View::Archive, View::Today, View::Reminders, View::Threats] {
            let n = self.count(account, &view, false)?;
            out.views.insert(view, n);
        }
        let inbox = view_sql(&View::Inbox, &mut Vec::new());
        let sql = format!(
            "SELECT COALESCE(m.category, 'primary'), COUNT(DISTINCT COALESCE(m.gmail_msgid, -m.id)) FROM messages m
             WHERE {inbox} AND m.is_read = 0 AND (?1 IS NULL OR m.account_id = ?1) GROUP BY 1"
        );
        for r in self.db.prepare(&sql)?.query_map([account], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
            let (name, n) = r?;
            if let Some(c) = Category::parse(&name) {
                out.categories.insert(c, n);
            }
        }
        let mut st = self.db.prepare_cached(
            "SELECT name, MIN(color) FROM labels WHERE ?1 IS NULL OR account_id = ?1 GROUP BY name ORDER BY MIN(sort_order), name",
        )?;
        let hidden = self.hidden_labels()?;
        for l in st.query_map([account], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (name, color) = l?;
            if hidden.contains(&name) {
                continue;
            }
            let n = self.count(account, &View::Label(name.clone()), false)?;
            if n > 0 || !not_mail(&name) {
                out.labels.push((name, color, n));
            }
        }
        Ok(out)
    }

    pub fn message(&self, id: MessageId) -> Result<MessageDetail> {
        let sql = format!(
            "SELECT {row}, m.folder_id, m.message_id, m.cc_addrs, m.body_text, m.body_html, m.eml_path, m.body_state, m.thread_id, m.list_unsubscribe FROM messages m WHERE m.id = ?1",
            row = *ROW
        );
        let (folder, mut d) = self.db.prepare_cached(&sql)?.query_row([id], |r| {
            Ok((
                r.get::<_, FolderId>("folder_id")?,
                MessageDetail {
                    row: message_row(r)?,
                    folder: Folder {
                        id: 0, account_id: 0, imap_path: String::new(), display_name: String::new(), role: None,
                        uidvalidity: None, uidnext: None, highest_modseq: None, unread_count: 0, total_count: 0, server_count: None,
                    },
                    message_id: r.get("message_id")?,
                    references: Vec::new(),
                    cc: json(r, "cc_addrs")?,
                    text: r.get("body_text")?,
                    html: r.get("body_html")?,
                    eml_path: r.get("eml_path")?,
                    body_state: r.get("body_state")?,
                    attachments: Vec::new(),
                    labels: Vec::new(),
                    thread_id: r.get("thread_id")?,
                    list_unsubscribe: r.get("list_unsubscribe")?,
                },
            ))
        })?;
        d.folder = self.folder(folder)?;
        let alias: Option<String> = self.db.query_row("SELECT alias FROM folders WHERE id = ?1", [folder], |r| r.get(0))?;
        d.folder.role = d.folder.role.or(alias.as_deref().and_then(FolderRole::parse));
        d.references = self
            .db
            .prepare_cached("SELECT ref FROM message_refs WHERE message_id = ?1 AND ref IS NOT ?2 ORDER BY position")?
            .query_map(params![id, d.message_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        d.attachments = self
            .db
            .prepare_cached("SELECT id, filename, mime_type, size, imap_part, content_id, is_inline FROM attachments WHERE message_id = ?1 ORDER BY id")?
            .query_map([id], |r| {
                Ok(Attachment {
                    id: r.get(0)?,
                    filename: r.get(1)?,
                    mime_type: r.get(2)?,
                    size: r.get(3)?,
                    part: r.get::<_, String>(4)?.parse().unwrap_or(usize::MAX),
                    content_id: r.get(5)?,
                    is_inline: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        d.labels = labels_of(&self.db, id)?;
        Ok(d)
    }

    /// Autres messages du même fil, du plus ancien au plus récent.
    pub fn thread(&self, of: &MessageDetail) -> Result<Vec<ThreadItem>> {
        let mut st = self.db.prepare_cached(
            "SELECT MIN(id), from_name, from_addr, date, snippet, body_text FROM messages
             WHERE thread_id = ?1 AND id <> ?2 AND is_draft = 0 AND (message_id IS NULL OR message_id IS NOT ?3)
             GROUP BY COALESCE(message_id, id) ORDER BY date",
        )?;
        let rows = st.query_map(params![of.thread_id, of.row.id, of.message_id], |r| {
            Ok(ThreadItem {
                id: r.get(0)?,
                from: Address { name: r.get(1)?, addr: r.get(2)? },
                date: r.get(3)?,
                snippet: r.get(4)?,
                text: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Messages non lus, et mails de colis récents : leur corps donne la date de livraison.
    pub fn bodies_to_prefetch(&self, account: AccountId, limit: usize) -> Result<Vec<MessageId>> {
        self.db
            .prepare_cached(&format!(
                "SELECT m.id FROM messages m JOIN folders f ON f.id = m.folder_id
                 WHERE m.account_id = ?1 AND f.role = 'inbox' AND (m.is_read = 0 OR (m.date > ?3 AND ({}))) AND m.body_state = 'none' AND m.uid IS NOT NULL AND m.size < 5000000
                 ORDER BY m.date DESC LIMIT ?2",
                *PARCEL_SENDERS
            ))?
            .query_map(params![account, limit as i64, now() - 30 * 86_400], |r| r.get(0))?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    /// Date du prochain rappel, pour réveiller l'application à temps.
    pub fn next_reminder(&self) -> Result<Option<i64>> {
        Ok(self.db.query_row("SELECT MIN(snoozed_until) FROM messages", [], |r| r.get(0))?)
    }

    /// Rappels arrivés à échéance : ils reviennent en réception, non lus.
    pub fn wake_reminders(&mut self) -> Result<Vec<MessageId>> {
        let ids: Vec<MessageId> = self
            .db
            .prepare_cached("SELECT id FROM messages WHERE snoozed_until <= ?1")?
            .query_map([now()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if !ids.is_empty() {
            self.apply(&ids, &crate::Action::SetRead(false))?;
            self.db.execute("UPDATE messages SET snoozed_until = NULL WHERE snoozed_until <= ?1", [now()])?;
        }
        Ok(ids)
    }

    /// Emplacement serveur d'un message : dossier, UID, Message-ID.
    pub fn location(&self, id: MessageId) -> Result<(AccountId, FolderId, Option<u32>, Option<String>)> {
        Ok(self.db.query_row("SELECT account_id, folder_id, uid, message_id FROM messages WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?)
    }
}
