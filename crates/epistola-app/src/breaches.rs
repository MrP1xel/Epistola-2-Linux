//! Catalogue des fuites de données : gardé sur la machine, renouvelé une fois par jour.

use crate::app::Msg;
use epistola_core::breach::{self, Breach};
use relm4::Sender;
use relm4::gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

const FRESH: Duration = Duration::from_secs(86_400);
/// Après un échec, pas d'autre essai avant ce délai.
const RETRY: Duration = Duration::from_secs(3_600);

pub struct Breaches {
    file: PathBuf,
    known: RefCell<Vec<Breach>>,
    loaded: Cell<bool>,
    busy: Cell<bool>,
    tried: Cell<Option<Instant>>,
    pub enabled: Cell<bool>,
    sender: Sender<Msg>,
}

impl Breaches {
    pub fn new(file: PathBuf, enabled: bool, sender: &Sender<Msg>) -> Rc<Self> {
        Rc::new(Self { file, known: RefCell::default(), loaded: Cell::new(false), busy: Cell::new(false), tried: Cell::new(None), enabled: Cell::new(enabled), sender: sender.clone() })
    }

    /// Catalogue fixe, sans réseau.
    pub fn fixed(json: &str, sender: &Sender<Msg>) -> Rc<Self> {
        let me = Self::new(PathBuf::new(), true, sender);
        me.known.replace(breach::parse(json.as_bytes()).unwrap_or_default());
        me.busy.set(true);
        me
    }

    pub fn of_sender(&self, domain: &str) -> Vec<Breach> {
        // Une fuite chez Gmail ou Orange ne dit rien de la personne qui écrit.
        if !self.enabled.get() || crate::logos::is_personal(domain) {
            return Vec::new();
        }
        breach::of_sender(&self.known.borrow(), domain).into_iter().cloned().collect()
    }

    /// Relit la copie locale, puis la renouvelle si elle a plus d'un jour. Appelé régulièrement.
    pub fn update(self: &Rc<Self>) {
        let waiting = self.tried.get().is_some_and(|t| t.elapsed() < RETRY);
        if !self.enabled.get() || self.busy.get() || waiting {
            return;
        }
        self.busy.set(true);
        self.tried.set(Some(Instant::now()));
        let (me, file, loaded) = (self.clone(), self.file.clone(), self.loaded.get());
        glib::spawn_future_local(async move {
            if !loaded {
                let path = file.clone();
                if let Ok(Some(known)) = gio::spawn_blocking(move || std::fs::read(path).ok().and_then(|d| breach::parse(&d).ok())).await {
                    me.replace(known);
                }
            }
            match gio::spawn_blocking(move || if fresh(&file) { Ok(None) } else { download(&file).map(Some) }).await {
                Ok(Ok(Some(known))) => me.replace(known),
                Ok(Ok(None)) => {}
                Ok(Err(e)) => tracing::warn!("catalogue des fuites : {e}"),
                Err(_) => tracing::warn!("catalogue des fuites : lecture interrompue"),
            }
            me.busy.set(false);
        });
    }

    fn replace(&self, known: Vec<Breach>) {
        self.loaded.set(true);
        if *self.known.borrow() != known {
            self.known.replace(known);
            self.sender.emit(Msg::BreachesChanged);
        }
    }
}

fn fresh(file: &Path) -> bool {
    file.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age < FRESH))
}

fn download(file: &Path) -> Result<Vec<Breach>, String> {
    let out = crate::update::curl()
        .args(["--max-time", "60", "--max-filesize", "20000000", "--compressed", breach::CATALOGUE])
        .output()
        .map_err(|e| format!("curl est introuvable ({e})"))?;
    if !out.status.success() {
        return Err(crate::update::failure("téléchargement impossible", &out));
    }
    // La copie précédente n'est remplacée que par un catalogue lisible.
    let known = breach::parse(&out.stdout).map_err(|e| format!("réponse illisible ({e})"))?;
    if known.is_empty() {
        return Err("réponse vide".into());
    }
    let part = file.with_extension("part");
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&part, &out.stdout)).and_then(|()| std::fs::rename(&part, file)).map_err(|e| e.to_string())?;
    Ok(known)
}
