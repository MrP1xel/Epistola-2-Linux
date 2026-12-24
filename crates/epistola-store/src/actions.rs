//! Actions de l'utilisateur : effet local immédiat, puis file d'attente vers le serveur.

use crate::ingest::reclassify;
use crate::{Error, Result, Store, now, recount};
use epistola_core::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Archive,
    Trash,
    Spam,
    Inbox,
    Folder(FolderId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    SetRead(bool),
    SetFlagged(bool),
    Move(Target),
    Label { name: String, add: bool },
    /// Local uniquement : aucun déplacement sur le serveur.
    Snooze(Option<i64>),
    /// Uniquement depuis la corbeille ou le pourriel, après confirmation.
    DeleteForever,
}

/// Opération à exécuter sur le serveur. `folder` et `uid` situent le message
/// au moment du geste ; sans UID, il est retrouvé par son Message-ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub folder: FolderId,
    pub uid: Option<u32>,
    pub header_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingKind {
    SetFlag { #[serde(flatten)] at: Place, flag: String, on: bool },
    Move { #[serde(flatten)] at: Place, to: FolderId },
    Label { #[serde(flatten)] at: Place, name: String, add: bool },
    DeleteForever { #[serde(flatten)] at: Place },
    /// `not_before` laisse le temps d'annuler.
    Send { eml_path: String, from: String, recipients: Vec<String>, not_before: i64, draft_id: Option<String> },
    AppendSent { eml_path: String },
    SaveDraft { eml_path: String, header_id: String },
    DeleteDraft { header_id: String },
    CreateFolder { name: String },
    RenameFolder { folder: FolderId, name: String },
    /// Son courrier va d'abord à la corbeille.
    DeleteFolder { folder: FolderId },
}

impl PendingKind {
    fn name(&self) -> &'static str {
        match self {
            Self::SetFlag { .. } => "set_flag",
            Self::Move { .. } => "move",
            Self::Label { .. } => "label",
            Self::DeleteForever { .. } => "delete_forever",
            Self::Send { .. } => "send",
            Self::AppendSent { .. } => "append_sent",
            Self::SaveDraft { .. } => "save_draft",
            Self::DeleteDraft { .. } => "delete_draft",
            Self::CreateFolder { .. } => "create_folder",
            Self::RenameFolder { .. } => "rename_folder",
            Self::DeleteFolder { .. } => "delete_folder",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAction {
    pub id: i64,
    pub account_id: AccountId,
    pub message_id: Option<MessageId>,
    pub kind: PendingKind,
    pub attempts: i64,
}

/// Envoi programmé, ou reporté par le serveur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scheduled {
    pub id: i64,
    pub account_id: AccountId,
    pub eml_path: String,
    pub recipients: Vec<String>,
    pub at: i64,
    pub draft_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
struct UndoItem {
    message: MessageId,
    pending: Option<i64>,
    before: Before,
}

#[derive(Debug, Clone)]
enum Before {
    Read(bool),
    Flagged(bool),
    Moved { folder: FolderId, uid: Option<u32>, snoozed: Option<i64> },
    Label { name: String, was_present: bool },
    Snoozed(Option<i64>),
}

/// De quoi annuler un geste, y compris s'il a déjà atteint le serveur.
#[derive(Debug, Clone, Default)]
pub struct Undo(Vec<UndoItem>);

impl Undo {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

struct Current {
    account: AccountId,
    at: Place,
    read: bool,
    flagged: bool,
    snoozed: Option<i64>,
}

fn current(tx: &Connection, id: MessageId) -> Result<Option<Current>> {
    Ok(tx
        .prepare_cached("SELECT account_id, folder_id, uid, message_id, is_read, is_flagged, snoozed_until FROM messages WHERE id = ?1")?
        .query_row([id], |r| {
            Ok(Current {
                account: r.get(0)?,
                at: Place { folder: r.get(1)?, uid: r.get(2)?, header_id: r.get(3)? },
                read: r.get(4)?,
                flagged: r.get(5)?,
                snoozed: r.get(6)?,
            })
        })
        .optional()?)
}

fn enqueue(tx: &Connection, account: AccountId, message: Option<MessageId>, kind: &PendingKind) -> Result<i64> {
    tx.prepare_cached("INSERT INTO pending_actions (account_id, kind, message_id, payload, created_at) VALUES (?1,?2,?3,?4,?5)")?
        .execute(params![account, kind.name(), message, serde_json::to_string(kind)?, now()])?;
    Ok(tx.last_insert_rowid())
}

/// Un drapeau vaut pour toutes les copies Gmail du même message.
fn set_column(tx: &Connection, id: MessageId, column: &str, on: bool) -> Result<()> {
    tx.prepare_cached(&format!(
        "UPDATE messages SET {column} = ?2 WHERE id = ?1 OR (gmail_msgid IS NOT NULL AND
           (account_id, gmail_msgid) = (SELECT account_id, gmail_msgid FROM messages WHERE id = ?1))"
    ))?
    .execute(params![id, on])?;
    let folders: Vec<FolderId> = tx
        .prepare_cached(
            "SELECT DISTINCT s.folder_id FROM messages m JOIN messages s ON s.id = m.id OR (s.account_id = m.account_id AND s.gmail_msgid = m.gmail_msgid) WHERE m.id = ?1",
        )?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for f in folders {
        recount(tx, f)?;
    }
    Ok(())
}

fn relocate(tx: &Connection, id: MessageId, from: FolderId, to: FolderId, uid: Option<u32>) -> Result<()> {
    if let Some(uid) = uid {
        // L'emplacement a pu être réoccupé par une copie revenue du serveur.
        tx.execute("DELETE FROM messages WHERE folder_id = ?1 AND uid = ?2 AND id <> ?3", params![to, uid, id])?;
    }
    tx.execute("UPDATE messages SET folder_id = ?2, uid = ?3 WHERE id = ?1", params![id, to, uid])?;
    recount(tx, from)?;
    recount(tx, to)
}

fn set_label(tx: &Connection, account: AccountId, id: MessageId, name: &str, add: bool) -> Result<()> {
    let sql = if add {
        "INSERT OR IGNORE INTO message_labels (message_id, label_id) SELECT ?1, id FROM labels WHERE account_id = ?2 AND name = ?3"
    } else {
        "DELETE FROM message_labels WHERE message_id = ?1 AND label_id IN (SELECT id FROM labels WHERE account_id = ?2 AND name = ?3)"
    };
    tx.execute(sql, params![id, account, name])?;
    reclassify(tx, id)?;
    Ok(())
}

impl Store {
    /// Applique un geste localement et l'inscrit dans la file, en une transaction.
    pub fn apply(&mut self, ids: &[MessageId], action: &Action) -> Result<Undo> {
        if let Action::Label { name, add: true } = action {
            for id in ids {
                let (account, ..) = self.location(*id)?;
                self.upsert_label(account, name, None)?;
            }
        }
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut undo = Vec::new();
        for &id in ids {
            let Some(c) = current(&tx, id)? else { continue };
            let (pending, before) = match action {
                Action::SetRead(on) => {
                    if c.read == *on {
                        continue;
                    }
                    set_column(&tx, id, "is_read", *on)?;
                    let kind = PendingKind::SetFlag { at: c.at, flag: "\\Seen".into(), on: *on };
                    (Some(enqueue(&tx, c.account, Some(id), &kind)?), Before::Read(c.read))
                }
                Action::SetFlagged(on) => {
                    if c.flagged == *on {
                        continue;
                    }
                    set_column(&tx, id, "is_flagged", *on)?;
                    let kind = PendingKind::SetFlag { at: c.at, flag: "\\Flagged".into(), on: *on };
                    (Some(enqueue(&tx, c.account, Some(id), &kind)?), Before::Flagged(c.flagged))
                }
                Action::Move(target) => {
                    let gmail: bool = tx.query_row("SELECT is_gmail FROM accounts WHERE id = ?1", [c.account], |r| r.get(0))?;
                    let to = match target {
                        Target::Folder(f) => {
                            let owner: Option<AccountId> = tx.query_row("SELECT account_id FROM folders WHERE id = ?1", [f], |r| r.get(0))?;
                            if owner != Some(c.account) {
                                return Err(Error::Invalid("Le dossier choisi appartient à un autre compte".into()));
                            }
                            *f
                        }
                        // Sur Gmail, archiver retire de la réception sans dossier Archive.
                        Target::Archive if gmail => Self::ensure_role(&tx, c.account, FolderRole::All)?,
                        Target::Archive => Self::ensure_role(&tx, c.account, FolderRole::Archive)?,
                        Target::Trash => Self::ensure_role(&tx, c.account, FolderRole::Trash)?,
                        Target::Spam => Self::ensure_role(&tx, c.account, FolderRole::Spam)?,
                        Target::Inbox => Self::ensure_role(&tx, c.account, FolderRole::Inbox)?,
                    };
                    if to == c.at.folder {
                        continue;
                    }
                    let before = Before::Moved { folder: c.at.folder, uid: c.at.uid, snoozed: c.snoozed };
                    tx.execute("UPDATE messages SET snoozed_until = NULL WHERE id = ?1", [id])?;
                    relocate(&tx, id, c.at.folder, to, None)?;
                    (Some(enqueue(&tx, c.account, Some(id), &PendingKind::Move { at: c.at, to })?), before)
                }
                Action::Label { name, add } => {
                    let present: bool = tx.query_row(
                        "SELECT EXISTS (SELECT 1 FROM message_labels ml JOIN labels l ON l.id = ml.label_id WHERE ml.message_id = ?1 AND l.name = ?2)",
                        params![id, name],
                        |r| r.get(0),
                    )?;
                    if present == *add {
                        continue;
                    }
                    set_label(&tx, c.account, id, name, *add)?;
                    let kind = PendingKind::Label { at: c.at, name: name.clone(), add: *add };
                    (Some(enqueue(&tx, c.account, Some(id), &kind)?), Before::Label { name: name.clone(), was_present: present })
                }
                Action::Snooze(until) => {
                    tx.execute("UPDATE messages SET snoozed_until = ?2 WHERE id = ?1", params![id, until])?;
                    (None, Before::Snoozed(c.snoozed))
                }
                Action::DeleteForever => {
                    let role: Option<String> = tx.query_row("SELECT COALESCE(role, alias) FROM folders WHERE id = ?1", [c.at.folder], |r| r.get(0))?;
                    if !matches!(role.as_deref(), Some("trash" | "spam" | "drafts")) {
                        return Err(Error::Invalid("La suppression définitive n'est possible que depuis la corbeille ou le pourriel".into()));
                    }
                    let folder = c.at.folder;
                    enqueue(&tx, c.account, None, &PendingKind::DeleteForever { at: c.at })?;
                    tx.execute("DELETE FROM messages WHERE id = ?1", [id])?;
                    recount(&tx, folder)?;
                    continue;
                }
            };
            undo.push(UndoItem { message: id, pending, before });
        }
        tx.commit()?;
        Ok(Undo(undo))
    }

    /// Annule un geste. S'il est déjà parti, l'action inverse est mise en file.
    pub fn undo(&mut self, undo: &Undo) -> Result<()> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for item in undo.0.iter().rev() {
            let id = item.message;
            let Some(c) = current(&tx, id)? else { continue };
            let withdrawn = match item.pending {
                Some(p) => tx.execute("DELETE FROM pending_actions WHERE id = ?1 AND state = 'pending'", [p])? > 0,
                None => true,
            };
            let inverse = match &item.before {
                Before::Read(on) => {
                    set_column(&tx, id, "is_read", *on)?;
                    Some(PendingKind::SetFlag { at: c.at, flag: "\\Seen".into(), on: *on })
                }
                Before::Flagged(on) => {
                    set_column(&tx, id, "is_flagged", *on)?;
                    Some(PendingKind::SetFlag { at: c.at, flag: "\\Flagged".into(), on: *on })
                }
                Before::Moved { folder, uid, snoozed } => {
                    relocate(&tx, id, c.at.folder, *folder, uid.filter(|_| withdrawn))?;
                    tx.execute("UPDATE messages SET snoozed_until = ?2 WHERE id = ?1", params![id, snoozed])?;
                    Some(PendingKind::Move { at: c.at, to: *folder })
                }
                Before::Label { name, was_present } => {
                    set_label(&tx, c.account, id, name, *was_present)?;
                    Some(PendingKind::Label { at: c.at, name: name.clone(), add: *was_present })
                }
                Before::Snoozed(until) => {
                    tx.execute("UPDATE messages SET snoozed_until = ?2 WHERE id = ?1", params![id, until])?;
                    None
                }
            };
            if let (false, Some(kind)) = (withdrawn, inverse) {
                enqueue(&tx, c.account, Some(id), &kind)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // --- File d'attente, côté moteur --------------------------------------

    pub fn enqueue(&mut self, account: AccountId, message: Option<MessageId>, kind: &PendingKind) -> Result<i64> {
        enqueue(&self.db, account, message, kind)
    }

    /// Retire une action qui n'est pas encore partie. `false` : trop tard.
    pub fn cancel_pending(&mut self, id: i64) -> Result<bool> {
        Ok(self.db.execute("DELETE FROM pending_actions WHERE id = ?1 AND state = 'pending'", [id])? > 0)
    }

    /// Prochaine action à exécuter, marquée « en cours ». Un envoi différé ne bloque pas la suite.
    pub fn next_pending(&mut self, account: AccountId) -> Result<Option<PendingAction>> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let found = tx
            .prepare_cached(
                "SELECT id, message_id, payload, attempts FROM pending_actions WHERE account_id = ?1 AND state = 'pending'
                   AND COALESCE(json_extract(payload, '$.not_before'), 0) <= ?2 ORDER BY id LIMIT 1",
            )?
            .query_row(params![account, now()], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?)))
            .optional()?;
        let Some((id, message_id, payload, attempts)) = found else { return Ok(None) };
        let kind = serde_json::from_str(&payload)?;
        tx.execute("UPDATE pending_actions SET state = 'applying', attempts = attempts + 1 WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(Some(PendingAction { id, account_id: account, message_id, kind, attempts }))
    }

    /// Date du prochain envoi différé, pour savoir quand se réveiller.
    pub fn next_send_at(&self, account: AccountId) -> Result<Option<i64>> {
        Ok(self.db.query_row(
            "SELECT MIN(json_extract(payload, '$.not_before')) FROM pending_actions WHERE account_id = ?1 AND state = 'pending' AND kind = 'send'",
            [account],
            |r| r.get(0),
        )?)
    }

    /// Messages qui attendent leur heure, au-delà du délai d'annulation.
    pub fn scheduled(&self) -> Result<Vec<Scheduled>> {
        const UNDO: i64 = 45;
        let mut st = self.db.prepare_cached(
            "SELECT id, account_id, payload, last_error FROM pending_actions WHERE kind = 'send' AND state = 'pending'
               AND json_extract(payload, '$.not_before') > ?1 ORDER BY json_extract(payload, '$.not_before')",
        )?;
        let rows = st.query_map([now() + UNDO], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?)))?;
        let mut out = Vec::new();
        for r in rows {
            let (id, account_id, payload, error) = r?;
            if let PendingKind::Send { eml_path, recipients, not_before, draft_id, .. } = serde_json::from_str(&payload)? {
                out.push(Scheduled { id, account_id, eml_path, recipients, at: not_before, draft_id, error });
            }
        }
        Ok(out)
    }

    pub fn send_now(&self, id: i64) -> Result<()> {
        self.db.execute("UPDATE pending_actions SET payload = json_set(payload, '$.not_before', 0) WHERE id = ?1 AND kind = 'send' AND state = 'pending'", [id])?;
        Ok(())
    }

    pub fn pending_done(&mut self, action: &PendingAction) -> Result<()> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let (PendingKind::Move { at, to }, Some(id)) = (&action.kind, action.message_id)
            && at.header_id.is_none() {
                // Sans Message-ID, la copie locale ne pourrait pas être rapprochée :
                // la synchro du dossier d'arrivée la ramènera.
                tx.execute("DELETE FROM messages WHERE id = ?1 AND uid IS NULL", [id])?;
                recount(&tx, *to)?;
            }
        tx.execute("DELETE FROM pending_actions WHERE id = ?1", [action.id])?;
        tx.commit()?;
        Ok(())
    }

    /// Coupure réseau : l'action retourne dans la file, sans limite d'essais.
    pub fn pending_retry(&self, id: i64, error: &str) -> Result<()> {
        self.db.execute("UPDATE pending_actions SET state = 'pending', last_error = ?2 WHERE id = ?1", params![id, error])?;
        Ok(())
    }

    /// Refus temporaire d'un envoi : nouvel essai plus tard, sans bloquer la file.
    pub fn postpone_send(&self, id: i64, until: i64, error: &str) -> Result<()> {
        self.db.execute(
            "UPDATE pending_actions SET state = 'pending', last_error = ?3, payload = json_set(payload, '$.not_before', ?2) WHERE id = ?1",
            params![id, until, error],
        )?;
        Ok(())
    }

    /// Refus définitif : l'action est gardée en échec et l'état local revient en arrière.
    pub fn pending_failed(&mut self, action: &PendingAction, error: &str) -> Result<()> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("UPDATE pending_actions SET state = 'failed', last_error = ?2 WHERE id = ?1", params![action.id, error])?;
        if let Some(c) = action.message_id.map(|id| current(&tx, id)).transpose()?.flatten() {
            let id = action.message_id.expect("vérifié ci-dessus");
            match &action.kind {
                PendingKind::Move { at, to } if c.at.folder == *to => relocate(&tx, id, *to, at.folder, at.uid)?,
                PendingKind::SetFlag { flag, on, .. } => {
                    let column = match flag.as_str() {
                        "\\Seen" => "is_read",
                        "\\Answered" => "is_answered",
                        _ => "is_flagged",
                    };
                    set_column(&tx, id, column, !on)?;
                }
                PendingKind::Label { name, add, .. } => set_label(&tx, c.account, id, name, !add)?,
                _ => {}
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// La réponse est partie : marque le message d'origine, ici et sur le serveur.
    pub fn mark_answered(&mut self, account: AccountId, header_id: &str) -> Result<()> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id: Option<MessageId> = tx
            .query_row(
                "SELECT m.id FROM messages m JOIN folders f ON f.id = m.folder_id WHERE m.account_id = ?1 AND m.message_id = ?2 AND m.is_answered = 0
                 ORDER BY f.role = 'inbox' DESC LIMIT 1",
                params![account, header_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some((id, c)) = id.map(|id| current(&tx, id).map(|c| (id, c))).transpose()?.and_then(|(id, c)| Some((id, c?))) {
            set_column(&tx, id, "is_answered", true)?;
            enqueue(&tx, account, Some(id), &PendingKind::SetFlag { at: c.at, flag: "\\Answered".into(), on: true })?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Au démarrage : reprend les actions interrompues. Un envoi interrompu n'est
    /// pas rejoué, car il est peut-être parti. Renvoie leur nombre.
    pub fn recover_pending(&mut self) -> Result<usize> {
        let unsure = self.db.execute(
            "UPDATE pending_actions SET state = 'failed', last_error = 'Envoi interrompu : vérifie les messages envoyés avant de recommencer'
             WHERE state = 'applying' AND kind = 'send'",
            [],
        )?;
        self.db.execute("UPDATE pending_actions SET state = 'pending' WHERE state = 'applying'", [])?;
        Ok(unsure)
    }

    /// Actions en échec, à montrer dans les réglages : identifiant, action, motif.
    pub fn failed_actions(&self) -> Result<Vec<(i64, String, String)>> {
        let mut st = self.db.prepare("SELECT id, kind, COALESCE(last_error, '') FROM pending_actions WHERE state = 'failed' ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Relance un envoi en échec. Les autres actions ont déjà été annulées localement.
    pub fn retry_failed_send(&mut self, id: i64) -> Result<bool> {
        Ok(self.db.execute("UPDATE pending_actions SET state = 'pending', attempts = 0 WHERE id = ?1 AND state = 'failed' AND kind IN ('send','append_sent','save_draft')", [id])? > 0)
    }

    pub fn dismiss_failed(&mut self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM pending_actions WHERE id = ?1 AND state = 'failed'", [id])?;
        Ok(())
    }
}
