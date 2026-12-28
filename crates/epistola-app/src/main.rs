mod account;
mod app;
mod avatar;
mod badge;
mod breaches;
mod compose;
mod dialogs;
mod editor;
mod files;
mod finder;
mod folders;
mod help;
mod later;
mod list;
mod logos;
mod media;
mod message_window;
mod reader;
mod sidebar;
mod theme;
mod update;
mod widgets;

use epistola_store::Store;
use epistola_sync::Secrets;
use relm4::{RelmApp, gtk};
use std::path::PathBuf;

pub const APP_ID: &str = "io.github.mrp1xel.Epistola2";

/// Dossiers de travail : base, messages en cache, messages à envoyer.
pub struct Paths {
    pub data: PathBuf,
    pub cache: PathBuf,
}

impl Paths {
    pub fn avatars(&self) -> PathBuf {
        self.data.join("avatars")
    }

    pub fn outbox(&self) -> PathBuf {
        self.data.join("outbox")
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("EPISTOLA_LOG").unwrap_or_else(|_| "epistola=info,epistola_sync=info,warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let demo = std::env::args().any(|a| a == "--demo");
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("Epistola {}", update::CURRENT);
        return;
    }
    if std::env::args().any(|a| a == "--check-update") {
        match update::check() {
            Ok(Some(r)) => println!("Epistola {} est disponible (installée : {})", r.version, update::CURRENT),
            Ok(None) => println!("Epistola est à jour (version {})", update::CURRENT),
            Err(e) => {
                eprintln!("Recherche impossible : {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("epistola [--demo]\n\n  --demo           ouvre des boîtes fictives, sans réseau et sans rien enregistrer\n  --version        affiche la version\n  --check-update   cherche une version plus récente sur GitHub");
        return;
    }

    // Conservé jusqu'à la fin : la démonstration disparaît avec lui.
    let temporary = demo.then(|| tempfile::tempdir().expect("dossier temporaire"));
    let paths = match &temporary {
        Some(t) => Paths { data: t.path().join("data"), cache: t.path().join("cache") },
        None => Paths { data: gtk::glib::user_data_dir().join("epistola2"), cache: gtk::glib::user_cache_dir().join("epistola2") },
    };
    let mut store = match std::fs::create_dir_all(&paths.data).map_err(Into::into).and_then(|()| Store::open(&paths.data.join("epistola.db"))) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Impossible d'ouvrir le courrier local : {e}");
            std::process::exit(1);
        }
    };
    if demo {
        epistola_demo::fill(&mut store, &paths.data).expect("données de démonstration valides");
    }
    let secrets = if demo { Secrets::Memory(Default::default()) } else { Secrets::Keyring };

    gtk::glib::set_application_name("Epistola");
    gtk::gio::resources_register_include!("epistola.gresource").expect("ressources intégrées valides");
    let id = if demo { format!("{APP_ID}.Demo") } else { APP_ID.to_owned() };
    RelmApp::new(&id).with_args(Vec::new()).run::<app::App>(app::Init { store, paths, secrets, demo });
}
