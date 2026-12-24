//! Stockage local : la base SQLite est la source de vérité de l'interface.

mod actions;
mod ingest;
mod list;
mod scans;

pub use actions::{Action, PendingAction, PendingKind, Scheduled, Target, Undo};
pub use ingest::{BodyUpdate, FlagUpdate, NewMessage};
pub use scans::{Safety, Scan, Verdict};
pub use list::{Counts, ListQuery, MessageDetail, MessageRow, Only, Sort, ThreadItem};

use epistola_core::*;
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("base locale : {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("fichier local : {0}")]
    Io(#[from] std::io::Error),
    #[error("données locales : {0}")]
    Json(#[from] serde_json::Error),
    #[error("cette base vient d'une version plus récente d'Epistola (schéma {0})")]
    TooRecent(i64),
    #[error("{0}")]
    Invalid(String),
}
pub type Result<T> = std::result::Result<T, Error>;

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_server_count.sql"),
    include_str!("../migrations/0003_accounts_signatures.sql"),
    include_str!("../migrations/0004_authenticated.sql"),
    include_str!("../migrations/0005_folder_alias.sql"),
    include_str!("../migrations/0006_scans.sql"),
];

pub struct Store {
    pub(crate) db: Connection,
    path: Option<PathBuf>,
    /// Mails déjà examinés pour le suivi des colis, relus quand leur corps arrive.
    pub(crate) parcels: RefCell<HashMap<MessageId, (bool, Option<parcel::Notice>)>>,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Paramètres d'un compte à créer.
#[derive(Debug, Clone)]
pub struct NewAccount {
    pub address: String,
    pub display_name: Option<String>,
    pub short_label: String,
    pub imap: (String, u16, Security),
    pub smtp: (String, u16, Security),
    pub login: String,
    pub auth_kind: AuthKind,
    pub is_gmail: bool,
    /// Où trouver le secret. `None` : entrée du trousseau au nom de l'adresse.
    pub secret_ref: Option<String>,
}

/// Couleurs attribuées dans l'ordre d'ajout des comptes.
pub const ACCOUNT_COLORS: [&str; 6] = ["#2563EB", "#7C3AED", "#16A34A", "#D97706", "#0D9488", "#DB2777"];
const LABEL_COLORS: [&str; 6] = ["#B3312A", "#2563EB", "#16A34A", "#D97706", "#7C3AED", "#0D9488"];

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Le courrier ne regarde que son propriétaire.
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        Self::init(db, Some(path.to_owned()))
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    /// Nouvelle connexion à la même base, pour un autre fil d'exécution.
    pub fn reopen(&self) -> Result<Self> {
        match &self.path {
            Some(p) => Self::open(p),
            None => Err(Error::Invalid("une base en mémoire n'a qu'une connexion".into())),
        }
    }

    fn init(mut db: Connection, path: Option<PathBuf>) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(10))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > MIGRATIONS.len() as i64 {
            return Err(Error::TooRecent(version));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
        }
        if version > 0 && version < 3 {
            repair_snippets(&tx)?;
        }
        tx.commit()?;
        Ok(Self { db, path, parcels: RefCell::default() })
    }

    // --- Comptes ---------------------------------------------------------

    pub fn add_account(&mut self, a: &NewAccount) -> Result<AccountId> {
        let tx = self.db.transaction()?;
        let order: i64 = tx.query_row("SELECT COALESCE(MAX(sort_order) + 1, 0) FROM accounts", [], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO accounts (address, display_name, short_label, color, imap_host, imap_port, imap_security,
               smtp_host, smtp_port, smtp_security, login, auth_kind, secret_ref, is_gmail, sort_order)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            params![
                a.address, a.display_name, a.short_label, ACCOUNT_COLORS[order as usize % ACCOUNT_COLORS.len()],
                a.imap.0, a.imap.1, a.imap.2.as_str(), a.smtp.0, a.smtp.1, a.smtp.2.as_str(), a.login,
                a.auth_kind.as_str(), a.secret_ref.clone().unwrap_or_else(|| format!("epistola/{}", a.address)), a.is_gmail, order
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_account(&mut self, id: AccountId) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM accounts WHERE id = ?1", [id])?;
        // Le prochain compte peut reprendre le même numéro.
        tx.execute("DELETE FROM settings WHERE key IN (?1, ?2)", [favourites_key(Some(id)), format!("signature:{id}")])?;
        tx.commit()?;
        Ok(())
    }

    /// Ce que l'utilisateur choisit pour reconnaître un compte.
    pub fn customize_account(&self, a: &Account) -> Result<()> {
        self.db.execute(
            "UPDATE accounts SET display_name = ?2, short_label = ?3, color = ?4, avatar = ?5 WHERE id = ?1",
            params![a.id, a.display_name, a.short_label, a.color, a.avatar],
        )?;
        Ok(())
    }

    /// Vues mises en favoris (`View::key`). `None` : jamais personnalisé.
    pub fn favourites(&self, account: Option<AccountId>) -> Result<Option<Vec<String>>> {
        let read = |a| Ok::<_, Error>(self.setting(&favourites_key(a))?.and_then(|s| serde_json::from_str(&s).ok()));
        match account.filter(|_| self.separate_favourites().unwrap_or(false)) {
            Some(a) => Ok(read(Some(a))?.or(read(None)?)),
            None => read(None),
        }
    }

    pub fn set_favourites(&self, account: Option<AccountId>, keys: &[String]) -> Result<()> {
        let account = account.filter(|_| self.separate_favourites().unwrap_or(false));
        self.set_setting(&favourites_key(account), &serde_json::to_string(keys)?)
    }

    /// Par défaut, la colonne garde la même forme d'un compte à l'autre.
    pub fn separate_favourites(&self) -> Result<bool> {
        Ok(self.setting("favourites_by_account")?.as_deref() == Some("1"))
    }

    // --- Signatures --------------------------------------------------------

    pub fn signatures(&self) -> Result<Vec<Signature>> {
        self.db
            .prepare_cached("SELECT id, name, body FROM signatures ORDER BY name COLLATE NOCASE, id")?
            .query_map([], |r| Ok(Signature { id: r.get(0)?, name: r.get(1)?, body: r.get(2)? }))?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    pub fn add_signature(&self, name: &str, body: &str) -> Result<i64> {
        self.db.execute("INSERT INTO signatures (name, body) VALUES (?1, ?2)", [name, body])?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn update_signature(&self, s: &Signature) -> Result<()> {
        self.db.execute("UPDATE signatures SET name = ?2, body = ?3 WHERE id = ?1", params![s.id, s.name, s.body])?;
        Ok(())
    }

    pub fn delete_signature(&mut self, id: i64) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM signatures WHERE id = ?1", [id])?;
        // Les comptes qui l'utilisaient reviennent à la signature globale.
        tx.execute("DELETE FROM settings WHERE (key = 'signature' OR key LIKE 'signature:%') AND value = ?1", [id.to_string()])?;
        tx.commit()?;
        Ok(())
    }

    /// Signature mise d'office : celle du compte, sinon la globale.
    pub fn default_signature(&self, account: AccountId) -> Result<Option<Signature>> {
        let choice = match self.setting(&format!("signature:{account}"))? {
            Some(c) => Some(c),
            None => self.setting("signature")?,
        };
        let id = choice.and_then(|c| c.parse::<i64>().ok());
        Ok(self.signatures()?.into_iter().find(|s| Some(s.id) == id))
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.db
            .prepare_cached("SELECT * FROM accounts ORDER BY sort_order, id")?
            .query_map([], account)?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    pub fn account(&self, id: AccountId) -> Result<Account> {
        Ok(self.db.query_row("SELECT * FROM accounts WHERE id = ?1", [id], account)?)
    }

    // --- Dossiers --------------------------------------------------------

    pub fn upsert_folder(&self, account: AccountId, path: &str, name: &str, role: Option<FolderRole>) -> Result<FolderId> {
        Ok(self.db.query_row(
            "INSERT INTO folders (account_id, imap_path, display_name, role) VALUES (?1,?2,?3,?4)
             ON CONFLICT (account_id, imap_path) DO UPDATE SET display_name = excluded.display_name, role = excluded.role
             RETURNING id",
            params![account, path, name, role.map(FolderRole::as_str)],
            |r| r.get(0),
        )?)
    }

    pub fn folders(&self, account: AccountId) -> Result<Vec<Folder>> {
        self.db
            .prepare_cached("SELECT * FROM folders WHERE account_id = ?1 AND is_local = 0 ORDER BY role IS NULL, display_name COLLATE NOCASE")?
            .query_map([account], folder)?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    pub fn folder(&self, id: FolderId) -> Result<Folder> {
        Ok(self.db.query_row("SELECT * FROM folders WHERE id = ?1", [id], folder)?)
    }

    pub fn folder_by_role(&self, account: AccountId, role: FolderRole) -> Result<Option<Folder>> {
        Ok(self
            .db
            .query_row("SELECT * FROM folders WHERE account_id = ?1 AND role = ?2 ORDER BY id LIMIT 1", params![account, role.as_str()], folder)
            .optional()?)
    }

    /// Dossier d'un rôle, déclaré localement s'il manque ; le moteur le crée sur le serveur.
    pub(crate) fn ensure_role(db: &Connection, account: AccountId, role: FolderRole) -> Result<FolderId> {
        let found: Option<FolderId> = db
            .query_row("SELECT id FROM folders WHERE account_id = ?1 AND role = ?2 ORDER BY id LIMIT 1", params![account, role.as_str()], |r| r.get(0))
            .optional()?;
        if let Some(id) = found {
            return Ok(id);
        }
        let path = match role {
            FolderRole::Inbox => "INBOX",
            FolderRole::Sent => "Sent",
            FolderRole::Drafts => "Drafts",
            FolderRole::Trash => "Trash",
            FolderRole::Spam => "Junk",
            FolderRole::Archive => "Archive",
            FolderRole::All => return Err(Error::Invalid("« Tous les messages » n'est pas visible en IMAP dans les réglages Gmail".into())),
        };
        Ok(db.query_row(
            "INSERT INTO folders (account_id, imap_path, display_name, role) VALUES (?1, ?2, ?2, ?3)
             ON CONFLICT (account_id, imap_path) DO UPDATE SET role = excluded.role RETURNING id",
            params![account, path, role.as_str()],
            |r| r.get(0),
        )?)
    }

    /// Retire les dossiers qui n'existent plus sur le serveur.
    pub fn retain_folders(&mut self, account: AccountId, keep: &[FolderId]) -> Result<()> {
        let tx = self.db.transaction()?;
        let gone: Vec<FolderId> = {
            let mut st = tx.prepare("SELECT id FROM folders WHERE account_id = ?1 AND is_local = 0 AND uidvalidity IS NOT NULL")?;
            let ids = st.query_map([account], |r| r.get(0))?.collect::<rusqlite::Result<Vec<FolderId>>>()?;
            ids.into_iter().filter(|id| !keep.contains(id)).collect()
        };
        for id in gone {
            tx.execute("DELETE FROM labels WHERE folder_id = ?1", [id])?;
            tx.execute("DELETE FROM folders WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_folder_sync(&self, id: FolderId, uidvalidity: u32, uidnext: Option<u32>, modseq: Option<u64>) -> Result<()> {
        self.db.execute(
            "UPDATE folders SET uidvalidity = ?2, uidnext = COALESCE(?3, uidnext), highest_modseq = ?4, last_sync_at = ?5 WHERE id = ?1",
            params![id, uidvalidity, uidnext, modseq.map(|m| m as i64), now()],
        )?;
        Ok(())
    }

    pub fn set_server_count(&self, id: FolderId, count: u32) -> Result<()> {
        self.db.execute("UPDATE folders SET server_count = ?2 WHERE id = ?1", params![id, count])?;
        Ok(())
    }

    /// `UIDVALIDITY` a changé : les UID connus ne veulent plus rien dire.
    pub fn reset_folder(&mut self, id: FolderId) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE pending_actions SET state = 'failed', last_error = 'Le serveur a renuméroté ce dossier'
             WHERE state IN ('pending','applying') AND json_extract(payload, '$.folder') = ?1 AND json_extract(payload, '$.uid') IS NOT NULL",
            [id],
        )?;
        tx.execute("DELETE FROM messages WHERE folder_id = ?1", [id])?;
        tx.execute("UPDATE folders SET uidvalidity = NULL, uidnext = NULL, highest_modseq = NULL WHERE id = ?1", [id])?;
        recount(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    // --- Étiquettes ------------------------------------------------------

    pub fn upsert_label(&self, account: AccountId, name: &str, folder: Option<FolderId>) -> Result<i64> {
        let order: i64 = self.db.query_row("SELECT COUNT(DISTINCT name) FROM labels WHERE name <> ?1", [name], |r| r.get(0))?;
        // Même couleur pour la même étiquette dans tous les comptes.
        let color: Option<String> = self.db.query_row("SELECT color FROM labels WHERE name = ?1 LIMIT 1", [name], |r| r.get(0)).optional()?;
        let color = color.unwrap_or_else(|| LABEL_COLORS[order as usize % LABEL_COLORS.len()].to_owned());
        Ok(self.db.query_row(
            "INSERT INTO labels (account_id, folder_id, name, color, sort_order) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT (account_id, name) DO UPDATE SET folder_id = COALESCE(excluded.folder_id, folder_id) RETURNING id",
            params![account, folder, name, color, order],
            |r| r.get(0),
        )?)
    }

    /// Dossier serveur qui porte une étiquette, quand elle en a un.
    pub fn label_folder(&self, account: AccountId, name: &str) -> Result<Option<Folder>> {
        Ok(self
            .db
            .query_row("SELECT f.* FROM labels l JOIN folders f ON f.id = l.folder_id WHERE l.account_id = ?1 AND l.name = ?2", params![account, name], folder)
            .optional()?)
    }

    /// Remplace la copie locale d'un brouillon.
    pub fn remove_local_draft(&mut self, account: AccountId, header_id: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        let Some(folder) = tx
            .query_row("SELECT id FROM folders WHERE account_id = ?1 AND role = 'drafts' ORDER BY id LIMIT 1", [account], |r| r.get::<_, FolderId>(0))
            .optional()?
        else {
            return Ok(());
        };
        tx.execute("DELETE FROM messages WHERE folder_id = ?1 AND message_id = ?2", params![folder, header_id])?;
        // Une version plus ancienne qui n'est pas encore partie ne sert plus à rien.
        tx.execute(
            "DELETE FROM pending_actions WHERE account_id = ?1 AND kind = 'save_draft' AND state = 'pending' AND json_extract(payload, '$.header_id') = ?2",
            params![account, header_id],
        )?;
        recount(&tx, folder)?;
        tx.commit()?;
        Ok(())
    }

    /// Dossier d'un rôle, créé au besoin.
    pub fn role_folder(&self, account: AccountId, role: FolderRole) -> Result<FolderId> {
        Self::ensure_role(&self.db, account, role)
    }

    pub fn label_names(&self, account: Option<AccountId>) -> Result<Vec<String>> {
        self.db
            .prepare_cached("SELECT name FROM labels WHERE ?1 IS NULL OR account_id = ?1 GROUP BY name ORDER BY MIN(sort_order), name")?
            .query_map([account], |r| r.get(0))?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    /// Réunit un dossier en double avec celui qui tient déjà ce rôle.
    pub fn set_folder_alias(&self, id: FolderId, role: Option<FolderRole>) -> Result<()> {
        self.db.execute("UPDATE folders SET alias = ?2 WHERE id = ?1", params![id, role.map(FolderRole::as_str)])?;
        if role.is_some() {
            self.db.execute("DELETE FROM labels WHERE folder_id = ?1", [id])?;
        }
        Ok(())
    }

    /// Le serveur a renommé le dossier : ses messages et son étiquette suivent.
    pub fn rename_folder(&mut self, id: FolderId, path: &str, name: &str) -> Result<()> {
        let old: String = self.db.query_row("SELECT display_name FROM folders WHERE id = ?1", [id], |r| r.get(0))?;
        let tx = self.db.transaction()?;
        tx.execute("UPDATE folders SET imap_path = ?2, display_name = ?3 WHERE id = ?1", params![id, path, name])?;
        tx.execute("UPDATE OR REPLACE labels SET name = ?2 WHERE folder_id = ?1", params![id, name])?;
        tx.commit()?;
        self.rename_in_settings(&old, name)
    }

    pub fn forget_folder(&mut self, id: FolderId) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM labels WHERE folder_id = ?1", [id])?;
        tx.execute("DELETE FROM folders WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    fn labelled(&self, account: AccountId, name: &str) -> Result<Vec<MessageId>> {
        let mut st = self.db.prepare("SELECT ml.message_id FROM message_labels ml JOIN labels l ON l.id = ml.label_id WHERE l.account_id = ?1 AND l.name = ?2")?;
        let ids = st.query_map(params![account, name], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Étiquette sans dossier : chaque message change de mot-clé.
    pub fn rename_label(&mut self, account: AccountId, old: &str, new: &str) -> Result<()> {
        let ids = self.labelled(account, old)?;
        self.upsert_label(account, new, None)?;
        self.apply(&ids, &Action::Label { name: new.to_owned(), add: true })?;
        self.delete_label(account, old)?;
        self.rename_in_settings(old, new)
    }

    /// Retire l'étiquette de ses messages, qui restent où ils sont.
    pub fn delete_label(&mut self, account: AccountId, name: &str) -> Result<()> {
        let ids = self.labelled(account, name)?;
        self.apply(&ids, &Action::Label { name: name.to_owned(), add: false })?;
        self.db.execute("DELETE FROM labels WHERE account_id = ?1 AND name = ?2 AND folder_id IS NULL", params![account, name])?;
        Ok(())
    }

    /// Favoris et étiquettes masquées gardent leur choix sous le nouveau nom.
    fn rename_in_settings(&self, old: &str, new: &str) -> Result<()> {
        for rest in self.settings_with_prefix("favourites")? {
            let key = format!("favourites{rest}");
            let Some(mut keys) = self.setting(&key)?.and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok()) else { continue };
            let wanted = View::Label(old.to_owned()).key();
            if let Some(k) = keys.iter_mut().find(|k| **k == wanted) {
                *k = View::Label(new.to_owned()).key();
                self.set_setting(&key, &serde_json::to_string(&keys)?)?;
            }
        }
        if self.hidden_labels()?.iter().any(|h| h == old) {
            self.hide_label(old, false)?;
            self.hide_label(new, true)?;
        }
        Ok(())
    }

    /// Avance ou recule une étiquette d'un rang, dans tous les comptes.
    pub fn move_label(&mut self, name: &str, up: bool) -> Result<()> {
        let mut names = self.label_names(None)?;
        let Some(i) = names.iter().position(|n| n == name) else { return Ok(()) };
        let j = if up { i.checked_sub(1) } else { Some(i + 1).filter(|j| *j < names.len()) };
        let Some(j) = j else { return Ok(()) };
        names.swap(i, j);
        let tx = self.db.transaction()?;
        for (order, n) in names.iter().enumerate() {
            tx.execute("UPDATE labels SET sort_order = ?2 WHERE name = ?1", params![n, order as i64])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Étiquettes retirées de la colonne ; leurs messages restent dans « Tous les messages ».
    pub fn hidden_labels(&self) -> Result<Vec<String>> {
        Ok(self.setting("hidden_labels")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
    }

    pub fn hide_label(&self, name: &str, hide: bool) -> Result<()> {
        let mut names = self.hidden_labels()?;
        names.retain(|n| n != name);
        if hide {
            names.push(name.to_owned());
        }
        self.set_setting("hidden_labels", &serde_json::to_string(&names)?)
    }

    /// Recherches enregistrées : nom et texte.
    pub fn searches(&self) -> Result<Vec<(String, String)>> {
        Ok(self.setting("searches")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
    }

    /// `None` retire la recherche.
    pub fn save_search(&self, name: &str, query: Option<&str>) -> Result<()> {
        let mut all = self.searches()?;
        match (all.iter().position(|s| s.0 == name), query) {
            (Some(i), Some(q)) => all[i].1 = q.to_owned(),
            (Some(i), None) => {
                all.remove(i);
            }
            (None, Some(q)) => all.push((name.to_owned(), q.to_owned())),
            (None, None) => {}
        }
        self.set_setting("searches", &serde_json::to_string(&all)?)
    }

    // --- Réglages --------------------------------------------------------

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn settings_with_prefix(&self, prefix: &str) -> Result<Vec<String>> {
        self.db
            .prepare_cached("SELECT substr(key, length(?1) + 1) FROM settings WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key")?
            .query_map([prefix], |r| r.get(0))?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    pub fn remove_setting(&self, key: &str) -> Result<()> {
        self.db.execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn set_vip(&self, address: &str, vip: bool) -> Result<()> {
        let sql = if vip { "INSERT OR IGNORE INTO vip_senders (address) VALUES (?1)" } else { "DELETE FROM vip_senders WHERE address = ?1" };
        self.db.execute(sql, [address.to_lowercase()])?;
        Ok(())
    }

    pub fn is_vip(&self, address: &str) -> Result<bool> {
        Ok(self.db.query_row("SELECT EXISTS (SELECT 1 FROM vip_senders WHERE address = ?1)", [address.to_lowercase()], |r| r.get(0))?)
    }

    /// Adresses déjà utilisées, les plus fréquentes d'abord.
    pub fn complete_address(&self, prefix: &str, limit: usize) -> Result<Vec<Address>> {
        let p = prefix.trim().to_lowercase().replace(['%', '_', '\\'], "");
        if p.is_empty() {
            return Ok(Vec::new());
        }
        self.db
            .prepare_cached("SELECT name, address FROM known_addresses WHERE address LIKE ?1 || '%' OR name LIKE '%' || ?1 || '%' ORDER BY sent_count DESC, address LIMIT ?2")?
            .query_map(params![p, limit as i64], |r| Ok(Address { name: r.get(0)?, addr: r.get(1)? }))?
            .map(|r| r.map_err(Into::into))
            .collect()
    }
}

/// Recalcule les compteurs d'un dossier, dans la transaction qui l'a modifié.
pub(crate) fn recount(db: &Connection, folder: FolderId) -> Result<()> {
    db.prepare_cached(
        "UPDATE folders SET (unread_count, total_count) =
           (SELECT COUNT(*) FILTER (WHERE is_read = 0), COUNT(*) FROM messages WHERE folder_id = ?1) WHERE id = ?1",
    )?
    .execute([folder])?;
    Ok(())
}

fn conversion(column: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidColumnName(column.to_owned())
}

fn favourites_key(account: Option<AccountId>) -> String {
    account.map_or("favourites:all".into(), |id| format!("favourites:{id}"))
}

/// Les versions précédentes gardaient l'encodage de certains extraits.
fn repair_snippets(db: &Connection) -> Result<()> {
    let found: Vec<(MessageId, String)> = db
        .prepare("SELECT id, snippet FROM messages WHERE snippet GLOB '*=[0-9A-F][0-9A-F]*' AND snippet NOT LIKE '%://%'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, snippet) in found {
        db.execute("UPDATE messages SET snippet = ?2 WHERE id = ?1", params![id, text::unquote(&snippet)])?;
    }
    Ok(())
}

fn account(r: &Row) -> rusqlite::Result<Account> {
    let security = |c: &str| Security::parse(&r.get::<_, String>(c)?).ok_or_else(|| conversion(c));
    Ok(Account {
        id: r.get("id")?,
        address: r.get("address")?,
        display_name: r.get("display_name")?,
        short_label: r.get("short_label")?,
        color: r.get("color")?,
        avatar: r.get("avatar")?,
        imap_host: r.get("imap_host")?,
        imap_port: r.get("imap_port")?,
        imap_security: security("imap_security")?,
        smtp_host: r.get("smtp_host")?,
        smtp_port: r.get("smtp_port")?,
        smtp_security: security("smtp_security")?,
        login: r.get("login")?,
        auth_kind: AuthKind::parse(&r.get::<_, String>("auth_kind")?).ok_or_else(|| conversion("auth_kind"))?,
        secret_ref: r.get("secret_ref")?,
        is_gmail: r.get("is_gmail")?,
        enabled: r.get("enabled")?,
    })
}

fn folder(r: &Row) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: r.get("id")?,
        account_id: r.get("account_id")?,
        imap_path: r.get("imap_path")?,
        display_name: r.get("display_name")?,
        role: r.get::<_, Option<String>>("role")?.as_deref().and_then(FolderRole::parse),
        uidvalidity: r.get("uidvalidity")?,
        uidnext: r.get("uidnext")?,
        highest_modseq: r.get::<_, Option<i64>>("highest_modseq")?.map(|m| m as u64),
        unread_count: r.get("unread_count")?,
        total_count: r.get("total_count")?,
        server_count: r.get("server_count")?,
    })
}
