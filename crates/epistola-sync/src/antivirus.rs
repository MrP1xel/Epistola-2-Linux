//! Analyse des pièces jointes par ClamAV, sur cette machine seulement.

use crate::{Error, Result, SyncEvent};
use epistola_core::{MessageId, danger, mime};
use epistola_store::{Store, Verdict, now};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// Emplacements habituels du démon selon les distributions.
const SOCKETS: [&str; 5] = ["/run/clamav/clamd.ctl", "/run/clamd.scan/clamd.sock", "/run/clamav/clamd.sock", "/run/clamav/clamd.socket", "/tmp/clamd.socket"];
const PROGRAMS: [&str; 4] = ["/usr/sbin/clamd", "/usr/bin/clamd", "/usr/local/sbin/clamd", "/sbin/clamd"];
const DEFINITIONS: &str = "/var/lib/clamav";
const SERVICE: &str = "clamav-daemon.service";
/// Au réveil, le démon met jusqu'à une minute à charger ses définitions.
const PATIENCE: Duration = Duration::from_secs(120);
/// Délai de relecture des bases par le démon (`SelfCheck`), avec une marge.
const RELOAD: Duration = Duration::from_secs(65 * 60);
const DEFAULT_MAX_MB: usize = 25;
/// Un fichier déjà analysé l'est de nouveau pendant ce délai, quand les définitions changent.
const RECHECK: i64 = 30 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Definitions {
    pub version: i64,
    /// Date de publication, si le démon la donne.
    pub date: Option<i64>,
}

impl Definitions {
    pub fn is_old(&self) -> bool {
        self.date.is_some_and(|d| now() - d > 7 * 86_400)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Antivirus {
    /// Pas encore interrogé.
    #[default]
    Unknown,
    Off,
    Missing,
    /// Installé, mais ses définitions ne sont pas encore téléchargées.
    NoDefinitions,
    /// Installé, avec ses définitions, mais son service ne tourne pas.
    Stopped,
    /// Son service tourne, mais ne répond pas comme prévu.
    Unresponsive,
    /// Le service a répondu à l'appel et charge ses définitions.
    Starting,
    Ready(Definitions),
}

/// Démon `clamd`, joint par sa socket locale.
struct Clamd {
    socket: PathBuf,
}

impl Clamd {
    fn ask(&self, command: &[u8], data: Option<&[u8]>) -> std::io::Result<String> {
        let mut s = UnixStream::connect(&self.socket)?;
        s.set_read_timeout(Some(PATIENCE))?;
        s.set_write_timeout(Some(PATIENCE))?;
        s.write_all(command)?;
        if let Some(data) = data {
            let sent = data
                .chunks(1 << 18)
                .try_for_each(|c| s.write_all(&(c.len() as u32).to_be_bytes()).and_then(|()| s.write_all(c)))
                .and_then(|()| s.write_all(&[0; 4]));
            // Fichier trop gros : le démon répond puis raccroche avant la fin.
            if let Err(e) = sent
                && e.kind() != std::io::ErrorKind::BrokenPipe && e.kind() != std::io::ErrorKind::ConnectionReset {
                    return Err(e);
                }
        }
        let mut answer = Vec::new();
        s.take(4096).read_to_end(&mut answer)?;
        Ok(String::from_utf8_lossy(&answer).trim_matches(['\0', '\n', ' ']).to_owned())
    }

    fn definitions(&self) -> std::io::Result<Definitions> {
        let answer = self.ask(b"zPING\0", None)?;
        if answer != "PONG" {
            return Err(std::io::Error::other(answer));
        }
        // Debian et Ubuntu refusent VERSION depuis ClamAV 1.5 (« COMMAND UNAVAILABLE ») :
        // le démon marche pourtant, et ses bases portent la même information.
        let told = self.ask(b"zVERSION\0", None).ok().and_then(|a| parse_version(&a)).filter(|d| d.date.is_some());
        Ok(told.or_else(|| read_definitions(Path::new(DEFINITIONS))).unwrap_or(Definitions { version: 1, date: None }))
    }

    fn scan(&self, data: &[u8]) -> std::io::Result<Verdict> {
        parse_verdict(&self.ask(b"zINSTREAM\0", Some(data))?).map_err(std::io::Error::other)
    }
}

/// « ClamAV 1.5.5/27500/Thu Dec 24 08:26:11 2026 ». Sans définitions, la suite manque.
fn parse_version(answer: &str) -> Option<Definitions> {
    let mut parts = answer.strip_prefix("ClamAV ")?.splitn(3, '/').skip(1);
    let version = parts.next().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0).max(1);
    let date = parts.next().and_then(|d| chrono::NaiveDateTime::parse_from_str(d.trim(), "%a %b %e %H:%M:%S %Y").ok()).map(|d| d.and_utc().timestamp());
    Some(Definitions { version, date })
}

/// Version et date lues dans l'en-tête de la base quotidienne.
fn read_definitions(dir: &Path) -> Option<Definitions> {
    let mut found = ["daily.cld", "daily.cvd"].iter().filter_map(|n| read_header(&dir.join(n))).max_by_key(|(d, _)| d.version)?;
    // Le démon ne relit ses bases que toutes les heures : d'ici là, ses verdicts valent
    // ceux de la version précédente et seront refaits ensuite.
    if found.1.elapsed().is_ok_and(|e| e < RELOAD) {
        found.0.version -= 1;
    }
    Some(found.0)
}

fn read_header(path: &Path) -> Option<(Definitions, std::time::SystemTime)> {
    let file = std::fs::File::open(path).ok()?;
    let changed = file.metadata().ok()?.modified().ok()?;
    let mut head = Vec::new();
    file.take(512).read_to_end(&mut head).ok()?;
    Some((parse_header(&String::from_utf8_lossy(&head))?, changed))
}

/// « ClamAV-VDB:24 Dec 2026 08-26 +0000:27500:… »
fn parse_header(head: &str) -> Option<Definitions> {
    let mut parts = head.strip_prefix("ClamAV-VDB:")?.split(':');
    let date = chrono::DateTime::parse_from_str(parts.next()?.trim(), "%d %b %Y %H-%M %z").ok().map(|d| d.timestamp());
    Some(Definitions { version: parts.next()?.parse().ok()?, date })
}

fn parse_verdict(answer: &str) -> std::result::Result<Verdict, String> {
    let text = answer.strip_prefix("stream: ").unwrap_or(answer);
    if text == "OK" {
        Ok(Verdict::Clean)
    } else if let Some(name) = text.strip_suffix(" FOUND") {
        Ok(Verdict::Infected(name.to_owned()))
    } else if text.contains("size limit exceeded") {
        Ok(Verdict::Skipped("fichier trop gros pour l'antivirus".into()))
    } else if !text.is_empty() && text.ends_with("ERROR") {
        Ok(Verdict::Skipped("fichier illisible pour l'antivirus".into()))
    } else {
        Err(format!("réponse inattendue de ClamAV : {text}"))
    }
}

/// Le service de Debian et d'Ubuntu ne démarre pas sans ces deux bases.
fn has_definitions(dir: &Path) -> bool {
    // Un dossier illisible ne prouve pas qu'elles manquent.
    !dir.is_dir() || ["main", "daily"].iter().all(|n| ["cvd", "cld", "inc"].iter().any(|e| dir.join(format!("{n}.{e}")).exists()))
}

/// Vrai si Epistola sait démarrer le service lui-même.
pub fn can_start_antivirus() -> bool {
    ["/usr/lib/systemd/system", "/lib/systemd/system", "/etc/systemd/system"].iter().any(|d| Path::new(d).join(SERVICE).exists())
}

/// Démarre le service de ClamAV. Le bureau demande lui-même le mot de passe d'administration.
pub fn start_antivirus() -> std::result::Result<(), String> {
    let out = std::process::Command::new("systemctl").args(["start", SERVICE]).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

fn find() -> std::result::Result<Clamd, Antivirus> {
    let custom = std::env::var_os("EPISTOLA_CLAMD").map(PathBuf::from);
    let socket = custom.into_iter().chain(SOCKETS.iter().map(PathBuf::from)).find(|p| p.exists());
    match socket {
        Some(socket) => Ok(Clamd { socket }),
        None if PROGRAMS.iter().any(|p| Path::new(p).exists()) => Err(if has_definitions(Path::new(DEFINITIONS)) { Antivirus::Stopped } else { Antivirus::NoDefinitions }),
        None => Err(Antivirus::Missing),
    }
}

struct Session {
    clamd: Clamd,
    definitions: Definitions,
    max: usize,
}

fn session(store: &Store, starting: impl FnOnce()) -> std::result::Result<Session, Antivirus> {
    if store.setting("antivirus").ok().flatten().as_deref() == Some("off") {
        return Err(Antivirus::Off);
    }
    let clamd = find()?;
    starting();
    let definitions = clamd.definitions().map_err(|e| {
        tracing::warn!("ClamAV ne répond pas : {e}");
        match e.kind() {
            // Socket laissée par un service qui ne tourne plus.
            std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound => Antivirus::Stopped,
            _ => Antivirus::Unresponsive,
        }
    })?;
    let max = store.setting("scan_max").ok().flatten().and_then(|m| m.parse().ok()).unwrap_or(DEFAULT_MAX_MB) << 20;
    Ok(Session { clamd, definitions, max })
}

/// État du démon. Peut attendre qu'il ait fini de démarrer.
pub fn antivirus(store: &Store) -> Antivirus {
    session(store, || ()).map_or_else(|a| a, |s| Antivirus::Ready(s.definitions))
}

impl Session {
    /// Verdict d'un contenu, repris de la base s'il date de ces définitions.
    fn verdict(&self, store: &Store, sha256: &str, data: &[u8]) -> Result<Verdict> {
        if let Some(s) = store.scan(sha256)?
            && s.signatures >= self.definitions.version {
                return Ok(s.verdict);
            }
        let verdict = if data.len() > self.max {
            Verdict::Skipped(format!("fichier de plus de {} Mo", self.max >> 20))
        } else {
            self.clamd.scan(data)?
        };
        store.set_scan(sha256, &verdict, self.definitions.version)?;
        Ok(verdict)
    }
}

/// Examine toutes les pièces jointes d'un message. Rend le nom du virus nouvellement trouvé.
fn examine(store: &Store, session: Option<&Session>, id: MessageId) -> Result<Option<String>> {
    let known = store.safety(id)?;
    let raw = store.message(id)?.eml_path.and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let files = mime::parse(&raw).map(|p| p.attachments).unwrap_or_default();
    let mut found = None;
    for k in &known {
        let file = files.iter().find(|f| f.part == k.part);
        let Some((file, data)) = file.and_then(|f| Some((f, mime::attachment_bytes(&raw, f.part)?))) else {
            store.set_fingerprint(id, k.part, "", &[])?;
            continue;
        };
        let sha256 = danger::sha256(&data);
        store.set_fingerprint(id, k.part, &sha256, &danger::inspect(&file.filename, &data))?;
        if let Some(s) = session
            && let Verdict::Infected(name) = s.verdict(store, &sha256, &data)?
            && k.threat().is_none() {
                found = Some(name);
            }
    }
    Ok(found)
}

/// Analyse un message tout de suite, avant l'ouverture d'un de ses fichiers.
pub fn scan_message(store: &Store, id: MessageId) -> Result<()> {
    examine(store, session(store, || ()).ok().as_ref(), id).map(|_| ())
}

/// Fichiers infectés parmi ceux qu'on s'apprête à envoyer, avec le nom du virus.
pub fn scan_files(store: &Store, files: &[PathBuf]) -> Result<Vec<(String, String)>> {
    let Ok(session) = session(store, || ()) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for path in files {
        let data = std::fs::read(path)?;
        if let Verdict::Infected(virus) = session.verdict(store, &danger::sha256(&data), &data)? {
            out.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), virus));
        }
    }
    Ok(out)
}

/// Analyse en tâche de fond, un fichier à la fois.
pub struct Scanner {
    tx: Option<Sender<()>>,
}

impl Scanner {
    pub fn start(store: Store, emit: impl Fn(SyncEvent) + Send + 'static) -> Result<Self> {
        let (tx, rx) = channel();
        std::thread::Builder::new().name("epistola-antivirus".into()).spawn(move || work(&store, &emit, &rx))?;
        Ok(Self { tx: Some(tx) })
    }

    /// De nouveaux fichiers sont arrivés, ou un réglage a changé.
    pub fn wake(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(());
        }
    }
}

impl Drop for Scanner {
    /// Le fil s'arrête après le fichier en cours, sans faire attendre la fermeture.
    fn drop(&mut self) {
        self.tx = None;
    }
}

fn work(store: &Store, emit: &impl Fn(SyncEvent), rx: &Receiver<()>) {
    let mut ready = false;
    loop {
        let done = pass(store, emit, rx, &mut ready);
        if let Err(e) = done {
            tracing::warn!("analyse interrompue : {e}");
            if matches!(e, Error::Io(_)) {
                ready = false;
                emit(SyncEvent::Antivirus(Antivirus::Unresponsive));
            }
        }
        // Actif, ses définitions changent peu ; sinon il peut démarrer d'un instant à l'autre.
        match rx.recv_timeout(Duration::from_secs(if ready { 15 * 60 } else { 20 })) {
            Ok(()) => while rx.try_recv().is_ok() {},
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn pass(store: &Store, emit: &impl Fn(SyncEvent), rx: &Receiver<()>, ready: &mut bool) -> Result<()> {
    let was_ready = *ready;
    let session = session(store, || {
        if !was_ready {
            emit(SyncEvent::Antivirus(Antivirus::Starting));
        }
    });
    *ready = session.is_ok();
    emit(SyncEvent::Antivirus(session.as_ref().map_or_else(|a| *a, |s| Antivirus::Ready(s.definitions))));
    let session = session.ok();
    let signatures = session.as_ref().map_or(0, |s| s.definitions.version);
    let mut last = None;
    loop {
        let queue = store.scan_queue(signatures, now() - RECHECK, 20)?;
        // Un message qui revient en tête n'avance pas : mieux vaut attendre le prochain passage.
        if queue.is_empty() || queue.first() == last.as_ref() {
            return Ok(());
        }
        last = queue.first().copied();
        for id in queue {
            if matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)) {
                return Ok(());
            }
            match examine(store, session.as_ref(), id) {
                Ok(threat) => {
                    emit(SyncEvent::Scanned(id));
                    if let Some(name) = threat {
                        emit(SyncEvent::Threat(id, name));
                    }
                }
                // Message supprimé pendant l'analyse.
                Err(Error::Store(e)) => tracing::warn!("message {id} : {e}"),
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_databases_are_needed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bytecode.cvd"), "").unwrap();
        std::fs::write(dir.path().join("main.cvd"), "").unwrap();
        assert!(!has_definitions(dir.path()));
        std::fs::write(dir.path().join("daily.cld"), "").unwrap();
        assert!(has_definitions(dir.path()));
        assert!(has_definitions(&dir.path().join("absent")));
    }

    #[test]
    fn definitions_are_read_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_definitions(dir.path()).is_none());
        let path = dir.path().join("daily.cld");
        std::fs::write(&path, "ClamAV-VDB:24 Dec 2026 08-26 +0000:27500:355104:90:X:X:svc:1798100771").unwrap();
        assert_eq!(read_definitions(dir.path()).unwrap().version, 27499);
        let old = std::time::SystemTime::now() - Duration::from_secs(2 * 3600);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        assert_eq!(read_definitions(dir.path()).unwrap(), Definitions { version: 27500, date: Some(1_798_100_760) });
    }

    #[test]
    fn answers_are_understood() {
        assert_eq!(parse_verdict("stream: OK"), Ok(Verdict::Clean));
        assert_eq!(parse_verdict("stream: Eicar-Test-Signature FOUND"), Ok(Verdict::Infected("Eicar-Test-Signature".into())));
        assert!(matches!(parse_verdict("INSTREAM size limit exceeded. ERROR"), Ok(Verdict::Skipped(_))));
        // Une réponse vide ne doit jamais passer pour un fichier sain.
        assert!(parse_verdict("").is_err());
        let d = parse_version("ClamAV 1.5.5/27500/Thu Dec 24 08:26:11 2026").unwrap();
        assert_eq!((d.version, d.date), (27500, Some(1_798_100_771)));
        assert_eq!(parse_version("ClamAV 1.5.5").unwrap(), Definitions { version: 1, date: None });
        assert!(parse_version("UNKNOWN COMMAND").is_none());
    }
}
