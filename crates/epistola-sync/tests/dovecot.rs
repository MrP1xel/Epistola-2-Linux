//! Synchro de bout en bout contre un vrai Dovecot et un petit serveur SMTP local.
//!
//! `cargo test -p epistola-sync -- --ignored` (paquet dovecot-imapd requis).

use epistola_core::compose::Draft;
use epistola_core::*;
use epistola_store::*;
use epistola_sync::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

struct Dovecot {
    child: Child,
    port: u16,
    dir: tempfile::TempDir,
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

impl Dovecot {
    /// `capability` : extensions annoncées, pour éprouver les replis.
    fn start(capability: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let port = free_port();
        let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap();
        let root = user.trim() == "root";
        let (user, internal, login) = if root { ("nobody", "dovecot", "dovenull") } else { (user.trim(), user.trim(), user.trim()) };
        let base = dir.path().display();
        let capability = capability.map(|c| format!("imap_capability = {c}\n")).unwrap_or_default();
        let conf = format!(
            "base_dir = {base}/run\nlog_path = {base}/log\nprotocols = imap\nssl = no\ndisable_plaintext_auth = no\nauth_mechanisms = plain login xoauth2\nlisten = 127.0.0.1\n\
             default_internal_user = {internal}\ndefault_login_user = {login}\nfirst_valid_uid = 1\n{capability}\
             mail_location = maildir:{base}/mail/%u\n\
             service imap-login {{\n  chroot =\n  inet_listener imap {{\n    port = {port}\n  }}\n}}\nservice anvil {{\n  chroot =\n}}\n\
             passdb {{\n  driver = static\n  args = password=secret\n}}\n\
             userdb {{\n  driver = static\n  args = uid={user} gid={} home={base}/mail/%u\n}}\n\
             namespace inbox {{\n  inbox = yes\n  mailbox Corbeille {{\n    special_use = \\Trash\n    auto = create\n  }}\n  mailbox Sent {{\n    auto = create\n  }}\n}}\n",
            if root { "nogroup" } else { user }
        );
        std::fs::create_dir(dir.path().join("mail")).unwrap();
        for p in [dir.path().to_owned(), dir.path().join("mail")] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o777)).unwrap();
        }
        let file = dir.path().join("dovecot.conf");
        std::fs::write(&file, conf).unwrap();
        let child = Command::new("dovecot").args(["-F", "-c"]).arg(&file).stdout(Stdio::null()).spawn().expect("dovecot-imapd installé");
        let s = Self { child, port, dir };
        wait_for("Dovecot", || TcpStream::connect(("127.0.0.1", port)).is_ok());
        s
    }

    /// Client IMAP rudimentaire, qui joue le rôle d'un autre logiciel.
    fn other_client(&self) -> OtherClient {
        let s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut c = OtherClient { r: BufReader::new(s.try_clone().unwrap()), w: s };
        c.line();
        c.run("LOGIN moi secret");
        c
    }
}

impl Drop for Dovecot {
    fn drop(&mut self) {
        // Arrêt propre du seul serveur lancé par ce test.
        let _ = Command::new("kill").arg(self.child.id().to_string()).status();
        let _ = self.child.wait();
        if std::thread::panicking() {
            eprintln!("{}", std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default());
        }
    }
}

struct OtherClient {
    r: BufReader<TcpStream>,
    w: TcpStream,
}

impl OtherClient {
    fn line(&mut self) -> String {
        let mut l = String::new();
        self.r.read_line(&mut l).unwrap();
        l
    }
    fn run(&mut self, command: &str) -> String {
        write!(self.w, "x {command}\r\n").unwrap();
        self.finish()
    }
    fn finish(&mut self) -> String {
        let mut out = String::new();
        loop {
            let l = self.line();
            assert!(!l.is_empty(), "connexion fermée : {out}");
            if l.starts_with("x ") {
                assert!(l.starts_with("x OK"), "{l}");
                return out + &l;
            }
            out += &l;
        }
    }
    fn append(&mut self, folder: &str, mail: &str) {
        write!(self.w, "x APPEND {folder} {{{}}}\r\n", mail.len()).unwrap();
        assert!(self.line().starts_with('+'));
        write!(self.w, "{mail}\r\n").unwrap();
        self.finish();
    }
    fn subjects(&mut self, folder: &str) -> String {
        self.run(&format!("EXAMINE {folder}"));
        self.run("UID FETCH 1:* (FLAGS BODY.PEEK[HEADER.FIELDS (SUBJECT)])")
    }
}

type Mails = Arc<Mutex<Vec<(Vec<String>, String)>>>;

/// Serveur SMTP qui accepte tout et garde ce qu'il reçoit.
fn smtp_sink() -> (u16, Mails) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mails: Mails = Default::default();
    let store = mails.clone();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let store = store.clone();
            std::thread::spawn(move || {
                let mut w = s.unwrap();
                let mut r = BufReader::new(w.try_clone().unwrap());
                let mut to = Vec::new();
                w.write_all(b"220 test\r\n").unwrap();
                loop {
                    let mut l = String::new();
                    if r.read_line(&mut l).unwrap_or(0) == 0 {
                        return;
                    }
                    let verb = l.split_whitespace().next().unwrap_or("").to_uppercase();
                    let answer = match verb.as_str() {
                        "EHLO" => "250-test\r\n250 AUTH PLAIN LOGIN XOAUTH2\r\n",
                        // « user=moi » et « Bearer secret », au format XOAUTH2.
                        "AUTH" if l.contains("XOAUTH2") && !l.contains("dXNlcj1tb2kBYXV0aD1CZWFyZXIgc2VjcmV0AQE=") => "535 non\r\n",
                        "AUTH" => "235 ok\r\n",
                        "RCPT" => {
                            to.push(l.trim().to_owned());
                            "250 ok\r\n"
                        }
                        "DATA" => {
                            w.write_all(b"354 go\r\n").unwrap();
                            let mut body = String::new();
                            while !body.ends_with("\r\n.\r\n") {
                                let mut l = String::new();
                                r.read_line(&mut l).unwrap();
                                body += &l;
                            }
                            store.lock().unwrap().push((std::mem::take(&mut to), body));
                            "250 ok\r\n"
                        }
                        "QUIT" => "221 bye\r\n",
                        _ => "250 ok\r\n",
                    };
                    w.write_all(answer.as_bytes()).unwrap();
                }
            });
        }
    });
    (port, mails)
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(20), "délai dépassé : {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn mail(n: u32, subject: &str, extra: &str, body: &str) -> String {
    format!(
        "From: Claire Fontaine <claire@exemple.test>\r\nTo: moi@exemple.test\r\nSubject: {subject}\r\nMessage-ID: <{n}@exemple.test>\r\n\
         Date: Thu, 24 Dec 2026 08:{:02}:00 +0100\r\n{extra}\r\n{body}\r\n",
        n % 60
    )
}

struct Client {
    engine: Option<Engine>,
    store: Store,
    account: AccountId,
    events: mpsc::Receiver<SyncEvent>,
    dir: tempfile::TempDir,
    secrets: Secrets,
}

fn launch(store: &Store, dir: &Path, secrets: &Secrets) -> (Engine, mpsc::Receiver<SyncEvent>) {
    let (tx, events) = mpsc::channel();
    let tx = Mutex::new(tx);
    let engine = Engine::start(store.reopen().unwrap(), dir.join("cache"), secrets.clone(), move |e| {
        let _ = tx.lock().unwrap().send(e);
    })
    .unwrap();
    (engine, events)
}

impl Client {
    fn new(imap: u16, smtp: u16, password: &str) -> Self {
        Self::with(imap, smtp, password, AuthKind::Password)
    }
    fn with(imap: u16, smtp: u16, password: &str, auth_kind: AuthKind) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("e.db")).unwrap();
        let account = store
            .add_account(&NewAccount {
                address: "moi@exemple.test".into(),
                display_name: Some("Moi".into()),
                short_label: "exemple".into(),
                imap: ("127.0.0.1".into(), imap, Security::Plain),
                smtp: ("127.0.0.1".into(), smtp, Security::Plain),
                login: "moi".into(),
                auth_kind,
                is_gmail: false,
                secret_ref: None,
            })
            .unwrap();
        let secrets = Secrets::Memory(Arc::new(Mutex::new(HashMap::from([("epistola/moi@exemple.test".to_owned(), password.to_owned())]))));
        let (engine, events) = launch(&store, dir.path(), &secrets);
        Self { engine: Some(engine), store, account, events, dir, secrets }
    }
    fn engine(&self) -> &Engine {
        self.engine.as_ref().unwrap()
    }
    fn list(&self, view: View) -> Vec<MessageRow> {
        self.store.list(&ListQuery { account: None, view, category: None, search: String::new(), limit: 10_000, sort: Default::default(), only: Default::default() }).unwrap()
    }
    fn find(&self, view: View, subject: &str) -> Option<MessageRow> {
        self.list(view).into_iter().find(|r| r.subject == subject)
    }
    fn wait_state(&self, wanted: fn(&AccountState) -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            if let Ok(SyncEvent::State(_, s)) = self.events.recv_timeout(Duration::from_secs(20))
                && wanted(&s) {
                    return;
                }
        }
        panic!("état attendu jamais atteint");
    }
}

fn connected(s: &AccountState) -> bool {
    *s == AccountState::Connected
}

#[test]
#[ignore = "nécessite dovecot-imapd"]
fn full_cycle() {
    cycle(None);
}

#[test]
#[ignore = "nécessite dovecot-imapd"]
fn full_cycle_without_modern_extensions() {
    // Ni MOVE, ni CONDSTORE, ni UIDPLUS, ni IDLE.
    cycle(Some("IMAP4rev1 SASL-IR LOGIN-REFERRALS ID ENABLE LITERAL+ NAMESPACE"));
}

fn cycle(capability: Option<&str>) {
    let server = Dovecot::start(capability);
    let (smtp, sent) = smtp_sink();
    let mut other = server.other_client();
    other.append("INBOX", &mail(1, "Bonjour", "", "Premier message"));
    other.append("INBOX", &mail(2, "Archive-moi", "", "x"));
    other.append("INBOX", &mail(3, "Jette-moi", "", "x"));
    let mixed = "MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n";
    let body = "--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nVoir la pièce jointe\r\n--b\r\nContent-Type: application/pdf; name=\"facture.pdf\"\r\n\
                Content-Disposition: attachment; filename=\"facture.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nUERG\r\n--b--";
    other.append("INBOX", &mail(4, "Document", mixed, body));
    other.run("CREATE \"Fitness Club\"");
    other.append("\"Fitness Club\"", &mail(5, "Stage", "", "x"));

    let mut c = Client::new(server.port, smtp, "secret");
    c.wait_state(connected);

    // Synchro initiale : contenu, classement, étiquettes, extraits.
    assert_eq!(c.list(View::Inbox).len(), 4);
    let doc = c.find(View::Inbox, "Document").unwrap();
    assert!(doc.has_attachment);
    assert_eq!(doc.category, Some(Category::Transactions), "{:?}", doc.reason);
    assert_eq!(doc.snippet, "Voir la pièce jointe");
    assert_eq!(c.store.count(None, &View::Label("Fitness Club".into()), false).unwrap(), 1);

    // Corps et pièce jointe à la demande.
    c.engine().fetch_body(c.account, doc.id);
    wait_for("corps", || c.store.message(doc.id).unwrap().body_state == "cached");
    let detail = c.store.message(doc.id).unwrap();
    let raw = std::fs::read(detail.eml_path.unwrap()).unwrap();
    assert_eq!(mime::attachment_bytes(&raw, detail.attachments[0].part).unwrap(), b"PDF");

    // Gestes locaux, vérifiés depuis l'autre client.
    let hello = c.find(View::Inbox, "Bonjour").unwrap().id;
    let archive = c.find(View::Inbox, "Archive-moi").unwrap().id;
    let trash = c.find(View::Inbox, "Jette-moi").unwrap().id;
    c.store.apply(&[hello], &Action::SetRead(true)).unwrap();
    c.store.apply(&[hello], &Action::SetFlagged(true)).unwrap();
    let undo = c.store.apply(&[archive], &Action::Move(Target::Archive)).unwrap();
    c.store.apply(&[trash], &Action::Move(Target::Trash)).unwrap();
    c.store.apply(&[hello], &Action::Label { name: "A CONSERVER".into(), add: true }).unwrap();
    c.engine().push();
    wait_for("archivage côté serveur", || other.run("LIST \"\" *").contains("Archive") && other.subjects("Archive").contains("Archive-moi"));
    wait_for("corbeille côté serveur", || other.subjects("Corbeille").contains("Jette-moi"));
    wait_for("drapeaux côté serveur", || {
        let s = other.subjects("INBOX");
        s.contains("\\Seen") && s.contains("\\Flagged") && s.contains("A_CONSERVER") && !s.contains("Archive-moi") && !s.contains("Jette-moi")
    });

    // Annulation après coup : l'action inverse part au serveur.
    c.store.undo(&undo).unwrap();
    c.engine().push();
    wait_for("retour en réception", || other.subjects("INBOX").contains("Archive-moi"));
    c.engine().sync_now();
    c.wait_state(connected);
    assert_eq!(c.list(View::Inbox).len(), 3, "ni doublon ni perte");
    assert_eq!(c.list(View::Trash).len(), 1);
    assert_eq!(c.store.message(hello).unwrap().labels, ["A CONSERVER"]);

    // Changements faits ailleurs.
    other.run("SELECT INBOX");
    other.run("UID STORE 1 -FLAGS (\\Seen)");
    other.append("INBOX", &mail(9, "Tout neuf", "In-Reply-To: <1@exemple.test>\r\n", "y"));
    if capability.is_some() {
        c.engine().sync_now();
    }
    wait_for("nouveau message", || c.find(View::Inbox, "Tout neuf").is_some());
    wait_for("drapeau retiré ailleurs", || !c.store.message(hello).unwrap().row.is_read);
    assert_eq!(c.find(View::Inbox, "Tout neuf").unwrap().thread_count, 2);

    // Brouillon remplacé, puis envoi avec seulement un destinataire caché.
    let outbox = c.dir.path().join("outbox");
    let mut d = Draft { subject: "Brouillon un".into(), body: "début".into(), ..Default::default() };
    let id = save_draft(&mut c.store, &outbox, c.account, &d, None).unwrap();
    c.engine().push();
    wait_for("brouillon envoyé au serveur", || other.run("LIST \"\" *").contains("Drafts") && other.subjects("Drafts").contains("Brouillon un"));
    d.subject = "Brouillon deux".into();
    save_draft(&mut c.store, &outbox, c.account, &d, Some(id.clone())).unwrap();
    c.engine().push();
    wait_for("brouillon remplacé", || {
        let s = other.subjects("Drafts");
        s.contains("Brouillon deux") && !s.contains("Brouillon un")
    });
    let row = c.list(View::Drafts);
    assert_eq!(row.len(), 1);
    assert_eq!(read_draft(&c.store, row[0].id, c.dir.path()).unwrap().0.subject, "Brouillon deux");

    d.bcc = vec![Address::new(None, "cache@exemple.test")];
    d.in_reply_to = Some("1@exemple.test".into());
    d.references = vec!["1@exemple.test".into()];
    queue_send(&mut c.store, &outbox, c.account, &d, Some(id), 0).unwrap();
    c.engine().push();
    wait_for("remise au serveur SMTP", || {
        assert_eq!(c.store.failed_actions().unwrap(), []);
        !sent.lock().unwrap().is_empty()
    });
    wait_for("copie dans Envoyés", || other.subjects("Sent").contains("Brouillon deux"));
    wait_for("brouillon supprimé", || !other.subjects("Drafts").contains("Brouillon"));
    let mails = sent.lock().unwrap().clone();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].0, ["RCPT TO:<cache@exemple.test>"]);
    assert!(!mails[0].1.contains("cache@"));
    wait_for("réponse marquée", || c.store.message(hello).unwrap().row.is_answered);

    // Hors ligne : les gestes attendent et sont rejoués une seule fois.
    drop(c.engine.take());
    let doc = c.find(View::Inbox, "Document").unwrap().id;
    c.store.apply(&[doc], &Action::Move(Target::Folder(c.store.folder_by_role(c.account, FolderRole::Archive).unwrap().unwrap().id))).unwrap();
    let (engine, events) = launch(&c.store, c.dir.path(), &c.secrets);
    (c.engine, c.events) = (Some(engine), events);
    c.wait_state(connected);
    assert_eq!(other.subjects("Archive").matches("Document").count(), 1);
    assert!(c.find(View::Inbox, "Document").is_none());
    assert!(c.store.failed_actions().unwrap().is_empty());
}

#[test]
#[ignore = "nécessite dovecot-imapd"]
fn wrong_password_stops_without_looping() {
    let server = Dovecot::start(None);
    let c = Client::new(server.port, 1, "faux");
    c.wait_state(|s| matches!(s, AccountState::AuthError(_)));
    std::thread::sleep(Duration::from_secs(3));
    assert!(c.events.try_iter().next().is_none(), "aucun nouvel essai automatique");
}

#[test]
#[ignore = "nécessite dovecot-imapd"]
fn many_messages_and_renumbered_folder() {
    let server = Dovecot::start(None);
    let mut other = server.other_client();
    for n in 0..450 {
        other.append("INBOX", &mail(n, &format!("Message {n}"), "", "corps"));
    }
    let c = Client::new(server.port, 1, "secret");
    c.wait_state(connected);
    assert_eq!(c.list(View::Inbox).len(), 450);
    let (a, inbox) = (c.account, c.store.folder_by_role(c.account, FolderRole::Inbox).unwrap().unwrap());
    // Simule un UIDVALIDITY différent de celui du serveur.
    c.store.set_folder_sync(inbox.id, inbox.uidvalidity.unwrap() + 1, None, None).unwrap();
    c.engine().sync_now();
    c.wait_state(connected);
    assert_eq!(c.list(View::Inbox).len(), 450);
    assert_eq!(c.store.folder_by_role(a, FolderRole::Inbox).unwrap().unwrap().uidvalidity, inbox.uidvalidity);
}

/// Relaie vers `server` en rendant illisible toute réponse sur l'UID `poison`.
fn poisoned_proxy(server: u16, poison: u32) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let (Ok(client), Ok(server)) = (client, TcpStream::connect(("127.0.0.1", server))) else { return };
            let (mut from, mut to) = (client.try_clone().unwrap(), server.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(std::net::Shutdown::Both);
            });
            std::thread::spawn(move || {
                let (mut r, mut w) = (BufReader::new(server), client);
                let mut line = Vec::new();
                while r.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
                    let bad = String::from_utf8_lossy(&line).contains(&format!("FETCH (UID {poison} "));
                    if w.write_all(if bad { b"* 1 FETCH (@@@ illisible\r\n" } else { &line }).is_err() {
                        return;
                    }
                    line.clear();
                }
                let _ = w.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    port
}

#[test]
#[ignore = "nécessite dovecot-imapd"]
fn one_unreadable_message_does_not_hide_the_others() {
    let server = Dovecot::start(None);
    let mut other = server.other_client();
    for n in 1..=300 {
        other.append("INBOX", &mail(n, &format!("Message {n}"), "", "corps"));
    }
    other.run("CREATE Projets");
    other.append("Projets", &mail(900, "Plus loin", "", "corps"));
    let c = Client::new(poisoned_proxy(server.port, 40), 1, "secret");
    c.wait_state(connected);
    assert_eq!(c.list(View::Inbox).len(), 299);
    assert!(c.find(View::Inbox, "Message 1").is_some(), "les plus anciens aussi");
    assert!(c.find(View::All, "Plus loin").is_some(), "et les dossiers suivants");
    let inbox = c.store.folder_by_role(c.account, FolderRole::Inbox).unwrap().unwrap();
    assert_eq!((inbox.total_count, inbox.server_count), (299, Some(300)));
}

/// Serveur minimal qui, comme certains Exchange, coupe court sur un message qu'il
/// ne sait pas convertir : les suivants manquent, et seule la ligne finale dit NO.
fn abrupt_server(total: u32, hard: u32, hopeless: u32) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            std::thread::spawn(move || {
                let mut w = s.unwrap();
                let mut r = BufReader::new(w.try_clone().unwrap());
                w.write_all(b"* OK pret\r\n").unwrap();
                loop {
                    let mut l = String::new();
                    if r.read_line(&mut l).unwrap_or(0) == 0 {
                        return;
                    }
                    let (tag, command) = l.trim_end().split_once(' ').unwrap();
                    let mut out = String::new();
                    let mut end = "OK fait";
                    if command.starts_with("CAPABILITY") {
                        out += "* CAPABILITY IMAP4rev1\r\n";
                    } else if command.starts_with("LIST") {
                        out += "* LIST () \"/\" INBOX\r\n";
                    } else if command.starts_with("SELECT") {
                        out += &format!("* {total} EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n* OK [UIDNEXT {}] ok\r\n", total + 1);
                    } else if command.starts_with("UID SEARCH") {
                        // Liste tronquée.
                        out += &format!("* SEARCH {}\r\n", (total / 2..=total).map(|u| u.to_string()).collect::<Vec<_>>().join(" "));
                        end = "NO trop long";
                    } else if let Some(rest) = command.strip_prefix("UID FETCH ") {
                        let (set, query) = rest.split_once(' ').unwrap();
                        let wanted = |u: u32| {
                            set.split(',').any(|p| {
                                let (a, b) = p.split_once(':').unwrap_or((p, p));
                                (a.parse().unwrap()..=b.parse().unwrap_or(u32::MAX)).contains(&u)
                            })
                        };
                        for u in (1..=total).filter(|u| wanted(*u)) {
                            if query == "(UID)" {
                                out += &format!("* {u} FETCH (UID {u})\r\n");
                                continue;
                            }
                            if u == hopeless || (u == hard && query.contains("BODYSTRUCTURE")) {
                                end = "NO conversion impossible";
                                break;
                            }
                            let head = mail(u, &format!("Message {u}"), "", "");
                            out += &format!("* {u} FETCH (UID {u} FLAGS (\\Seen) BODY[HEADER] {{{}}}\r\n{head})\r\n", head.len());
                        }
                    }
                    w.write_all(format!("{out}{tag} {end}\r\n").as_bytes()).unwrap();
                }
            });
        }
    });
    port
}

#[test]
fn messages_silently_left_out_are_asked_again() {
    let c = Client::new(abrupt_server(700, 350, 120), 1, "secret");
    c.wait_state(connected);
    let missing: Vec<u32> = (1..=700).filter(|n| c.find(View::Inbox, &format!("Message {n}")).is_none()).collect();
    assert_eq!(missing, [120], "seul le message que le serveur ne sait pas donner manque");
}

#[test]
#[ignore = "demande dovecot-imapd"]
fn an_expired_token_is_replaced_without_restarting() {
    let d = Dovecot::start(None);
    d.other_client().append("INBOX", &mail(1, "Bonjour", "", "Salut"));
    let (smtp, sent) = smtp_sink();
    let mut c = Client::with(d.port, smtp, "expiré", AuthKind::OAuth2);
    c.wait_state(|s| matches!(s, AccountState::AuthError(_)));

    let Secrets::Memory(m) = &c.secrets else { unreachable!() };
    m.lock().unwrap().insert("epistola/moi@exemple.test".into(), "secret".into());
    check_account_blocking(&c.store.account(c.account).unwrap(), &c.secrets).unwrap();
    c.engine().sync_now();
    c.wait_state(connected);
    assert!(c.find(View::Inbox, "Bonjour").is_some());

    let draft = Draft { to: vec![Address::new(None, "claire@exemple.test")], subject: "Par jeton".into(), body: "Oui".into(), ..Default::default() };
    let outbox = c.dir.path().join("outbox");
    queue_send(&mut c.store, &outbox, c.account, &draft, None, 0).unwrap();
    c.engine().push();
    wait_for("envoi par jeton", || !sent.lock().unwrap().is_empty());
}

#[test]
fn unencrypted_remote_servers_are_refused() {
    let mut s = Store::open_in_memory().unwrap();
    let id = s
        .add_account(&NewAccount {
            address: "a@b.test".into(),
            display_name: None,
            short_label: "b".into(),
            imap: ("mail.exemple.test".into(), 143, Security::Plain),
            smtp: ("mail.exemple.test".into(), 25, Security::Plain),
            login: "a".into(),
            auth_kind: AuthKind::Password,
            is_gmail: false,
            secret_ref: None,
        })
        .unwrap();
    let secrets = Secrets::Memory(Arc::new(Mutex::new(HashMap::from([("epistola/a@b.test".to_owned(), "x".to_owned())]))));
    assert!(matches!(check_account_blocking(&s.account(id).unwrap(), &secrets), Err(epistola_sync::Error::Refused(_))));
}


#[test]
#[ignore = "nécessite dovecot-imapd"]
fn folders_are_managed_and_doubles_merged() {
    let server = Dovecot::start(None);
    let mut other = server.other_client();
    other.run("CREATE Trash");
    other.append("Trash", &mail(1, "Jeté ailleurs", "", "corps"));
    other.run("CREATE \"Vieux projets\"");
    other.append("\"Vieux projets\"", &mail(2, "À garder", "", "corps"));
    let mut c = Client::new(server.port, 1, "secret");
    c.wait_state(connected);
    assert!(c.find(View::Trash, "Jeté ailleurs").is_some(), "« Trash » s'affiche avec la Corbeille");
    assert_eq!(c.store.label_names(None).unwrap(), ["Vieux projets"]);

    let a = c.account;
    c.store.save_search("x", Some("from:a")).unwrap();
    c.store.set_favourites(None, &["label:Vieux projets".into()]).unwrap();
    let folder = c.store.label_folder(a, "Vieux projets").unwrap().unwrap();
    c.store.enqueue(a, None, &PendingKind::RenameFolder { folder: folder.id, name: "Été".into() }).unwrap();
    c.store.enqueue(a, None, &PendingKind::CreateFolder { name: "Été / Plage".into() }).unwrap();
    c.engine().push();
    let store = c.store.reopen().unwrap();
    wait_for("dossiers renommé et créé", || store.label_names(None).unwrap() == ["Été", "Été / Plage"]);
    assert!(c.find(View::Label("Été".into()), "À garder").is_some());
    assert_eq!(c.store.favourites(None).unwrap().unwrap(), ["label:Été"]);
    let list = other.run("LIST \"\" *");
    assert!(list.contains("&AMk-t&AOk-") && !list.contains("Vieux"), "{list}");

    // Supprimer un dossier ne détruit pas son courrier.
    let plage = c.store.label_folder(a, "Été / Plage").unwrap().unwrap();
    c.store.enqueue(a, None, &PendingKind::DeleteFolder { folder: plage.id }).unwrap();
    c.store.enqueue(a, None, &PendingKind::DeleteFolder { folder: folder.id }).unwrap();
    c.engine().push();
    wait_for("dossiers supprimés", || store.label_names(None).unwrap().is_empty());
    assert!(other.subjects("Corbeille").contains("=?") || other.subjects("Corbeille").contains("garder"));
    let view = || store.list(&ListQuery { account: None, view: View::Trash, category: None, search: String::new(), limit: 10, sort: Default::default(), only: Default::default() }).unwrap();
    wait_for("message à la corbeille", || view().iter().any(|r| r.subject == "À garder"));
    assert!(c.store.failed_actions().unwrap().is_empty());
}

#[test]
fn scheduled_message_can_be_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("e.db")).unwrap();
    let host = || ("127.0.0.1".to_owned(), 1, Security::Plain);
    let a = store
        .add_account(&NewAccount { address: "moi@x.test".into(), display_name: None, short_label: "x".into(), imap: host(), smtp: host(), login: "moi".into(), auth_kind: AuthKind::Password, is_gmail: false, secret_ref: None })
        .unwrap();
    let to = |s: &str| vec![Address::new(None, s)];
    let d = Draft { to: to("a@x.test"), bcc: to("secret@x.test"), subject: "Plus tard".into(), body: "Bonjour".into(), ..Default::default() };
    queue_send(&mut store, dir.path(), a, &d, None, 5).unwrap();
    assert!(store.scheduled().unwrap().is_empty(), "le délai d'annulation n'est pas une programmation");
    queue_send(&mut store, dir.path(), a, &d, None, 3600).unwrap();
    let s = store.scheduled().unwrap().remove(0);
    assert!(store.next_pending(a).unwrap().is_none());
    let back = reopen_scheduled(&mut store, &s, dir.path()).unwrap().unwrap();
    assert_eq!((back.subject.as_str(), back.body.trim(), &back.to, &back.bcc), ("Plus tard", "Bonjour", &d.to, &d.bcc));
    assert!(store.scheduled().unwrap().is_empty());
    queue_send(&mut store, dir.path(), a, &d, None, 3600).unwrap();
    store.send_now(store.scheduled().unwrap()[0].id).unwrap();
    assert!(matches!(store.next_pending(a).unwrap().unwrap().kind, PendingKind::Send { .. }));
}
