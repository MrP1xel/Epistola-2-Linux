//! Analyse par un vrai `clamd`, lancé avec une seule signature : le fichier de test EICAR.

use epistola_core::*;
use epistola_store::*;
use epistola_sync::{Antivirus, Scanner, SyncEvent, antivirus, scan_files, scan_message};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Écrit en deux morceaux pour qu'un antivirus ne bloque pas ce fichier source.
fn eicar() -> String {
    ["X5O!P%@AP[4\\PZX54(P^)7CC)7}$EICAR", "-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*"].concat()
}

fn start(dir: &Path) -> Daemon {
    let db = dir.join("db");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join("test.hsb"), format!("{}:{}:Test.Eicar:73\n", danger::sha256(eicar().as_bytes()), eicar().len())).unwrap();
    let conf = dir.join("clamd.conf");
    let socket = dir.join("clamd.sock");
    std::fs::write(&conf, format!("LocalSocket {}\nForeground yes\nDatabaseDirectory {}\nStreamMaxLength 1M\nEnableVersionCommand no\nEnableReloadCommand no\nEnableStatsCommand no\nEnableShutdownCommand no\n", socket.display(), db.display())).unwrap();
    let child = Command::new("/usr/sbin/clamd").arg("-c").arg(&conf).stdout(std::process::Stdio::null()).spawn().unwrap();
    let started = Instant::now();
    while std::os::unix::net::UnixStream::connect(&socket).is_err() {
        assert!(started.elapsed() < Duration::from_secs(30), "clamd ne démarre pas");
        std::thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: seul test de ce binaire, et aucun autre fil n'est encore lancé.
    unsafe { std::env::set_var("EPISTOLA_CLAMD", &socket) };
    Daemon(child)
}

#[test]
#[ignore = "demande clamav-daemon"]
fn files_are_scanned_once_and_threats_reported() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());
    let mut store = Store::open(&dir.path().join("base.db")).unwrap();
    let account = store
        .add_account(&NewAccount {
            address: "a@b.test".into(),
            display_name: None,
            short_label: "a".into(),
            imap: ("localhost".into(), 1, Security::Plain),
            smtp: ("localhost".into(), 1, Security::Plain),
            login: "a".into(),
            auth_kind: AuthKind::Password,
            is_gmail: false,
            secret_ref: None,
        })
        .unwrap();
    let inbox = store.upsert_folder(account, "INBOX", "Réception", Some(FolderRole::Inbox)).unwrap();
    let mut add = |uid: u32, name: &str, content: &str| {
        let raw = format!(
            "From: x@y.test\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nvoir\r\n--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{name}\"\r\n\r\n{content}\r\n--b--\r\n"
        );
        let file = dir.path().join(format!("{uid}.eml"));
        std::fs::write(&file, &raw).unwrap();
        let p = mime::parse(raw.as_bytes()).unwrap();
        let id = store.ingest(account, inbox, &[NewMessage { uid: Some(uid), folder_id: inbox, received: now(), ..Default::default() }]).unwrap()[0];
        store.save_body(id, &BodyUpdate { text: p.text, eml_path: Some(file.to_string_lossy().into()), attachments: p.attachments, ..Default::default() }).unwrap();
        id
    };
    let clean = add(1, "notes.txt", "bonjour");
    let bad = add(2, "facture.pdf.exe", &eicar());
    let big = add(3, "gros.txt", &"0123456789\r\n".repeat(200_000));
    let lost = add(4, "perdu.txt", "x");
    std::fs::remove_file(dir.path().join("4.eml")).unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let scanner = Scanner::start(store.reopen().unwrap(), move |e| drop(tx.send(e))).unwrap();
    let mut events = Vec::new();
    while events.iter().filter(|e| matches!(e, SyncEvent::Scanned(_))).count() < 4 {
        events.push(rx.recv_timeout(Duration::from_secs(20)).expect("analyse terminée"));
    }
    while let Ok(e) = rx.recv_timeout(Duration::from_millis(300)) {
        events.push(e);
    }
    assert!(matches!(events[..2], [SyncEvent::Antivirus(Antivirus::Starting), SyncEvent::Antivirus(Antivirus::Ready(_))]), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, SyncEvent::Threat(id, name) if *id == bad && name.starts_with("Test.Eicar"))), "{events:?}");

    let verdict = |id| store.safety(id).unwrap()[0].clone();
    assert_eq!(verdict(clean).scan.unwrap().verdict, Verdict::Clean);
    assert!(verdict(clean).warnings.is_empty());
    assert!(verdict(bad).threat().is_some());
    assert!(verdict(bad).warnings[0].starts_with("Double extension"));
    assert!(matches!(verdict(big).scan.unwrap().verdict, Verdict::Skipped(_)));
    assert_eq!(verdict(lost).scan, None);
    assert_eq!(store.count(None, &View::Threats, false).unwrap(), 1);
    // Rien ne reste en attente, même pour un fichier disparu.
    assert!(store.scan_queue(1, 0, 10).unwrap().is_empty());
    // De nouvelles définitions remettent les fichiers récents dans la file, pas les anciens.
    assert_eq!(store.scan_queue(2, 0, 10).unwrap().len(), 3);
    assert!(store.scan_queue(2, now() + 60, 10).unwrap().is_empty());

    let out = dir.path().join("envoi.bin");
    std::fs::write(&out, eicar()).unwrap();
    assert_eq!(scan_files(&store, &[out]).unwrap()[0].0, "envoi.bin");

    // Démon arrêté : aucun verdict inventé, et les signes de danger restent lus.
    drop(scanner);
    drop(daemon);
    assert!(matches!(antivirus(&store), Antivirus::Stopped | Antivirus::NoDefinitions));
    scan_message(&store, clean).unwrap();
    store.set_setting("antivirus", "off").unwrap();
    assert_eq!(antivirus(&store), Antivirus::Off);
}
