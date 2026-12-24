//! Connexion IMAP : ouverture, sélection, lectures et déplacements.

use crate::secrets::{Login, Secret};
use crate::{Error, Result, is_local, mutf7};
use async_imap::error::Error as ImapError;
use async_imap::imap_proto::BodyStructure;
use async_imap::types::{Capability, Fetch, Flag, Mailbox, NameAttribute};
use async_imap::{Client, Session};
use epistola_core::{Account, FolderRole, Security, mime};
use epistola_store::{FlagUpdate, NewMessage};
use futures::TryStreamExt;
use std::fmt::Debug;
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send + Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Debug> Io for T {}
type Stream = Box<dyn Io>;

impl From<ImapError> for Error {
    fn from(e: ImapError) -> Self {
        match e {
            ImapError::No(m) | ImapError::Bad(m) => Error::Refused(m),
            ImapError::Validate(e) => Error::Refused(e.to_string()),
            // Le lecteur signale une réponse illisible par une erreur « other ».
            ImapError::Io(e) if e.kind() == std::io::ErrorKind::Other => Error::Protocol(e.to_string()),
            ImapError::Parse(e) => Error::Protocol(e.to_string()),
            e => Error::Network(e.to_string()),
        }
    }
}

/// Aucune opération réseau ne doit pouvoir bloquer un compte indéfiniment.
pub async fn timed<T, E: Into<Error>>(seconds: u64, f: impl Future<Output = std::result::Result<T, E>>) -> Result<T> {
    match tokio::time::timeout(Duration::from_secs(seconds), f).await {
        Ok(r) => r.map_err(Into::into),
        Err(_) => Err(Error::Network("le serveur ne répond plus".into())),
    }
}

fn tls() -> &'static TlsConnector {
    static TLS: OnceLock<TlsConnector> = OnceLock::new();
    TLS.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        for cert in rustls_native_certs::load_native_certs().certs {
            let _ = roots.add(cert);
        }
        let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS 1.2 et 1.3 disponibles")
            .with_root_certificates(roots)
            .with_no_client_auth();
        TlsConnector::from(Arc::new(config))
    })
}

pub struct RemoteFolder {
    pub path: String,
    pub name: String,
    pub role: Option<FolderRole>,
    /// Rôle déjà tenu par un autre dossier, d'après le nom.
    pub alias: Option<FolderRole>,
}

pub struct Connection {
    session: Session<Stream>,
    selected: Option<String>,
    pub gmail: bool,
    pub condstore: bool,
    pub idle: bool,
    can_move: bool,
    uidplus: bool,
}

const HEADERS: &str = "BODY.PEEK[HEADER.FIELDS (AUTHENTICATION-RESULTS FROM TO CC REPLY-TO SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES \
LIST-UNSUBSCRIBE AUTO-SUBMITTED PRECEDENCE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)]";

fn quote(s: &str) -> String {
    let clean: String = s.chars().filter(|c| !c.is_control()).collect();
    format!("\"{}\"", clean.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Mot-clé IMAP correspondant à une étiquette (« A CONSERVER » devient « A_CONSERVER »).
fn keyword(label: &str) -> String {
    epistola_core::text::fold(label).to_uppercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// Regroupe des UID triés en plages IMAP.
pub fn uid_set(uids: &[u32]) -> String {
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for u in sorted {
        match out.last_mut() {
            Some((_, end)) if u <= end.saturating_add(1) => *end = u,
            _ => out.push((u, u)),
        }
    }
    out.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}:{b}") }).collect::<Vec<_>>().join(",")
}

/// Le jeton part en premier ; à un refus détaillé, le protocole veut une réponse vide.
struct XOAuth2(Option<String>);
impl async_imap::Authenticator for XOAuth2 {
    type Response = String;
    fn process(&mut self, _: &[u8]) -> String {
        self.0.take().unwrap_or_default()
    }
}

impl Connection {
    pub async fn open(a: &Account, login: &Login) -> Result<Self> {
        let host = a.imap_host.as_str();
        if a.imap_security == Security::Plain && !is_local(host) {
            return Err(Error::Refused("Connexion IMAP non chiffrée refusée".into()));
        }
        let tcp = timed(20, TcpStream::connect((host, a.imap_port))).await.map_err(|e| Error::Network(format!("{host} : {e}")))?;
        tcp.set_nodelay(true)?;
        let encrypt = |io: Stream| async move {
            let name = ServerName::try_from(host.to_owned()).map_err(|_| Error::Refused(format!("Nom de serveur invalide : {host}")))?;
            let s = timed(20, tls().connect(name, io)).await.map_err(|e| Error::Network(format!("TLS avec {host} : {e}")))?;
            Ok::<Stream, Error>(Box::new(s))
        };
        let mut stream: Stream = Box::new(tcp);
        if a.imap_security == Security::Tls {
            stream = encrypt(stream).await?;
        }
        let mut client = Client::new(stream);
        timed(20, client.read_response()).await?.ok_or_else(|| Error::Network(format!("{host} a fermé la connexion")))?;
        if a.imap_security == Security::StartTls {
            timed(20, client.run_command_and_check_ok("STARTTLS", None)).await?;
            client = Client::new(encrypt(client.into_inner()).await?);
        }
        let login = tokio::time::timeout(Duration::from_secs(30), async {
            match &login.secret {
                Secret::Password(p) => client.login(&login.user, p).await,
                Secret::Token(t) => client.authenticate("XOAUTH2", XOAuth2(Some(format!("user={}\x01auth=Bearer {t}\x01\x01", login.user)))).await,
            }
        })
        .await;
        let mut session = match login {
            Ok(Ok(s)) => s,
            Ok(Err((e, _))) => {
                return Err(match e.into() {
                    Error::Refused(m) => Error::Auth(m),
                    e => e,
                });
            }
            Err(_) => return Err(Error::Network(format!("{host} ne répond plus"))),
        };
        let caps = timed(20, session.capabilities()).await?;
        let has = |c: &str| caps.iter().any(|x| matches!(x, Capability::Atom(a) if a.eq_ignore_ascii_case(c)));
        Ok(Self {
            gmail: has("X-GM-EXT-1"),
            condstore: has("CONDSTORE") || has("QRESYNC"),
            idle: has("IDLE"),
            can_move: has("MOVE"),
            uidplus: has("UIDPLUS"),
            session,
            selected: None,
        })
    }

    pub async fn close(mut self) {
        let _ = timed(5, self.session.logout()).await;
    }

    /// Chemin sur le serveur du dossier affiché sous ce nom.
    async fn path_for(&mut self, name: &str) -> Result<String> {
        let names: Vec<_> = timed(60, async { self.session.list(Some(""), Some("*")).await?.try_collect::<Vec<_>>().await }).await?;
        let delimiter = names.iter().find_map(|n| n.delimiter()).unwrap_or("/");
        // Certains serveurs rangent tout sous la réception.
        let root = format!("INBOX{delimiter}");
        let others: Vec<_> = names.iter().map(|n| n.name()).filter(|n| !n.eq_ignore_ascii_case("INBOX")).collect();
        let prefix = if !others.is_empty() && others.iter().all(|n| n.starts_with(&root)) { root } else { String::new() };
        let parts: Vec<&str> = name.split(" / ").map(str::trim).filter(|p| !p.is_empty()).collect();
        if parts.is_empty() || name.chars().any(char::is_control) {
            return Err(Error::Refused("Ce nom de dossier n'est pas valable".into()));
        }
        Ok(format!("{prefix}{}", mutf7::encode(&parts.join(delimiter))))
    }

    /// Nouveau dossier demandé par l'utilisateur : ici, un refus doit se voir.
    pub async fn create_folder(&mut self, name: &str) -> Result<()> {
        let path = self.path_for(name).await?;
        timed(30, self.session.create(&path)).await?;
        let _ = timed(30, self.session.subscribe(&path)).await;
        Ok(())
    }

    /// Renvoie le nouveau chemin.
    pub async fn rename_folder(&mut self, path: &str, name: &str) -> Result<String> {
        let to = self.path_for(name).await?;
        self.leave().await?;
        timed(60, self.session.rename(path, &to)).await?;
        let _ = timed(30, self.session.unsubscribe(path)).await;
        let _ = timed(30, self.session.subscribe(&to)).await;
        Ok(to)
    }

    pub async fn delete_folder(&mut self, path: &str) -> Result<()> {
        self.leave().await?;
        timed(60, self.session.delete(path)).await?;
        let _ = timed(30, self.session.unsubscribe(path)).await;
        Ok(())
    }

    /// Un dossier ouvert ne se renomme pas partout.
    async fn leave(&mut self) -> Result<()> {
        self.select("INBOX").await.map(|_| ())
    }

    pub async fn folders(&mut self) -> Result<Vec<RemoteFolder>> {
        let names: Vec<_> = timed(60, async { self.session.list(Some(""), Some("*")).await?.try_collect::<Vec<_>>().await }).await?;
        let mut out: Vec<RemoteFolder> = Vec::new();
        for n in &names {
            let attributes = n.attributes();
            if attributes.iter().any(|a| matches!(a, NameAttribute::NoSelect))
                // Vues virtuelles de Gmail, déjà couvertes par les drapeaux.
                || attributes.iter().any(|a| matches!(a, NameAttribute::Flagged))
                || attributes.iter().any(|a| matches!(a, NameAttribute::Extension(e) if e.eq_ignore_ascii_case("\\Important")))
            {
                continue;
            }
            let decoded = mutf7::decode(n.name());
            let delimiter = n.delimiter().unwrap_or("/");
            let short = decoded.strip_prefix(&format!("INBOX{delimiter}")).unwrap_or(&decoded).replace(delimiter, " / ");
            let role = if n.name().eq_ignore_ascii_case("INBOX") {
                Some(FolderRole::Inbox)
            } else {
                attributes.iter().find_map(|a| match a {
                    NameAttribute::Sent => Some(FolderRole::Sent),
                    NameAttribute::Drafts => Some(FolderRole::Drafts),
                    NameAttribute::Trash => Some(FolderRole::Trash),
                    NameAttribute::Junk => Some(FolderRole::Spam),
                    NameAttribute::Archive => Some(FolderRole::Archive),
                    NameAttribute::All => Some(FolderRole::All),
                    _ => None,
                })
            };
            out.push(RemoteFolder { path: n.name().to_owned(), name: short, role, alias: None });
        }
        // Repli par nom, seulement pour les rôles que le serveur n'a pas annoncés.
        for i in 0..out.len() {
            if out[i].role.is_none() {
                let guess = role_by_name(&out[i].name);
                if guess.is_some() && !out.iter().any(|f| f.role == guess) {
                    out[i].role = guess;
                } else if guess != Some(FolderRole::Drafts) {
                    // « Sent » à côté d'« Éléments envoyés » : un seul des deux s'affiche.
                    out[i].alias = guess;
                }
            }
        }
        // La réception d'abord : l'interface est utilisable en quelques secondes.
        out.sort_by_key(|f| match f.role {
            Some(FolderRole::Inbox) => 0,
            Some(FolderRole::Sent) => 1,
            Some(FolderRole::Drafts) => 2,
            None => 3,
            _ => 4,
        });
        Ok(out)
    }

    /// Sélectionne et relit l'état du dossier.
    pub async fn select(&mut self, path: &str) -> Result<Mailbox> {
        self.selected = None;
        let mailbox = if self.condstore {
            timed(60, self.session.select_condstore(path)).await?
        } else {
            timed(60, self.session.select(path)).await?
        };
        self.selected = Some(path.to_owned());
        Ok(mailbox)
    }

    /// Resélectionne seulement si une autre opération a changé de dossier.
    pub async fn ensure_selected(&mut self, path: &str) -> Result<()> {
        if self.selected.as_deref() != Some(path) {
            self.select(path).await?;
        }
        Ok(())
    }

    /// Crée un dossier. Un refus (il existe déjà) n'est pas une erreur.
    pub async fn create(&mut self, path: &str) -> Result<()> {
        match timed(30, self.session.create(path)).await {
            Ok(()) => {
                let _ = timed(30, self.session.subscribe(path)).await;
                Ok(())
            }
            Err(Error::Refused(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Tous les UID du dossier sélectionné, qui annonce `exists` messages.
    ///
    /// La bibliothèque ne signale pas un refus en fin de réponse : une liste trop
    /// courte est donc complétée par un autre moyen plutôt que crue sur parole.
    pub async fn all_uids(&mut self, exists: u32) -> Result<Vec<u32>> {
        if exists == 0 {
            return Ok(Vec::new());
        }
        let mut uids = self.search("ALL").await?;
        if uids.len() < exists as usize {
            uids.extend(self.fetch("1:*", "(UID)").await?.iter().filter_map(|f| f.uid));
            uids.sort_unstable();
            uids.dedup();
        }
        Ok(uids)
    }

    pub async fn search(&mut self, query: &str) -> Result<Vec<u32>> {
        let mut uids: Vec<u32> = timed(120, self.session.uid_search(query)).await?.into_iter().collect();
        uids.sort_unstable();
        Ok(uids)
    }

    /// Le strict nécessaire, pour les messages que le serveur n'arrive pas à décrire.
    pub async fn minimal_headers(&mut self, folder: i64, uids: &[u32], labels: &[String]) -> Result<Vec<NewMessage>> {
        let fetched = self.fetch(&uid_set(uids), "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER])").await?;
        Ok(fetched.iter().filter_map(|f| new_message(f, folder, labels)).collect())
    }

    async fn fetch(&mut self, set: &str, query: &str) -> Result<Vec<Fetch>> {
        timed(300, async { self.session.uid_fetch(set, query).await?.try_collect().await }).await
    }

    /// En-têtes d'un lot. `safe` évite BODYSTRUCTURE quand un serveur l'écrit mal.
    ///
    /// Le résultat peut être incomplet sans erreur : l'appelant compare avec `uids`.
    pub async fn headers(&mut self, folder: i64, uids: &[u32], with_preview: bool, safe: bool, labels: &[String]) -> Result<Vec<NewMessage>> {
        let mut query = format!("(UID FLAGS INTERNALDATE RFC822.SIZE {HEADERS}");
        if !safe {
            query.push_str(" BODYSTRUCTURE");
        }
        if with_preview {
            query.push_str(" BODY.PEEK[TEXT]<0.2048>");
        }
        if self.gmail {
            query.push_str(" X-GM-MSGID X-GM-LABELS");
        }
        query.push(')');
        let fetched = self.fetch(&uid_set(uids), &query).await?;
        Ok(fetched.iter().filter_map(|f| new_message(f, folder, labels)).collect())
    }

    /// Drapeaux d'une plage, ou seulement ce qui a changé depuis `since`.
    pub async fn flags(&mut self, set: &str, since: Option<u64>, labels: &[String]) -> Result<Vec<FlagUpdate>> {
        let mut query = String::from(if self.gmail { "(UID FLAGS X-GM-LABELS)" } else { "(UID FLAGS)" });
        if let Some(m) = since {
            query.push_str(&format!(" (CHANGEDSINCE {m})"));
        }
        Ok(self.fetch(set, &query).await?.iter().filter(|f| f.uid.is_some()).map(|f| flags(f, labels)).collect())
    }

    pub async fn body(&mut self, uid: u32) -> Result<Option<Vec<u8>>> {
        let fetched = self.fetch(&uid.to_string(), "(UID BODY.PEEK[])").await?;
        Ok(fetched.iter().find_map(|f| f.body().map(<[u8]>::to_vec)))
    }

    /// Retrouve un message : par son UID s'il est encore là, sinon par son Message-ID.
    pub async fn locate(&mut self, path: &str, uid: Option<u32>, header_id: Option<&str>) -> Result<Option<u32>> {
        self.select(path).await?;
        if let Some(uid) = uid
            && self.search(&format!("UID {uid}")).await?.contains(&uid) {
                return Ok(Some(uid));
            }
        match header_id {
            Some(id) => Ok(self.search(&format!("HEADER Message-ID {}", quote(&format!("<{id}>")))).await?.pop()),
            None => Ok(None),
        }
    }

    /// Le dossier du message doit être sélectionné, comme pour toutes les opérations qui suivent.
    pub async fn move_to(&mut self, uids: &[u32], path: &str) -> Result<()> {
        let set = uid_set(uids);
        if self.can_move {
            return timed(60, self.session.uid_mv(&set, path)).await;
        }
        timed(60, self.session.uid_copy(&set, path)).await?;
        self.delete(uids).await
    }

    pub async fn store(&mut self, uid: u32, query: &str) -> Result<()> {
        timed(60, async { self.session.uid_store(uid.to_string(), query).await?.try_collect::<Vec<_>>().await }).await?;
        Ok(())
    }

    pub async fn set_flag(&mut self, uid: u32, flag: &str, on: bool) -> Result<()> {
        self.store(uid, &format!("{}FLAGS ({flag})", if on { '+' } else { '-' })).await
    }

    /// `path` : dossier-libellé Gmail de l'étiquette, s'il est connu.
    pub async fn set_label(&mut self, uid: u32, label: &str, path: Option<&str>, on: bool) -> Result<()> {
        let sign = if on { '+' } else { '-' };
        if self.gmail {
            let name = path.map_or_else(|| mutf7::encode(label), str::to_owned);
            self.store(uid, &format!("{sign}X-GM-LABELS ({})", quote(&name))).await
        } else {
            self.store(uid, &format!("{sign}FLAGS ({})", keyword(label))).await
        }
    }

    pub async fn delete(&mut self, uids: &[u32]) -> Result<()> {
        for uid in uids {
            self.set_flag(*uid, "\\Deleted", true).await?;
        }
        let set = uid_set(uids);
        if self.uidplus {
            timed(60, async { self.session.uid_expunge(&set).await?.try_collect::<Vec<_>>().await }).await?;
        } else {
            timed(60, async { self.session.expunge().await?.try_collect::<Vec<_>>().await }).await?;
        }
        Ok(())
    }

    pub async fn append(&mut self, path: &str, flags: &str, eml: &[u8]) -> Result<()> {
        timed(300, self.session.append(path, Some(flags), None, eml)).await
    }

    /// Attend une nouveauté dans le dossier sélectionné, 9 minutes au plus.
    pub async fn wait(mut self) -> Result<Self> {
        let mut handle = self.session.idle();
        timed(30, handle.init()).await?;
        let (wait, _stop) = handle.wait_with_timeout(Duration::from_secs(9 * 60));
        wait.await.map_err(Error::from)?;
        self.session = timed(30, handle.done()).await?;
        Ok(self)
    }
}

fn new_message(f: &Fetch, folder: i64, labels: &[String]) -> Option<NewMessage> {
    let uid = f.uid?;
    let raw = f.header()?;
    let mut names = Vec::new();
    match f.bodystructure() {
        Some(s) => attachment_names(s, &mut names),
        None if String::from_utf8_lossy(raw).to_ascii_lowercase().contains("multipart/mixed") => names.push(String::new()),
        None => {}
    }
    let flags = flags(f, labels);
    Some(NewMessage {
        folder_id: folder,
        uid: Some(uid),
        gmail_msgid: f.gmail_msg_id().copied(),
        headers: mime::parse_headers(raw),
        received: f.internal_date().map_or(0, |d| d.timestamp()),
        snippet: f.text().map(|t| mime::preview(raw, t)).unwrap_or_default(),
        size: f.size.unwrap_or(0) as i64,
        is_read: flags.is_read,
        is_flagged: flags.is_flagged,
        is_answered: flags.is_answered,
        is_draft: f.flags().any(|f| f == Flag::Draft),
        attachment_names: names,
        labels: flags.labels,
    })
}

fn flags(f: &Fetch, labels: &[String]) -> FlagUpdate {
    let mut out = FlagUpdate { uid: f.uid.unwrap_or(0), ..Default::default() };
    let gmail: Vec<String> = f.gmail_labels().map(|l| l.iter().map(|l| mutf7::decode(l)).collect()).unwrap_or_default();
    let mut keywords = Vec::new();
    for flag in f.flags() {
        match flag {
            Flag::Seen => out.is_read = true,
            Flag::Flagged => out.is_flagged = true,
            Flag::Answered => out.is_answered = true,
            Flag::Custom(k) => keywords.push(k.to_ascii_uppercase()),
            _ => {}
        }
    }
    // Les noms affichés remplacent « / » par « / » entouré d'espaces.
    let wanted = |l: &&String| gmail.iter().any(|g| g.replace('/', " / ") == **l) || keywords.contains(&keyword(l));
    out.labels = labels.iter().filter(wanted).cloned().collect();
    out
}

fn attachment_names(s: &BodyStructure, out: &mut Vec<String>) {
    let (common, message) = match s {
        BodyStructure::Multipart { bodies, .. } => {
            bodies.iter().for_each(|b| attachment_names(b, out));
            return;
        }
        BodyStructure::Basic { common, .. } | BodyStructure::Text { common, .. } => (common, false),
        BodyStructure::Message { common, .. } => (common, true),
    };
    let param = |params: &Option<Vec<(std::borrow::Cow<str>, std::borrow::Cow<str>)>>, key: &str| {
        params.as_ref()?.iter().find(|(k, _)| k.trim_end_matches('*').eq_ignore_ascii_case(key)).map(|(_, v)| v.to_string())
    };
    let disposition = common.disposition.as_ref();
    let name = disposition.and_then(|d| param(&d.params, "filename")).or_else(|| param(&common.ty.params, "name"));
    let attached = disposition.is_some_and(|d| d.ty.eq_ignore_ascii_case("attachment"));
    // Une image avec Content-ID et sans « attachment » fait partie du message.
    let inline_image = common.ty.ty.eq_ignore_ascii_case("image") && !attached;
    if (attached || message || name.is_some()) && !inline_image {
        out.push(name.map(|n| decode_name(&n)).unwrap_or_default());
    }
}

/// Noms encodés RFC 2047 ou RFC 2231, décodés par le même analyseur que le reste.
fn decode_name(n: &str) -> String {
    if let Some((_, encoded)) = n.split_once("''") {
        let mut bytes = Vec::new();
        let mut it = encoded.bytes();
        while let Some(b) = it.next() {
            let hex = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16));
            match b {
                b'%' => match (hex(it.next()), hex(it.next())) {
                    (Some(h), Some(l)) => bytes.push((h * 16 + l) as u8),
                    _ => bytes.push(b'_'),
                },
                b => bytes.push(b),
            }
        }
        return String::from_utf8_lossy(&bytes).into_owned();
    }
    mime::parse_headers(format!("Subject: {n}\r\n\r\n").as_bytes()).subject
}

fn role_by_name(name: &str) -> Option<FolderRole> {
    Some(match epistola_core::text::fold(name).as_str() {
        "sent" | "sent items" | "sent messages" | "envoyes" | "messages envoyes" | "elements envoyes" => FolderRole::Sent,
        "drafts" | "draft" | "brouillons" => FolderRole::Drafts,
        "trash" | "deleted items" | "deleted messages" | "corbeille" | "elements supprimes" => FolderRole::Trash,
        "junk" | "spam" | "junk e-mail" | "pourriel" | "indesirables" | "courrier indesirable" => FolderRole::Spam,
        "archive" | "archives" => FolderRole::Archive,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_ranges() {
        assert_eq!(uid_set(&[9, 3, 1, 2, 7, 8]), "1:3,7:9");
        assert_eq!(uid_set(&[5]), "5");
    }

    #[test]
    fn names_and_roles() {
        assert_eq!(keyword("A CONSERVER"), "A_CONSERVER");
        assert_eq!(decode_name("utf-8''Re%C3%A7u.pdf"), "Reçu.pdf");
        assert_eq!(decode_name("=?utf-8?Q?Re=C3=A7u.pdf?="), "Reçu.pdf");
        assert_eq!(role_by_name("Éléments envoyés"), Some(FolderRole::Sent));
        assert_eq!(quote("a\"b\r\nc"), "\"a\\\"bc\"");
    }
}
