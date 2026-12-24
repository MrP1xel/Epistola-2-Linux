//! Moteur : une tâche par compte, plus une connexion d'écoute (IDLE).
//!
//! L'interface ne voit que des `SyncEvent` et la base ; jamais une réponse IMAP.

use crate::imap::{Connection, uid_set};
use crate::secrets::Secrets;
use crate::smtp::{self, Outcome};
use crate::{Error, Result};
use epistola_core::*;
use epistola_store::{BodyUpdate, NewMessage, PendingAction, PendingKind, Store, now};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

#[derive(Debug, Clone)]
pub enum SyncEvent {
    Antivirus(crate::Antivirus),
    /// Les pièces jointes de ce message viennent d'être examinées.
    Scanned(MessageId),
    /// Virus trouvé dans ce message.
    Threat(MessageId, String),
    State(AccountId, AccountState),
    /// La base a changé : relire ce qui est affiché.
    Changed,
    /// Messages non lus arrivés en réception après la première synchro.
    NewMail(Vec<MessageId>),
    BodyReady(MessageId),
    BodyFailed(MessageId, String),
    /// Une action refusée par le serveur, déjà annulée localement.
    ActionFailed(String),
}

type Emit = Arc<dyn Fn(SyncEvent) + Send + Sync>;

enum Command {
    SyncNow,
    /// Les comptes ont changé dans la base.
    Reload,
    /// De nouvelles actions attendent dans la file.
    Push,
    Body(AccountId, MessageId),
    Stop,
}

enum Task {
    SyncNow,
    Push,
    Body(MessageId),
    InboxChanged,
}

pub struct Engine {
    tx: UnboundedSender<Command>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    pub fn start(store: Store, cache: PathBuf, secrets: Secrets, emit: impl Fn(SyncEvent) + Send + Sync + 'static) -> Result<Self> {
        let (tx, rx) = unbounded_channel();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let emit: Emit = Arc::new(emit);
        let thread = std::thread::Builder::new().name("epistola-sync".into()).spawn(move || {
            runtime.block_on(supervise(store, cache, secrets, emit, rx));
            runtime.shutdown_timeout(Duration::from_secs(1));
        })?;
        Ok(Self { tx, thread: Some(thread) })
    }

    fn send(&self, c: Command) {
        // Le moteur arrêté, il n'y a plus rien à faire de la commande.
        let _ = self.tx.send(c);
    }

    pub fn sync_now(&self) {
        self.send(Command::SyncNow);
    }
    pub fn reload_accounts(&self) {
        self.send(Command::Reload);
    }
    pub fn push(&self) {
        self.send(Command::Push);
    }
    pub fn fetch_body(&self, account: AccountId, id: MessageId) {
        self.send(Command::Body(account, id));
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.send(Command::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Running {
    account: Account,
    tx: UnboundedSender<Task>,
    handle: tokio::task::JoinHandle<()>,
}

async fn supervise(mut store: Store, cache: PathBuf, secrets: Secrets, emit: Emit, mut rx: UnboundedReceiver<Command>) {
    match store.recover_pending() {
        Ok(0) => {}
        Ok(_) => emit(SyncEvent::ActionFailed("Un envoi a été interrompu : vérifie les messages envoyés".into())),
        Err(e) => tracing::error!("reprise de la file : {e}"),
    }
    let mut running: HashMap<AccountId, Running> = HashMap::new();
    let mut command = Command::Reload;
    loop {
        match command {
            Command::Stop => break,
            Command::SyncNow | Command::Push => {
                for r in running.values() {
                    let _ = r.tx.send(if matches!(command, Command::Push) { Task::Push } else { Task::SyncNow });
                }
            }
            Command::Body(account, id) => {
                if let Some(r) = running.get(&account) {
                    let _ = r.tx.send(Task::Body(id));
                }
            }
            Command::Reload => {
                let accounts: Vec<Account> = store.accounts().unwrap_or_default().into_iter().filter(|a| a.enabled).collect();
                running.retain(|_, r| {
                    let keep = accounts.contains(&r.account);
                    if !keep {
                        r.handle.abort();
                    }
                    keep
                });
                for account in accounts {
                    if running.contains_key(&account.id) {
                        continue;
                    }
                    let own = match store.reopen() {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::error!("{e}");
                            continue;
                        }
                    };
                    let (tx, task_rx) = unbounded_channel();
                    let worker = Worker {
                        account: account.clone(),
                        store: own,
                        cache: cache.join(account.id.to_string()),
                        secrets: secrets.clone(),
                        emit: emit.clone(),
                        safe_fetch: false,
                        inbox_dirty: false,
                        folders_dirty: false,
                        reading: None,
                        strikes: 0,
                        batch: BATCH,
                        skipped: HashSet::new(),
                        no_flags: HashSet::new(),
                    };
                    let handle = tokio::spawn(worker.run(task_rx, tx.clone()));
                    running.insert(account.id, Running { account, tx, handle });
                }
            }
        }
        command = match rx.recv().await {
            Some(c) => c,
            None => break,
        };
    }
    for r in running.values() {
        r.handle.abort();
    }
}

struct Worker {
    account: Account,
    store: Store,
    cache: PathBuf,
    secrets: Secrets,
    emit: Emit,
    /// Le serveur écrit des BODYSTRUCTURE illisibles : on s'en passe.
    safe_fetch: bool,
    inbox_dirty: bool,
    /// La liste des dossiers vient de changer.
    folders_dirty: bool,
    /// Lecture en cours, pour savoir quoi éviter si elle coupe la session.
    reading: Option<Reading>,
    /// Coupures réseau successives pendant une lecture.
    strikes: u32,
    batch: usize,
    /// Messages dont le serveur ne sait pas donner les en-têtes.
    skipped: HashSet<(FolderId, u32)>,
    /// Dossiers dont la relecture des drapeaux échoue.
    no_flags: HashSet<FolderId>,
}

/// Un seul message illisible ne doit jamais bloquer ceux qui le suivent.
#[derive(Clone)]
enum Reading {
    Headers(FolderId, Vec<u32>),
    Flags(FolderId),
    Body(MessageId),
}

/// Arrête la tâche d'écoute avec la session qui l'a lancée.
struct Watcher(tokio::task::JoinHandle<()>);
impl Drop for Watcher {
    fn drop(&mut self) {
        self.0.abort();
    }
}

const FULL_SYNC_EVERY: Duration = Duration::from_secs(5 * 60);
const BATCH: usize = 200;
/// Messages récents dont l'extrait est lu avec les en-têtes.
const PREVIEWS: usize = 1000;

impl Worker {
    fn state(&self, s: AccountState) {
        (self.emit)(SyncEvent::State(self.account.id, s));
    }

    async fn run(mut self, mut rx: UnboundedReceiver<Task>, tx: UnboundedSender<Task>) {
        let mut failures = 0u32;
        loop {
            self.state(AccountState::Connecting);
            let was_safe = self.safe_fetch;
            let started = tokio::time::Instant::now();
            let error = match self.session(&mut rx, &tx).await {
                Ok(()) => return,
                Err(e) => e,
            };
            tracing::warn!(account = self.account.id, "session interrompue : {error}");
            if self.work_around(&error) {
                continue;
            }
            // Une session qui a tenu repart de zéro.
            failures = if started.elapsed() > Duration::from_secs(60) { 1 } else { failures + 1 };
            let wait = match &error {
                Error::Auth(m) => {
                    self.state(AccountState::AuthError(m.clone()));
                    // Pas de boucle sur un mot de passe refusé : on attend un geste.
                    None
                }
                Error::Protocol(_) if !was_safe => {
                    self.safe_fetch = true;
                    continue;
                }
                e => {
                    self.state(AccountState::Offline(e.to_string()));
                    Some(backoff(failures))
                }
            };
            let deadline = wait.map(|w| tokio::time::Instant::now() + w);
            loop {
                let task = match deadline {
                    Some(d) => tokio::select! { t = rx.recv() => t, _ = tokio::time::sleep_until(d) => break },
                    None => rx.recv().await,
                };
                match task {
                    None => return,
                    Some(Task::SyncNow) => break,
                    Some(Task::Body(id)) => (self.emit)(SyncEvent::BodyFailed(id, "Hors ligne : ce message n'est pas encore téléchargé".into())),
                    // La file est relue à la reconnexion.
                    Some(Task::Push | Task::InboxChanged) => {}
                }
            }
        }
    }

    /// Contourne la lecture qui vient de couper la session. `true` : réessayer tout de suite.
    fn work_around(&mut self, error: &Error) -> bool {
        let Some(reading) = self.reading.take() else { return false };
        match error {
            Error::Protocol(_) => {}
            // Une coupure isolée vient du réseau ; répétée au même endroit, du message.
            Error::Network(_) => {
                self.strikes += 1;
                if self.strikes < 3 {
                    return false;
                }
            }
            _ => return false,
        }
        self.strikes = 0;
        match reading {
            Reading::Headers(..) if !self.safe_fetch => self.safe_fetch = true,
            Reading::Headers(folder, uids) => self.shrink(folder, &uids),
            Reading::Flags(folder) => {
                self.no_flags.insert(folder);
            }
            Reading::Body(id) => {
                if self.store.set_body_state(id, "error").is_err() {
                    return false;
                }
                (self.emit)(SyncEvent::BodyFailed(id, "Le serveur n'arrive pas à envoyer ce message".into()));
            }
        }
        true
    }

    /// Réduit le lot jusqu'à isoler le message fautif, puis passe outre.
    fn shrink(&mut self, folder: FolderId, uids: &[u32]) {
        match uids {
            [uid] => {
                tracing::warn!("message {uid} du dossier {folder} illisible, ignoré");
                self.skipped.insert((folder, *uid));
            }
            _ => self.batch = (uids.len() / 6).max(1),
        }
    }

    fn read_done(&mut self) {
        self.reading = None;
        self.strikes = 0;
    }

    async fn session(&mut self, rx: &mut UnboundedReceiver<Task>, tx: &UnboundedSender<Task>) -> Result<()> {
        let access = self.secrets.access(&self.account).await?;
        let mut c = Connection::open(&self.account, &access.imap).await?;
        let _watcher = c.idle.then(|| Watcher(tokio::spawn(watch(self.account.clone(), self.secrets.clone(), tx.clone()))));
        let mut next_full = tokio::time::Instant::now();
        loop {
            self.push_pending(&mut c).await?;
            if std::mem::take(&mut self.folders_dirty) || tokio::time::Instant::now() >= next_full {
                self.state(AccountState::Syncing);
                self.inbox_dirty = false;
                self.sync_all(&mut c, rx).await?;
                next_full = tokio::time::Instant::now() + FULL_SYNC_EVERY;
                self.state(AccountState::Connected);
            } else if self.inbox_dirty {
                self.inbox_dirty = false;
                if let Some(inbox) = self.store.folder_by_role(self.account.id, FolderRole::Inbox)? {
                    self.sync_folder(&mut c, &inbox, rx).await?;
                    self.prefetch(&mut c).await?;
                }
            }
            // Ce qui est arrivé pendant la synchro passe avant l'attente.
            let send_at = self.store.next_send_at(self.account.id)?;
            let mut wake = next_full;
            if let Some(t) = send_at {
                let delay = Duration::from_secs((t - now()).max(0) as u64) + Duration::from_millis(50);
                wake = wake.min(tokio::time::Instant::now() + delay);
            }
            tokio::select! {
                task = rx.recv() => match task {
                    None => return Ok(()),
                    Some(Task::SyncNow) => next_full = tokio::time::Instant::now(),
                    Some(t) => self.handle(&mut c, t).await?,
                },
                _ = tokio::time::sleep_until(wake) => {}
            }
        }
    }

    async fn handle(&mut self, c: &mut Connection, task: Task) -> Result<()> {
        match task {
            Task::Body(id) => self.fetch_body(c, id).await,
            Task::InboxChanged => {
                self.inbox_dirty = true;
                Ok(())
            }
            Task::Push | Task::SyncNow => Ok(()),
        }
    }

    /// Entre deux lots : un message ouvert ou une action ne doivent pas attendre
    /// la fin d'une longue synchro.
    async fn interleave(&mut self, c: &mut Connection, rx: &mut UnboundedReceiver<Task>) -> Result<()> {
        while let Ok(task) = rx.try_recv() {
            self.handle(c, task).await?;
        }
        self.push_pending(c).await
    }

    async fn sync_all(&mut self, c: &mut Connection, rx: &mut UnboundedReceiver<Task>) -> Result<()> {
        let mut keep = Vec::new();
        let mut folders = Vec::new();
        for f in c.folders().await? {
            let id = self.store.upsert_folder(self.account.id, &f.path, &f.name, f.role)?;
            self.store.set_folder_alias(id, f.alias)?;
            if f.role.is_none() && f.alias.is_none() {
                self.store.upsert_label(self.account.id, &f.name, Some(id))?;
            }
            keep.push(id);
            folders.push(id);
        }
        self.store.retain_folders(self.account.id, &keep)?;
        (self.emit)(SyncEvent::Changed);
        for id in folders {
            let folder = self.store.folder(id)?;
            // « Tous les messages » de Gmail reste sur le serveur.
            if folder.role == Some(FolderRole::All) {
                continue;
            }
            match self.sync_folder(c, &folder, rx).await {
                // Un dossier illisible (droits, nom étrange) ne bloque pas les autres.
                Err(Error::Refused(m)) => tracing::warn!("dossier {} ignoré : {m}", folder.id),
                r => r?,
            }
            if folder.role == Some(FolderRole::Inbox) {
                self.prefetch(c).await?;
            }
            if folder.role == Some(FolderRole::Sent) && self.store.reclassify_known_senders()? {
                (self.emit)(SyncEvent::Changed);
            }
        }
        Ok(())
    }

    async fn sync_folder(&mut self, c: &mut Connection, folder: &Folder, rx: &mut UnboundedReceiver<Task>) -> Result<()> {
        let path = folder.imap_path.as_str();
        let mailbox = c.select(path).await?;
        let validity = mailbox.uid_validity.unwrap_or(0);
        let first = folder.uidvalidity.is_none();
        let mut folder = folder.clone();
        if !first && folder.uidvalidity != Some(validity) {
            self.store.reset_folder(folder.id)?;
            folder = self.store.folder(folder.id)?;
        }
        self.store.set_server_count(folder.id, mailbox.exists)?;
        let labels = self.store.label_names(Some(self.account.id))?;
        let known = self.store.known_uids(folder.id)?;

        let unchanged = mailbox.uid_next.is_some() && mailbox.uid_next == folder.uidnext && mailbox.exists as usize == known.len();
        let mut arrived = Vec::new();
        if !unchanged {
            // Comparer les listes d'UID rend la synchro initiale, l'incrémentale et
            // la reprise après coupure identiques.
            let present = c.all_uids(mailbox.exists).await?;
            // Sur une liste incomplète, une absence ne prouve pas une suppression.
            if present.len() >= mailbox.exists as usize && self.store.remove_missing(folder.id, &present)? {
                (self.emit)(SyncEvent::Changed);
            }
            let missing: Vec<u32> =
                present.iter().rev().filter(|u| known.binary_search(u).is_err() && !self.skipped.contains(&(folder.id, **u))).copied().collect();
            let mut next = 0;
            while next < missing.len() {
                if next > 0 {
                    self.interleave(c, rx).await?;
                    c.ensure_selected(path).await?;
                }
                let batch = &missing[next..missing.len().min(next + self.batch)];
                self.reading = Some(Reading::Headers(folder.id, batch.to_vec()));
                let messages = c.headers(folder.id, batch, next < PREVIEWS, self.safe_fetch, &labels).await?;
                self.read_done();
                arrived.extend(self.store.ingest(self.account.id, folder.id, &messages)?);
                (self.emit)(SyncEvent::Changed);
                let left = absent(batch, &messages);
                if !left.is_empty() {
                    arrived.extend(self.recover(c, folder.id, left, &labels).await?);
                }
                next += batch.len();
                self.batch = (self.batch * 4).min(BATCH);
            }
        }

        if !known.is_empty() && !first && !self.no_flags.contains(&folder.id) {
            self.reading = Some(Reading::Flags(folder.id));
            let updates = match (c.condstore, folder.highest_modseq, mailbox.highest_modseq) {
                (true, Some(old), Some(new)) if old == new => Vec::new(),
                (true, Some(old), Some(_)) => c.flags("1:*", Some(old), &labels).await?,
                _ => c.flags(&uid_set(&known[known.len().saturating_sub(500)..]), None, &labels).await?,
            };
            self.read_done();
            if self.store.update_flags(folder.id, &updates)? {
                (self.emit)(SyncEvent::Changed);
            }
        }
        self.store.set_folder_sync(folder.id, validity, mailbox.uid_next, mailbox.highest_modseq)?;

        if folder.role == Some(FolderRole::Inbox) && !first {
            let unread: Vec<MessageId> = arrived.into_iter().filter(|id| self.store.message(*id).is_ok_and(|m| !m.row.is_read)).collect();
            if !unread.is_empty() {
                (self.emit)(SyncEvent::NewMail(unread));
            }
        }
        Ok(())
    }

    /// Redemande autrement les messages qu'un serveur a passés sous silence.
    async fn recover(&mut self, c: &mut Connection, folder: FolderId, left: Vec<u32>, labels: &[String]) -> Result<Vec<MessageId>> {
        tracing::warn!("{} messages omis par le serveur dans le dossier {folder}, nouvel essai", left.len());
        let mut arrived = Vec::new();
        let mut queue = vec![left];
        while let Some(uids) = queue.pop() {
            self.reading = Some(Reading::Headers(folder, uids.clone()));
            let messages = c.minimal_headers(folder, &uids, labels).await?;
            self.read_done();
            arrived.extend(self.store.ingest(self.account.id, folder, &messages)?);
            (self.emit)(SyncEvent::Changed);
            let left = absent(&uids, &messages);
            if left.is_empty() {
                continue;
            }
            // La réponse s'arrête sur un message fautif : on l'isole pour lire les suivants.
            if left.len() < uids.len() {
                queue.push(left);
            } else if uids.len() == 1 {
                self.shrink(folder, &uids);
            } else {
                queue.extend(left.chunks((left.len() / 6).max(1)).map(<[u32]>::to_vec));
            }
        }
        Ok(arrived)
    }

    async fn prefetch(&mut self, c: &mut Connection) -> Result<()> {
        for id in self.store.bodies_to_prefetch(self.account.id, 20)? {
            self.fetch_body(c, id).await?;
        }
        Ok(())
    }

    async fn fetch_body(&mut self, c: &mut Connection, id: MessageId) -> Result<()> {
        // Le message a pu être supprimé entre-temps.
        let Ok(m) = self.store.message(id) else { return Ok(()) };
        if m.body_state == "cached" {
            (self.emit)(SyncEvent::BodyReady(id));
            return Ok(());
        }
        let (_, _, uid, header_id) = self.store.location(id)?;
        self.reading = Some(Reading::Body(id));
        let answer = match c.locate(&m.folder.imap_path, uid, header_id.as_deref()).await {
            Ok(Some(uid)) => c.body(uid).await,
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        };
        let raw = match answer {
            Ok(raw) => raw,
            Err(Error::Refused(e)) => {
                self.read_done();
                self.store.set_body_state(id, "error")?;
                (self.emit)(SyncEvent::BodyFailed(id, format!("Le serveur refuse ce message : {e}")));
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        self.read_done();
        let Some(raw) = raw else {
            self.store.set_body_state(id, "error")?;
            (self.emit)(SyncEvent::BodyFailed(id, "Ce message n'est plus sur le serveur".into()));
            return Ok(());
        };
        private_dir(&self.cache)?;
        let file = self.cache.join(format!("{id}.eml"));
        std::fs::write(&file, &raw)?;
        let parsed = mime::parse(&raw).unwrap_or_default();
        self.store.save_body(
            id,
            &BodyUpdate { text: parsed.text, html: parsed.html, eml_path: Some(file.to_string_lossy().into_owned()), attachments: parsed.attachments, authenticated: parsed.headers.authenticated },
        )?;
        (self.emit)(SyncEvent::BodyReady(id));
        Ok(())
    }

    // --- File d'actions ----------------------------------------------------

    async fn push_pending(&mut self, c: &mut Connection) -> Result<()> {
        while let Some(action) = self.store.next_pending(self.account.id)? {
            match self.execute(c, &action).await {
                Ok(true) => self.store.pending_done(&action)?,
                // Envoi reporté : déjà remis en file.
                Ok(false) => {}
                Err(e @ (Error::Network(_) | Error::Protocol(_))) => {
                    self.store.pending_retry(action.id, &e.to_string())?;
                    return Err(e);
                }
                Err(e) => {
                    self.store.pending_failed(&action, &e.to_string())?;
                    (self.emit)(SyncEvent::ActionFailed(e.to_string()));
                    (self.emit)(SyncEvent::Changed);
                }
            }
        }
        Ok(())
    }

    fn path(&self, folder: FolderId) -> Result<Folder> {
        self.store.folder(folder).map_err(|_| Error::Refused("Le dossier n'existe plus".into()))
    }

    async fn execute(&mut self, c: &mut Connection, action: &PendingAction) -> Result<bool> {
        const GONE: &str = "Message introuvable sur le serveur";
        let gone = || Error::Refused(GONE.into());
        match &action.kind {
            PendingKind::SetFlag { at, flag, on } => {
                let folder = self.path(at.folder)?;
                let uid = c.locate(&folder.imap_path, at.uid, at.header_id.as_deref()).await?.ok_or_else(gone)?;
                c.set_flag(uid, flag, *on).await?;
            }
            PendingKind::Label { at, name, add } => {
                let folder = self.path(at.folder)?;
                let uid = c.locate(&folder.imap_path, at.uid, at.header_id.as_deref()).await?.ok_or_else(gone)?;
                let label = self.store.label_folder(self.account.id, name)?;
                c.set_label(uid, name, label.as_ref().map(|f| f.imap_path.as_str()), *add).await?;
            }
            PendingKind::Move { at, to } => {
                let (from, to) = (self.path(at.folder)?, self.path(*to)?);
                if to.uidvalidity.is_none() && to.role != Some(FolderRole::All) {
                    c.create(&to.imap_path).await?;
                }
                match c.locate(&from.imap_path, at.uid, at.header_id.as_deref()).await? {
                    Some(uid) => c.move_to(&[uid], &to.imap_path).await?,
                    // Déjà déplacé, par un autre client ou un essai précédent.
                    None if at.header_id.is_some() && c.locate(&to.imap_path, None, at.header_id.as_deref()).await?.is_some() => {}
                    None => return Err(gone()),
                }
            }
            PendingKind::DeleteForever { at } => {
                let folder = self.path(at.folder)?;
                if let Some(uid) = c.locate(&folder.imap_path, at.uid, at.header_id.as_deref()).await? {
                    c.delete(&[uid]).await?;
                }
            }
            PendingKind::Send { eml_path, from, recipients, draft_id, .. } => {
                let eml = std::fs::read(eml_path)?;
                // La session peut durer plus longtemps qu'un jeton.
                let access = self.secrets.access(&self.account).await?;
                match smtp::send(&self.account, access.smtp.as_ref(), from, recipients, &eml).await {
                    Outcome::Sent => {
                        // Étape séparée : un échec de copie ne doit jamais renvoyer le message.
                        if self.account.is_gmail {
                            let _ = std::fs::remove_file(eml_path);
                        } else {
                            self.store.enqueue(self.account.id, None, &PendingKind::AppendSent { eml_path: eml_path.clone() })?;
                        }
                        if let Some(id) = draft_id {
                            crate::discard_draft(&mut self.store, self.account.id, id)?;
                        }
                        self.mark_answered(&eml)?;
                        (self.emit)(SyncEvent::Changed);
                    }
                    Outcome::TryLater(e) => {
                        tracing::warn!("envoi reporté : {e}");
                        let wait = 60 * (action.attempts + 1).min(30);
                        self.store.postpone_send(action.id, now() + wait, &e)?;
                        return Ok(false);
                    }
                    Outcome::Rejected(e) => return Err(Error::Refused(format!("Message non envoyé : {e}"))),
                    Outcome::Unsure(e) => return Err(Error::Refused(format!("Envoi interrompu, vérifie les messages envoyés : {e}"))),
                }
            }
            PendingKind::AppendSent { eml_path } => {
                let id = self.store.role_folder(self.account.id, FolderRole::Sent)?;
                let sent = self.path(id)?;
                if sent.uidvalidity.is_none() {
                    c.create(&sent.imap_path).await?;
                }
                let eml = std::fs::read(eml_path)?;
                let header_id = mime::parse_headers(&eml).message_id;
                // Certains serveurs rangent eux-mêmes une copie, et un essai précédent a pu aboutir.
                if c.locate(&sent.imap_path, None, header_id.as_deref()).await?.is_none() {
                    c.append(&sent.imap_path, "(\\Seen)", &eml).await?;
                }
                let _ = std::fs::remove_file(eml_path);
            }
            PendingKind::SaveDraft { eml_path, header_id } => {
                let id = self.store.role_folder(self.account.id, FolderRole::Drafts)?;
                let drafts = self.path(id)?;
                if drafts.uidvalidity.is_none() {
                    c.create(&drafts.imap_path).await?;
                }
                let eml = std::fs::read(eml_path)?;
                let old = self.drafts_with_id(c, &drafts, header_id).await?;
                // L'ancien n'est retiré qu'une fois le nouveau enregistré.
                c.append(&drafts.imap_path, "(\\Draft \\Seen)", &eml).await?;
                if !old.is_empty() {
                    c.select(&drafts.imap_path).await?;
                    c.delete(&old).await?;
                }
            }
            PendingKind::CreateFolder { name } => {
                c.create_folder(name).await?;
                self.folders_dirty = true;
            }
            PendingKind::RenameFolder { folder, name } => {
                let from = self.path(*folder)?;
                let path = c.rename_folder(&from.imap_path, name).await?;
                self.store.rename_folder(from.id, &path, name)?;
                self.folders_dirty = true;
            }
            PendingKind::DeleteFolder { folder } => {
                let folder = self.path(*folder)?;
                // Supprimer un libellé Gmail laisse les messages en place ; ailleurs, ils partiraient avec le dossier.
                if !c.gmail {
                    let trash = self.path(self.store.role_folder(self.account.id, FolderRole::Trash)?)?;
                    if trash.uidvalidity.is_none() {
                        c.create(&trash.imap_path).await?;
                    }
                    c.select(&folder.imap_path).await?;
                    for uids in c.search("ALL").await?.chunks(BATCH) {
                        c.move_to(uids, &trash.imap_path).await?;
                    }
                    let left = c.select(&folder.imap_path).await?.exists;
                    if left > 0 {
                        return Err(Error::Refused(format!("Dossier gardé : {left} messages n'ont pas pu aller à la corbeille")));
                    }
                }
                c.delete_folder(&folder.imap_path).await?;
                self.store.forget_folder(folder.id)?;
                self.folders_dirty = true;
            }
            PendingKind::DeleteDraft { header_id } => {
                if let Some(drafts) = self.store.folder_by_role(self.account.id, FolderRole::Drafts)? {
                    let old = self.drafts_with_id(c, &drafts, header_id).await?;
                    if !old.is_empty() {
                        c.delete(&old).await?;
                    }
                }
            }
        }
        Ok(true)
    }

    async fn drafts_with_id(&mut self, c: &mut Connection, drafts: &Folder, header_id: &str) -> Result<Vec<u32>> {
        c.select(&drafts.imap_path).await?;
        let id: String = header_id.chars().filter(|c| !c.is_control() && *c != '"' && *c != '\\').collect();
        c.search(&format!("HEADER Message-ID \"<{id}>\"")).await
    }

    fn mark_answered(&mut self, eml: &[u8]) -> Result<()> {
        let h = mime::parse_headers(eml);
        if let Some(parent) = h.references.last() {
            self.store.mark_answered(self.account.id, parent)?;
        }
        Ok(())
    }
}

/// UID demandés qui manquent dans la réponse.
fn absent(asked: &[u32], got: &[NewMessage]) -> Vec<u32> {
    let got: HashSet<u32> = got.iter().filter_map(|m| m.uid).collect();
    asked.iter().filter(|u| !got.contains(u)).copied().collect()
}

fn private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn backoff(failures: u32) -> Duration {
    let base = 1u64 << failures.min(9).saturating_sub(1);
    let base = base.min(300) * 1000;
    // Décalage pour que les comptes ne reviennent pas tous en même temps.
    let jitter = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_millis() as u64);
    Duration::from_millis(base + base * jitter / 4000)
}

/// Seconde connexion, en écoute sur la réception.
async fn watch(account: Account, secrets: Secrets, tx: UnboundedSender<Task>) {
    let mut failures = 0;
    loop {
        let session = async {
            let mut c = Connection::open(&account, &secrets.access(&account).await?.imap).await?;
            c.select("INBOX").await?;
            loop {
                failures = 0;
                c = c.wait().await?;
                if tx.send(Task::InboxChanged).is_err() {
                    return Ok::<(), Error>(());
                }
            }
        };
        match session.await {
            Ok(()) | Err(Error::Auth(_)) => return,
            Err(e) => tracing::debug!("écoute interrompue : {e}"),
        }
        failures += 1;
        tokio::time::sleep(backoff(failures)).await;
        // Du courrier a pu arriver pendant la coupure.
        let _ = tx.send(Task::InboxChanged);
    }
}
