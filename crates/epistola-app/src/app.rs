//! Fenêtre principale : l'état de navigation vit ici et descend vers les panneaux.

use crate::list::MessageList;
use crate::breaches::Breaches;
use crate::logos::Logos;
use crate::message_window::MessageWindow;
use crate::reader::{Options, Reader, message_menu};
use crate::sidebar::{Sidebar, updated};
use crate::widgets::*;
use crate::folders::{self, Change};
use crate::later::{self, Later};
use crate::{APP_ID, Paths, account, compose, dialogs, files, finder, help, theme};
use epistola_core::compose::{Draft, Original, ReplyKind, format_addresses, reply};
use epistola_core::unsubscribe::{ONE_CLICK, Way};
use epistola_core::*;
use epistola_store::{Action, Counts, ListQuery, MessageDetail, Only, Sort, Store, Target, Undo, now};
use epistola_sync::{Antivirus, Definitions, Engine, Scanner, Secrets, SyncEvent};
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gio, glib};
use relm4::{Component, ComponentParts, ComponentSender, Sender};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

pub type Shared = Rc<RefCell<Store>>;

pub struct Init {
    pub store: Store,
    pub paths: Paths,
    pub secrets: Secrets,
    pub demo: bool,
}

#[derive(Debug, Clone)]
pub enum Act {
    Archive,
    Trash,
    Spam,
    /// Pourriel, mais seulement parce qu'un fichier est infecté.
    Quarantine,
    NotSpam,
    ToggleFlag,
    ToggleRead,
    Snooze(Option<i64>),
    MoveTo(FolderId),
    Label(String),
    /// Le dernier champ retient ce choix pour l'expéditeur.
    Classify(Category, Option<SmartMailbox>, bool),
    ToggleVip,
    DeleteForever,
    DeleteForeverConfirmed,
}

#[derive(Debug, Clone)]
pub enum Msg {
    SelectAccount(Option<AccountId>),
    /// Rang dans le sélecteur, 0 pour toutes les boîtes.
    AccountNumber(usize),
    SelectView(View),
    /// `None` : toute la réception, sans tri.
    SelectCategory(Option<Category>),
    Search(String),
    /// Lance une recherche écrite par le formulaire ou enregistrée.
    RunSearch(String),
    /// Demande un nom pour enregistrer cette recherche.
    NameSearch(String),
    /// Enregistre la recherche affichée.
    KeepSearch,
    /// Sans texte, la recherche est retirée.
    SaveSearch(String, Option<String>),
    /// Menu, renommage et création d'un dossier ou d'une étiquette.
    LabelMenu(gtk::Widget, String),
    Folders,
    NewFolder,
    RenameFolder(String),
    DeleteFolder(String),
    Folder(Change),
    Density(bool),
    Selected(Vec<MessageId>),
    /// Mode sélection, avec une case par ligne.
    Selecting(bool),
    Sort(Sort),
    Filter(fn(&mut Only, bool), bool),
    /// Messages lâchés sur une entrée de la colonne.
    Dropped(Vec<MessageId>, View),
    LogoFound,
    BreachesChanged,
    Activate,
    Step(isize),
    SelectAll,
    LoadMore,
    Act(Act),
    ActOn(Vec<MessageId>, Act),
    Undo(Undo),
    Learn(String, Category, Option<SmartMailbox>),
    Reading(fn(&mut Options)),
    AlwaysImages,
    RetryBody,
    ShowSource,
    OpenAttachment(MessageId, usize),
    SaveAttachment(MessageId, usize),
    SaveAll(MessageId),
    /// Montre ou referme l'aperçu d'une pièce jointe.
    Preview(usize),
    Unsubscribe,
    UnsubscribeBy(MessageId, Way),
    Unsubscribed(MessageId),
    OpenLink(String),
    HoverLink(Option<String>),
    ContextMenu(gtk::Widget, f64, f64),
    OpenMessage(MessageId),
    /// Ouvre le message dans sa propre fenêtre (clic dans la liste, touche Entrée).
    OpenWindow(MessageId),
    /// Message émis par le lecteur d'une fenêtre de message.
    Window(i64, Box<Msg>),
    WindowClosed(i64),
    New,
    Reply(ReplyKind),
    ExpandReply,
    QuickReply(String),
    /// `at` : envoi programmé.
    Send { account: AccountId, draft: Box<Draft>, draft_id: Option<String>, at: Option<i64> },
    Scheduled,
    Later(Later),
    UndoSend { pending: i64, account: AccountId, draft: Box<Draft>, draft_id: Option<String> },
    QueueChanged,
    /// Une fenêtre de rédaction s'est fermée, ou n'a pas pu.
    ComposeClosed,
    ComposeStays,
    SyncNow,
    Sync(SyncEvent),
    Refresh,
    Tick,
    ToggleSidebar,
    FocusSearch,
    Escape,
    PickFolder,
    PickLabel,
    PickCategory,
    PickReminder,
    Preferences,
    /// Réglages de l'antivirus.
    Security,
    StartAntivirus,
    /// Relit les réglages de l'antivirus et reprend l'analyse.
    Rescan,
    /// L'utilisateur accepte le risque pour ce fichier, une fois ; puis reprend le geste.
    Cleared(MessageId, usize, Box<Msg>),
    /// Message dont les fichiers joints ont été analysés avant l'envoi.
    SendChecked { account: AccountId, draft: Box<Draft>, draft_id: Option<String>, at: Option<i64>, threats: Vec<(String, String)> },
    ComposeAgain { account: AccountId, draft: Box<Draft>, draft_id: Option<String> },
    Shortcuts,
    Help,
    About,
    Quit,
    AddAccount,
    RemoveAccount(AccountId),
    AccountsChanged,
    /// Clic droit sur un compte ; `None` : « Toutes ».
    AccountSettings(Option<AccountId>),
    /// Nom, couleur ou image : rien à resynchroniser.
    AccountEdited,
    Signatures,
    SettingsChanged,
    Toast(String),
}

pub const SHORTCUTS: &[(&str, &str)] = &[
    ("↑ ↓ ou J K", "Message suivant ou précédent"), ("Entrée", "Aller au message, ouvrir un brouillon"),
    ("Ctrl+N", "Nouveau message"), ("Ctrl+Q", "Quitter"), ("Ctrl+R", "Répondre"), ("Ctrl+Maj+R", "Répondre à tous"), ("Ctrl+L", "Transférer"),
    ("E ou Ctrl+Maj+A", "Archiver"), ("Suppr", "Corbeille"), ("Maj+Suppr", "Supprimer définitivement"),
    ("F", "Signaler"), ("U", "Lu / non lu"), ("S", "Rappeler"), ("M", "Déplacer"), ("L", "Étiqueter"), ("Ctrl+K ou /", "Rechercher"), ("Ctrl+A", "Tout sélectionner"),
    ("Alt+0", "Toutes les boîtes"), ("Alt+1 à Alt+9", "Un compte"), ("F5", "Relever"), ("F9", "Colonne de gauche"),
    ("Ctrl+,", "Réglages"), ("F1", "Aide"), ("Ctrl+?", "Raccourcis clavier"), ("Échap", "Fermer la recherche ou la sélection"),
];

pub struct App {
    store: Shared,
    paths: Paths,
    secrets: Secrets,
    engine: Option<Engine>,
    scanner: Option<Scanner>,
    antivirus: Antivirus,
    /// Ligne des réglages à tenir à jour, si la fenêtre est ouverte.
    antivirus_row: Option<dialogs::AntivirusRow>,
    /// Fichiers que l'utilisateur accepte d'ouvrir malgré l'avertissement, une seule fois.
    cleared: HashSet<(MessageId, usize)>,
    /// Messages dont les fichiers sont analysés avant l'envoi.
    checking: Rc<Cell<usize>>,
    accounts: Vec<Account>,
    states: HashMap<AccountId, AccountState>,
    last_sync: Option<i64>,
    counts: Counts,
    account: Option<AccountId>,
    view: View,
    category: Option<Category>,
    search: String,
    limit: usize,
    sort: Sort,
    only: Only,
    logos: Rc<Logos>,
    breaches: Rc<Breaches>,
    open: Option<MessageId>,
    options: Options,
    body_error: Option<String>,
    /// Notifications affichées, à retirer dès que leur message est lu.
    notified: Vec<MessageId>,
    /// Fait sortir « aujourd'hui » et « demain » de la liste à minuit.
    today: chrono::NaiveDate,
    demo: bool,
    refresh_queued: bool,
    quitting: bool,
    /// Fenêtres de lecture indépendantes, par identifiant de fenêtre.
    windows: HashMap<i64, MessageWindow>,
    window_seq: i64,
    sender: Sender<Msg>,
}

pub struct Widgets {
    toasts: adw::ToastOverlay,
    paned: gtk::Paned,
    split: adw::OverlaySplitView,
    sidebar: Sidebar,
    list: MessageList,
    reader: Reader,
    search: gtk::SearchEntry,
    status: gtk::Label,
    /// Boutons sans effet tant que rien n'est sélectionné.
    needs_selection: Vec<gtk::Button>,
}

const PAGE: usize = 100;

/// Message qui n'a pas droit au nom de la société qu'il affiche.
fn spoofed(m: &MessageDetail) -> bool {
    m.row.authenticated == Some(false) || m.folder.role == Some(FolderRole::Spam)
}

impl Component for App {
    type CommandOutput = ();
    type Input = Msg;
    type Output = ();
    type Init = Init;
    type Root = adw::ApplicationWindow;
    type Widgets = Widgets;

    fn init_root() -> Self::Root {
        adw::ApplicationWindow::builder().title("Epistola").default_width(1680).default_height(1050).width_request(980).height_request(620).css_classes(["epistola"]).build()
    }

    fn init(init: Init, root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        theme::install();
        gtk::Window::set_default_icon_name(APP_ID);
        let input = sender.input_sender().clone();
        let setting = |k: &str| init.store.setting(k).ok().flatten();
        theme::apply(setting("theme").as_deref().unwrap_or("system"));
        if let Some((w, h)) = setting("window").as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
            root.set_default_size(w, h);
        }
        let account = setting("account").and_then(|a| a.parse().ok());
        // Sans choix enregistré, toute la réception : un tri ne doit pas passer pour une perte.
        let tab = setting("inbox_tab").as_deref().and_then(Category::parse);
        let list_width = setting("list_width").and_then(|w| w.parse().ok()).unwrap_or(504);

        let engine = if init.demo {
            None
        } else {
            // Le moteur vit sur ses propres fils ; les widgets restent sur celui de GTK.
            let (tx, rx) = relm4::channel::<SyncEvent>();
            relm4::spawn_local(rx.forward(input.clone(), Msg::Sync));
            let started = init.store.reopen().map_err(Into::into).and_then(|store| {
                Engine::start(store, init.paths.cache.clone(), init.secrets.clone(), move |e| tx.emit(e))
            });
            match started {
                Ok(e) => Some(e),
                Err(e) => {
                    input.emit(Msg::Toast(format!("Synchronisation indisponible : {e}")));
                    None
                }
            }
        };

        let scanner = (!init.demo).then(|| {
            let (tx, rx) = relm4::channel::<SyncEvent>();
            relm4::spawn_local(rx.forward(input.clone(), Msg::Sync));
            init.store.reopen().map_err(Into::into).and_then(|store| Scanner::start(store, move |e| tx.emit(e)))
        });
        let scanner = scanner.and_then(|s| s.inspect_err(|e| tracing::error!("antivirus : {e}")).ok());
        let accounts = init.store.accounts().unwrap_or_default();
        let sort = setting("sort").and_then(|s| Sort::ALL.iter().find(|x| x.1 == s)).map_or(Sort::default(), |s| s.0);
        let logos = Logos::new(init.paths.cache.join("logos"), !init.demo && setting("logos").as_deref() != Some("off"), &input);
        let breaches = if init.demo {
            Breaches::fixed(epistola_demo::BREACHES, &input)
        } else {
            Breaches::new(init.paths.cache.join("breaches.json"), setting("breaches").as_deref() != Some("off"), &input)
        };
        let mut app = App {
            store: Rc::new(RefCell::new(init.store)),
            paths: init.paths,
            secrets: init.secrets,
            engine,
            scanner,
            antivirus: if init.demo { Antivirus::Ready(Definitions { version: 1, date: Some(now()) }) } else { Antivirus::Unknown },
            antivirus_row: None,
            cleared: HashSet::new(),
            checking: Rc::default(),
            account: account.filter(|a| accounts.iter().any(|x| x.id == *a)),
            states: if init.demo { accounts.iter().map(|a| (a.id, AccountState::Connected)).collect() } else { HashMap::new() },
            last_sync: init.demo.then(now),
            accounts,
            counts: Counts::default(),
            view: View::Inbox,
            category: tab,
            search: String::new(),
            limit: PAGE,
            sort,
            only: Only::default(),
            logos,
            breaches,
            open: None,
            options: Options::default(),
            body_error: None,
            notified: Vec::new(),
            today: chrono::Local::now().date_naive(),
            demo: init.demo,
            refresh_queued: false,
            quitting: false,
            windows: HashMap::new(),
            window_seq: 1,
            sender: input.clone(),
        };

        let mut widgets = build(&root, &input, list_width, &app);
        widgets.reader.antivirus = app.antivirus;
        actions(&root, &input);
        keys(&root, &input);
        let store = app.store.clone();
        let paned = widgets.paned.clone();
        let (checking, quit) = (app.checking.clone(), input.clone());
        root.connect_close_request(move |w| {
            if checking.get() > 0 {
                quit.emit(Msg::Quit);
                return glib::Propagation::Stop;
            }
            let s = store.borrow();
            let (width, height) = w.default_size();
            // Des préférences de fenêtre perdues ne justifient pas d'empêcher la fermeture.
            let _ = s.set_setting("window", &format!("{width}x{height}"));
            let _ = s.set_setting("list_width", &paned.position().to_string());
            // Fenêtre cachée : l'application continue à relever le courrier.
            if s.setting("background").ok().flatten().as_deref() == Some("on") {
                w.set_visible(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let s = input.clone();
        glib::timeout_add_seconds_local(30, move || {
            s.emit(Msg::Tick);
            glib::ControlFlow::Continue
        });
        let s = input.clone();
        adw::StyleManager::default().connect_dark_notify(move |_| s.emit(Msg::Reading(|_| ())));

        app.apply_density(&widgets);
        app.refresh(&mut widgets);
        if app.accounts.is_empty() {
            input.emit(Msg::AddAccount);
        } else if init.demo
            && let Some(id) = widgets.list.relative(0) {
                input.emit(Msg::OpenMessage(id));
            }
        input.emit(Msg::Tick);
        ComponentParts { model: app, widgets }
    }

    fn update_with_view(&mut self, w: &mut Widgets, msg: Msg, _: ComponentSender<Self>, root: &Self::Root) {
        if let Err(e) = self.handle(w, msg, root) {
            tracing::error!("{e}");
            self.toast(w, &e.to_string());
        }
    }
}

/// D'où vient le message à rédiger.
#[derive(Clone, Copy)]
enum From {
    New,
    /// Réponse déjà commencée dans le panneau de lecture.
    Text,
    /// Envoi annulé ou refusé : la signature y est déjà.
    Unsent,
    /// Brouillon enregistré.
    Saved,
}

type Outcome = Result<(), epistola_sync::Error>;

impl App {
    fn handle(&mut self, w: &mut Widgets, msg: Msg, root: &adw::ApplicationWindow) -> Outcome {
        match msg {
            Msg::SelectAccount(a) => {
                if a.is_none_or(|a| self.accounts.iter().any(|x| x.id == a)) {
                    self.account = a;
                    self.store.borrow().set_setting("account", &a.map(|a| a.to_string()).unwrap_or_default())?;
                    // Une étiquette peut ne pas exister dans ce compte.
                    if matches!(self.view, View::Label(_)) {
                        self.view = View::Inbox;
                    }
                    self.navigate(w);
                }
            }
            Msg::AccountNumber(n) => match n.checked_sub(1).map(|i| self.accounts.get(i)) {
                None => self.sender.emit(Msg::SelectAccount(None)),
                Some(Some(a)) => self.sender.emit(Msg::SelectAccount(Some(a.id))),
                Some(None) => {}
            },
            Msg::SelectView(v) => {
                self.view = v;
                w.search.set_text("");
                self.search.clear();
                self.navigate(w);
                // Entrée doit ouvrir le message choisi, pas relancer la même boîte.
                w.list.view.grab_focus();
                if w.split.is_collapsed() {
                    w.split.set_show_sidebar(false);
                }
            }
            Msg::SelectCategory(c) => {
                if self.category != c {
                    self.category = c;
                    self.store.borrow().set_setting("inbox_tab", c.map_or("all", Category::as_str))?;
                    self.navigate(w);
                }
            }
            Msg::Search(q) => {
                if q.trim() != self.search {
                    self.search = q.trim().to_owned();
                    self.navigate(w);
                }
            }
            Msg::RunSearch(q) => w.search.set_text(&q),
            Msg::NameSearch(q) => {
                let s = self.sender.clone();
                finder::ask_name(root, "Enregistrer la recherche", &q.clone(), "", "Enregistrer", move |name| s.emit(Msg::SaveSearch(name, Some(q.clone()))));
            }
            Msg::KeepSearch => self.sender.emit(Msg::NameSearch(self.search.clone())),
            Msg::SaveSearch(name, q) => {
                self.store.borrow().save_search(&name, q.as_deref())?;
                self.toast(w, &if q.is_some() { format!("« {name} » est dans la colonne de gauche") } else { format!("Recherche « {name} » retirée") });
                self.refresh(w);
            }
            Msg::LabelMenu(at, name) => folders::menu(&at, &name, &self.sender),
            Msg::Folders => folders::manage(root, &self.store, &self.sender),
            Msg::NewFolder => folders::create(root, &self.accounts, self.account, &self.sender),
            Msg::RenameFolder(name) => folders::rename(root, &name, &self.sender),
            Msg::DeleteFolder(name) => {
                let accounts: Vec<Account> = self.accounts.iter().filter(|a| self.account.is_none_or(|x| x == a.id)).cloned().collect();
                folders::delete(root, &self.store, &accounts, &name, &self.sender);
            }
            Msg::Folder(change) => {
                let accounts: Vec<AccountId> = self.account.map_or_else(|| self.accounts.iter().map(|a| a.id).collect(), |a| vec![a]);
                let said = folders::apply(&self.store, &accounts, &change)?;
                self.push();
                let gone = match &change {
                    Change::Rename(name, _) | Change::Delete(name) | Change::Hide(name, true) => self.view == View::Label(name.clone()),
                    _ => false,
                };
                if gone {
                    self.view = View::Inbox;
                    self.navigate(w);
                } else {
                    self.refresh(w);
                }
                if let Some(text) = said {
                    self.toast(w, &text);
                }
            }
            Msg::Density(compact) => {
                self.store.borrow().set_setting("density", if compact { "compact" } else { "comfortable" })?;
                self.apply_density(w);
            }
            Msg::Selected(ids) => self.selection(w, &ids)?,
            Msg::Selecting(on) => {
                w.list.set_selecting(on);
                w.list.select(&[]);
                self.selection(w, &[])?;
            }
            Msg::Sort(sort) => {
                if self.sort != sort {
                    self.sort = sort;
                    let name = Sort::ALL.iter().find(|s| s.0 == sort).map_or("newest", |s| s.1);
                    self.store.borrow().set_setting("sort", name)?;
                    w.list.set_sort(sort);
                    self.navigate(w);
                }
            }
            Msg::Filter(set, on) => {
                set(&mut self.only, on);
                w.list.set_filter(self.only);
                self.navigate(w);
            }
            Msg::Dropped(ids, view) => self.dropped(w, root, ids, view)?,
            Msg::LogoFound => {
                self.queue_refresh();
                // Le message ouvert à droite n'est réaffiché que s'il attendait ce logo.
                if !w.reader.has_logo && let Some(m) = self.detail()? && self.logo(&m).is_some() {
                    self.show_open(w)?;
                }
                // Les fenêtres de lecture n'attendent que le logo de leur expéditeur.
                self.refresh_logo_windows()?;
            }
            Msg::BreachesChanged => {
                self.show_open(w)?;
                self.refresh_all_windows()?;
            }
            Msg::Activate => {
                // Entrée ne crée pas de fenêtre : le message est déjà à droite ; seul un brouillon s'ouvre.
                if let Some(m) = self.detail()?
                    && m.folder.role == Some(FolderRole::Drafts) {
                        self.resume_draft(root, &m)?;
                    }
            }
            Msg::Step(n) => {
                if let Some(id) = w.list.relative(n) {
                    w.list.select(&[id]);
                    w.list.reveal(id);
                    self.selection(w, &[id])?;
                }
            }
            Msg::SelectAll => w.list.select_all(),
            Msg::LoadMore => {
                if w.list.len() >= self.limit {
                    self.limit += PAGE;
                    self.refresh_list(w);
                }
            }
            Msg::Act(act) => {
                let ids = w.list.selected();
                self.act(w, root, ids, act)?;
            }
            Msg::ActOn(ids, act) => self.act(w, root, ids, act)?,
            Msg::Undo(undo) => {
                self.store.borrow_mut().undo(&undo)?;
                self.push();
                self.refresh(w);
            }
            Msg::Learn(address, category, mailbox) => {
                self.store.borrow_mut().learn_sender(&address, category, mailbox)?;
                self.refresh(w);
            }
            Msg::Reading(change) => {
                change(&mut self.options);
                self.show_open(w)?;
                // Le même message dans une fenêtre suit le changement ; le thème sombre les redessine toutes.
                if let Some(id) = self.open {
                    for win in self.windows.values_mut().filter(|win| win.id == id) {
                        change(&mut win.options);
                    }
                }
                self.refresh_all_windows()?;
            }
            Msg::AlwaysImages => {
                if let Some(m) = self.detail()? {
                    self.store.borrow().set_setting(&format!("images:{}", m.row.from.addr.to_lowercase()), "1")?;
                    self.options.images = true;
                    self.show_open(w)?;
                    for win in self.windows.values_mut().filter(|win| win.id == m.row.id) {
                        win.options.images = true;
                        win.dirty = true;
                    }
                    self.refresh_windows(&[m.row.id])?;
                }
            }
            Msg::RetryBody => {
                if let Some(m) = self.detail()? {
                    self.body_error = None;
                    self.store.borrow().set_body_state(m.row.id, "none")?;
                    self.show_open(w)?;
                    self.fetch_body(&m);
                }
            }
            Msg::ShowSource => {
                if let Some(path) = self.detail()?.and_then(|m| m.eml_path) {
                    dialogs::source(root, &std::fs::read(path)?);
                }
            }
            Msg::OpenAttachment(id, part) => {
                if !self.allowed(w, root, id, part, true, Msg::OpenAttachment(id, part))? {
                    return Ok(());
                }
                let (name, data) = self.attachment(id, part)?;
                if danger::is_program(&name) {
                    self.toast(w, "Ce type de fichier peut exécuter un programme : enregistre-le si tu es sûr de sa source");
                    return Ok(());
                }
                let dir = self.paths.cache.join("ouverts").join(format!("{id}-{part}"));
                std::fs::create_dir_all(&dir)?;
                let file = dir.join(name);
                std::fs::write(&file, data)?;
                let s = self.sender.clone();
                gtk::FileLauncher::new(Some(&gio::File::for_path(file))).launch(Some(root), gio::Cancellable::NONE, move |r| {
                    if let Err(e) = r {
                        s.emit(Msg::Toast(format!("Ouverture impossible : {e}")));
                    }
                });
            }
            Msg::SaveAttachment(id, part) => {
                if !self.allowed(w, root, id, part, false, Msg::SaveAttachment(id, part))? {
                    return Ok(());
                }
                let (name, data) = self.attachment(id, part)?;
                let s = self.sender.clone();
                gtk::FileDialog::builder().title("Enregistrer la pièce jointe").initial_name(name).build().save(Some(root), gio::Cancellable::NONE, move |r| {
                    if let Some(path) = r.ok().and_then(|f| f.path()) {
                        s.emit(Msg::Toast(match std::fs::write(&path, &data) {
                            Ok(()) => "Pièce jointe enregistrée".into(),
                            Err(e) => format!("Enregistrement impossible : {e}"),
                        }));
                    }
                });
            }
            Msg::SaveAll(id) => {
                let parts: Vec<usize> = self.message(id)?.attachments.iter().filter(|a| !a.is_inline && a.mime_type != "text/calendar").map(|a| a.part).collect();
                if let Some(part) = self.unscanned(id, &parts)? {
                    self.scan_first(w, id, part, Msg::SaveAll(id));
                    return Ok(());
                }
                let threats: Vec<usize> = self.store.borrow().safety(id)?.iter().filter(|s| s.threat().is_some()).map(|s| s.part).collect();
                let (blocked, parts): (Vec<_>, Vec<_>) = parts.into_iter().partition(|p| threats.contains(p));
                parts.iter().for_each(|p| {
                    self.cleared.remove(&(id, *p));
                });
                if !blocked.is_empty() {
                    self.toast(w, "Les fichiers infectés ne seront pas enregistrés");
                }
                if parts.is_empty() {
                    return Ok(());
                }
                let all = parts.into_iter().map(|p| self.attachment(id, p)).collect::<Result<Vec<_>, _>>()?;
                let s = self.sender.clone();
                files::save_all(root, all, move |text| s.emit(Msg::Toast(text)));
            }
            Msg::Preview(part) => {
                self.options.preview = if self.options.preview == Some(part) { None } else { Some(part) };
                self.show_open(w)?;
            }
            Msg::Unsubscribe => {
                if let Some(m) = self.detail()?
                    && let Some(way) = crate::reader::unsubscribe_way(&m) {
                        let who = m.row.from.display();
                        let text = match &way {
                            Way::OneClick(_) => format!("Epistola envoie la demande au site de {who}. Rien d'autre à faire."),
                            Way::Mail { to, .. } => format!("Epistola envoie un mail de désinscription à {to}, depuis ton adresse."),
                            Way::Page(_) => format!("{who} demande de confirmer sur sa page, qui va s'ouvrir dans ton navigateur."),
                        };
                        let id = m.row.id;
                        dialogs::confirm(root, "Se désinscrire ?", &text, if matches!(way, Way::Page(_)) { "Ouvrir la page" } else { "Se désinscrire" }, &self.sender, move || Msg::UnsubscribeBy(id, way.clone()));
                    }
            }
            Msg::UnsubscribeBy(id, way) => self.unsubscribe(root, id, way)?,
            Msg::Unsubscribed(id) => {
                let from = self.store.borrow().message(id)?.row.from;
                let at = now();
                self.store.borrow().set_setting(&format!("unsubscribed:{}", from.addr.to_lowercase()), &at.to_string())?;
                self.toast(w, &format!("Désinscription demandée à {}", from.display()));
                if self.open == Some(id) {
                    self.options.unsubscribed = Some(at);
                    self.show_open(w)?;
                }
                for win in self.windows.values_mut().filter(|win| win.id == id) {
                    win.options.unsubscribed = Some(at);
                    win.dirty = true;
                }
                self.refresh_windows(&[id])?;
            }
            Msg::OpenLink(uri) => self.open_link(root, &uri),
            Msg::HoverLink(uri) => self.set_status(w, uri.as_deref()),
            Msg::ContextMenu(widget, x, y) => {
                let role = w.list.selected().first().and_then(|id| self.store.borrow().message(*id).ok()).and_then(|m| m.folder.role);
                let menu = gtk::PopoverMenu::from_model(Some(&message_menu(role)));
                menu.set_parent(&widget);
                menu.set_has_arrow(false);
                menu.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                menu.connect_closed(|m| {
                    // Après l'action choisie, pas avant.
                    let m = m.clone();
                    glib::idle_add_local_once(move || m.unparent());
                });
                menu.popup();
            }
            Msg::OpenMessage(id) => {
                root.present();
                let m = self.store.borrow().message(id)?;
                if w.list.row(id).is_none() {
                    self.account = None;
                    self.view = View::Inbox;
                    self.category = self.category.and(Some(m.row.category.unwrap_or(Category::Primary)));
                    w.search.set_text("");
                    self.search.clear();
                    self.navigate(w);
                }
                w.list.select(&[id]);
                w.list.reveal(id);
                self.selection(w, &[id])?;
            }
            Msg::OpenWindow(id) => self.open_window(w, root, id)?,
            Msg::Window(key, inner) => {
                let Some(mut win) = self.windows.remove(&key) else { return Ok(()) };
                match self.window_message(w, root, key, &mut win, *inner) {
                    Ok(true) => {
                        self.windows.insert(key, win);
                        let dirty = self.windows.get(&key).is_some_and(|w| w.dirty);
                        if dirty {
                            if let Some(w) = self.windows.get_mut(&key) {
                                w.dirty = false;
                            }
                            self.render_window(key)?;
                        }
                    }
                    Ok(false) => win.window.close(),
                    Err(e) => {
                        tracing::error!("{e}");
                        win.toast(&e.to_string());
                        self.windows.insert(key, win);
                    }
                }
            }
            Msg::WindowClosed(key) => {
                self.windows.remove(&key);
                if self.quitting {
                    self.sender.emit(Msg::ComposeClosed);
                }
            }

            Msg::New => {
                let account = self.default_account();
                self.compose(root, account, Draft::default(), None, From::New)?;
            }
            Msg::Reply(kind) => {
                if let Some(m) = self.detail()? {
                    let d = self.reply_draft(&m, kind)?;
                    self.compose(root, m.row.account_id, d, None, From::New)?;
                }
            }
            Msg::ExpandReply => {
                if let Some(m) = self.detail()? {
                    let mut d = self.reply_draft(&m, ReplyKind::Sender)?;
                    d.body = format!("{}{}", w.reader.reply.text(), d.body);
                    w.reader.clear_reply();
                    self.compose(root, m.row.account_id, d, None, From::Text)?;
                }
            }
            Msg::QuickReply(text) => {
                if let Some(m) = self.detail()? {
                    let mut d = self.reply_draft(&m, ReplyKind::Sender)?;
                    d.body = format!("{text}{}", d.body);
                    self.sign(m.row.account_id, &mut d)?;
                    self.send(w, m.row.account_id, d, None, None)?;
                    w.reader.clear_reply();
                }
            }
            Msg::Send { account, draft, draft_id, at } if !draft.attachments.is_empty() && !self.demo => {
                let store = self.store.borrow().reopen()?;
                let s = self.sender.clone();
                self.checking.set(self.checking.get() + 1);
                glib::spawn_future_local(async move {
                    let files = draft.attachments.clone();
                    let threats = gio::spawn_blocking(move || epistola_sync::scan_files(&store, &files)).await;
                    // Un antivirus en panne n'empêche pas d'écrire : la pastille du fichier reste grise.
                    let threats = threats.ok().and_then(Result::ok).unwrap_or_default();
                    s.emit(Msg::SendChecked { account, draft, draft_id, at, threats });
                });
            }
            Msg::SendChecked { account, draft, draft_id, at, threats } if !threats.is_empty() => {
                self.checking.set(self.checking.get() - 1);
                self.quitting = false;
                let names = threats.iter().map(|(file, virus)| format!("« {file} » contient {virus}")).collect::<Vec<_>>().join("\n");
                let (s, again) = (self.sender.clone(), Msg::ComposeAgain { account, draft: draft.clone(), draft_id: draft_id.clone() });
                let d = adw::AlertDialog::new(Some("Fichier infecté, envoi arrêté"), Some(&format!("{names}\n\nRetire ce fichier avant d'envoyer le message.")));
                d.add_responses(&[("send", "Envoyer quand même"), ("edit", "Modifier le message")]);
                d.set_response_appearance("send", adw::ResponseAppearance::Destructive);
                d.set_default_response(Some("edit"));
                d.set_close_response("edit");
                d.connect_response(None, move |_, r| {
                    s.emit(if r == "send" {
                        Msg::SendChecked { account, draft: draft.clone(), draft_id: draft_id.clone(), at, threats: Vec::new() }
                    } else {
                        again.clone()
                    });
                });
                self.checking.set(self.checking.get() + 1);
                root.set_visible(true);
                d.present(Some(root));
            }
            Msg::Send { account, draft, draft_id, at } | Msg::SendChecked { account, draft, draft_id, at, .. } => {
                self.checking.set(self.checking.get().saturating_sub(1));
                if let Err(e) = self.send(w, account, (*draft).clone(), draft_id.clone(), at) {
                    // Le texte ne doit jamais être perdu : la fenêtre revient.
                    self.quitting = false;
                    root.set_visible(true);
                    self.compose(root, account, *draft, draft_id, From::Unsent)?;
                    return Err(e);
                }
                if self.quitting && self.checking.get() == 0 {
                    self.sender.emit(Msg::Quit);
                }
            }
            Msg::UndoSend { pending, account, draft, draft_id } => {
                if self.store.borrow_mut().cancel_pending(pending)? {
                    self.compose(root, account, *draft, draft_id, From::Unsent)?;
                } else {
                    self.toast(w, "Trop tard, le message est parti");
                }
            }
            Msg::Scheduled => later::show(root, &self.store, &self.sender),
            Msg::Later(what) => {
                let (Later::Edit(id) | Later::Now(id) | Later::Cancel(id)) = what;
                let Some(s) = self.store.borrow().scheduled()?.into_iter().find(|s| s.id == id) else {
                    return Err(epistola_sync::Error::Refused("Trop tard, le message est parti".into()));
                };
                if matches!(what, Later::Now(_)) {
                    self.store.borrow().send_now(id)?;
                    self.toast(w, "Message en cours d'envoi");
                    self.push();
                    self.refresh(w);
                    return Ok(());
                }
                // Lié à part : la base doit être libre pour enregistrer le brouillon.
                let reopened = epistola_sync::reopen_scheduled(&mut self.store.borrow_mut(), &s, &self.paths.cache)?;
                if let Some(draft) = reopened {
                    // Enregistré d'abord : le texte ne dépend plus de la fenêtre.
                    let saved = epistola_sync::save_draft(&mut self.store.borrow_mut(), &self.paths.outbox(), s.account_id, &draft, None)?;
                    if matches!(what, Later::Edit(_)) {
                        self.compose(root, s.account_id, draft, Some(saved), From::Saved)?;
                    } else {
                        self.toast(w, "Envoi annulé, le message est dans Brouillons");
                    }
                } else {
                    self.toast(w, "Trop tard, le message est parti");
                }
                self.push();
                self.refresh(w);
            }
            Msg::QueueChanged => {
                self.push();
                self.queue_refresh();
            }

            Msg::SyncNow => {
                if let Some(e) = &self.engine {
                    e.sync_now();
                }
            }
            Msg::Sync(event) => self.sync_event(w, event)?,
            Msg::Refresh => {
                self.refresh_queued = false;
                self.refresh(w);
            }
            // Un message attend son analyse : on part juste après.
            Msg::Quit if self.checking.get() > 0 => {
                self.quitting = true;
                root.set_visible(false);
            }
            Msg::Quit => {
                // Passe par la fermeture pour garder la taille de la fenêtre.
                root.close();
                let app = relm4::main_application();
                // Chaque message en cours s'enregistre ; un seul refus suffit à rester ouvert.
                let writing = |x: &gtk::Window| x != root.upcast_ref::<gtk::Window>() && x.is_visible();
                let open: Vec<_> = app.windows().into_iter().filter(writing).collect();
                if open.is_empty() {
                    app.quit();
                } else {
                    self.quitting = true;
                    open.iter().for_each(|x| x.close());
                }
            }
            Msg::ComposeClosed => {
                if self.quitting {
                    self.sender.emit(Msg::Quit);
                }
            }
            Msg::ComposeStays => self.quitting = false,
            Msg::Tick => {
                self.breaches.update();
                let today = chrono::Local::now().date_naive();
                if today != self.today {
                    self.today = today;
                    self.refresh(w);
                }
                let due = self.store.borrow_mut().wake_reminders()?;
                if !due.is_empty() {
                    self.notify(&due, "Rappel");
                    self.push();
                    self.refresh(w);
                }
                w.sidebar.set_status(&self.accounts, &self.states, self.last_sync);
                self.set_status(w, None);
            }

            Msg::ToggleSidebar => w.split.set_show_sidebar(!w.split.shows_sidebar()),
            Msg::FocusSearch => {
                w.search.grab_focus();
            }
            Msg::Escape => {
                let selected = w.list.selected();
                if w.list.is_selecting() {
                    self.sender.emit(Msg::Selecting(false));
                } else if !self.search.is_empty() || w.search.has_focus() {
                    w.search.set_text("");
                    w.list.view.grab_focus();
                } else if selected.len() > 1 {
                    let keep: Vec<_> = self.open.into_iter().chain(selected).take(1).collect();
                    w.list.select(&keep);
                    self.selection(w, &keep)?;
                }
            }
            Msg::PickFolder => {
                let accounts: Vec<_> = w.list.selected().iter().filter_map(|id| w.list.row(*id)).map(|r| r.account_id).collect();
                match accounts.first() {
                    Some(a) if accounts.iter().all(|x| x == a) => dialogs::choose(root, "Déplacer vers…", dialogs::move_targets(&self.store.borrow(), *a), None, &self.sender),
                    Some(_) => self.toast(w, "Sélectionne des messages d'un seul compte pour les déplacer"),
                    None => {}
                }
            }
            Msg::PickLabel => {
                if let Some(m) = self.detail()? {
                    let names = self.store.borrow().label_names(Some(m.row.account_id))?;
                    let items = names
                        .into_iter()
                        .map(|n| (if m.labels.contains(&n) { format!("✓ {n}") } else { n.clone() }, Msg::Act(Act::Label(n))))
                        .collect();
                    dialogs::choose(root, "Étiqueter…", items, Some(|n| Msg::Act(Act::Label(n))), &self.sender);
                }
            }
            Msg::PickCategory => {
                let ids = w.list.selected();
                if !ids.is_empty() {
                    let from = match ids.as_slice() {
                        [id] => Some(self.store.borrow().message(*id)?.row.from.addr),
                        _ => None,
                    };
                    dialogs::classify(root, from, &self.sender);
                }
            }
            Msg::PickReminder => {
                if !w.list.selected().is_empty() {
                    dialogs::snooze(root, &self.sender);
                }
            }
            Msg::Preferences => self.preferences(root, None),
            Msg::Security => self.preferences(root, Some("security")),
            Msg::StartAntivirus => {
                self.antivirus_changed(w, Antivirus::Starting)?;
                let s = self.sender.clone();
                glib::spawn_future_local(async move {
                    if let Ok(Err(e)) = gio::spawn_blocking(epistola_sync::start_antivirus).await {
                        s.emit(Msg::Toast(format!("ClamAV n'a pas démarré : {e}")));
                    }
                    s.emit(Msg::Rescan);
                });
            }
            Msg::Rescan => {
                if let Some(s) = &self.scanner {
                    s.wake();
                }
            }
            Msg::Cleared(id, part, then) => {
                self.cleared.insert((id, part));
                self.sender.emit(*then);
            }
            Msg::ComposeAgain { account, draft, draft_id } => {
                self.checking.set(self.checking.get() - 1);
                self.compose(root, account, *draft, draft_id, From::Unsent)?;
            }
            Msg::Signatures => {
                root.present();
                self.preferences(root, Some("signatures"));
            }
            Msg::AccountSettings(id) => {
                let account = id.map(|id| self.store.borrow().account(id)).transpose()?;
                let labels: Vec<String> = self.store.borrow().counts(id)?.labels.into_iter().map(|l| l.0).collect();
                account::settings(root, &self.store, account, &labels, self.paths.avatars(), &self.sender);
            }
            Msg::AccountEdited => {
                self.accounts = self.store.borrow().accounts()?;
                self.refresh(w);
            }
            Msg::Shortcuts => dialogs::shortcuts(root),
            Msg::Help => help::open(relm4::main_application().upcast_ref(), &self.sender),
            Msg::About => help::about(root, &self.sender),
            Msg::AddAccount => dialogs::add_account(root, &self.store, &self.secrets, &self.sender),
            Msg::RemoveAccount(id) => {
                let account = self.store.borrow().account(id)?;
                self.store.borrow_mut().delete_account(id)?;
                let secrets = self.secrets.clone();
                std::thread::spawn(move || {
                    let done = epistola_sync::runtime().and_then(|r| r.block_on(secrets.delete(&account.secret_ref)));
                    if let Err(e) = done {
                        tracing::warn!("mot de passe non effacé du trousseau : {e}");
                    }
                });
                crate::avatar::forget(account.avatar.as_deref(), &self.paths.avatars());
                let cache = self.paths.cache.join(id.to_string());
                if cache.is_dir() {
                    std::fs::remove_dir_all(cache)?;
                }
                self.sender.emit(Msg::AccountsChanged);
            }
            Msg::AccountsChanged => {
                self.accounts = self.store.borrow().accounts()?;
                self.states.retain(|id, _| self.accounts.iter().any(|a| a.id == *id));
                if self.account.is_some_and(|a| !self.accounts.iter().any(|x| x.id == a)) {
                    self.account = None;
                }
                if let Some(e) = &self.engine {
                    e.reload_accounts();
                }
                self.refresh(w);
            }
            Msg::SettingsChanged => {
                self.logos.enabled.set(!self.demo && self.setting("logos", "on") == "on");
                self.breaches.enabled.set(self.setting("breaches", "on") == "on");
                self.breaches.update();
                self.queue_refresh();
                theme::apply(&self.setting("theme", "system"));
                self.apply_density(w);
                self.show_open(w)?;
                self.refresh_all_windows()?;
            }
            Msg::Toast(t) => self.toast(w, &t),
        }
        Ok(())
    }

    // --- Lecture de la base ------------------------------------------------

    fn setting(&self, key: &str, default: &str) -> String {
        self.store.borrow().setting(key).ok().flatten().unwrap_or_else(|| default.to_owned())
    }

    fn detail(&self) -> Result<Option<MessageDetail>, epistola_sync::Error> {
        Ok(self.open.map(|id| self.message(id)).transpose()?)
    }

    /// Le message, avec ses pièces jointes relues dans l'original :
    /// celles de la base peuvent dater d'une version qui les classait autrement.
    fn message(&self, id: MessageId) -> Result<MessageDetail, epistola_store::Error> {
        let mut m = self.store.borrow().message(id)?;
        if let Some(p) = m.eml_path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|raw| mime::parse(&raw)) {
            m.attachments = p.attachments;
        }
        Ok(m)
    }

    /// Nouvelle vue : on repart du haut, sans message ouvert.
    fn navigate(&mut self, w: &mut Widgets) {
        self.limit = PAGE;
        self.open = None;
        w.list.select(&[]);
        w.list.set_bulk(0);
        w.reader.show_none();
        self.refresh(w);
    }

    /// Regroupe les rafales de changements d'une synchro en un seul rafraîchissement.
    fn queue_refresh(&mut self) {
        if !self.refresh_queued {
            self.refresh_queued = true;
            let s = self.sender.clone();
            glib::timeout_add_local_once(Duration::from_millis(200), move || s.emit(Msg::Refresh));
        }
    }

    fn refresh(&mut self, w: &mut Widgets) {
        match self.store.borrow().counts(self.account) {
            Ok(c) => self.counts = c,
            Err(e) => tracing::error!("{e}"),
        }
        let favourites = self.store.borrow().favourites(self.account).unwrap_or_default();
        w.list.set_unread(&self.counts.categories);
        let searches = self.store.borrow().searches().unwrap_or_default();
        let waiting = self.store.borrow().scheduled().map_or(0, |s| s.len());
        w.sidebar.update(&self.accounts, self.account, &self.view, &self.search, &self.counts, favourites.as_deref());
        w.sidebar.set_extras(&searches, &self.search, waiting);
        w.sidebar.set_status(&self.accounts, &self.states, self.last_sync);
        self.set_status(w, None);
        self.refresh_list(w);
        self.update_desktop();
    }

    fn refresh_list(&mut self, w: &mut Widgets) {
        let searching = !self.search.is_empty();
        let tab = (self.view == View::Inbox && !searching).then_some(self.category);
        let category = tab.flatten();
        let query = ListQuery { account: self.account, view: self.view.clone(), category, search: self.search.clone(), limit: self.limit, sort: self.sort, only: self.only };
        let rows = match self.store.borrow().list(&query) {
            Ok(r) => r,
            Err(e) => return tracing::error!("{e}"),
        };
        let place = self.account.and_then(|id| self.accounts.iter().find(|a| a.id == id)).map_or("toutes les boîtes".to_owned(), |a| a.address.clone());
        if searching {
            let n = if rows.len() == self.limit { format!("{}+", rows.len()) } else { rows.len().to_string() };
            w.list.set_header("Recherche", &format!("{n} résultat{} dans les messages téléchargés · {place}", if rows.len() > 1 { "s" } else { "" }), None);
        } else {
            let unread = self.counts.views.get(&self.view).copied().unwrap_or(0);
            // Un historique incomplet doit se voir, pas se deviner.
            let absent = if self.view == View::Inbox { self.store.borrow().inbox_absent(self.account).unwrap_or(0) } else { 0 };
            let place = if absent > 0 { format!("{absent} à télécharger · {place}") } else { place };
            let filter: Vec<&str> = [(self.only.unread, "non lus"), (self.only.attachment, "avec pièce jointe"), (self.only.flagged, "signalés")].iter().filter(|f| f.0).map(|f| f.1).collect();
            let place = if filter.is_empty() { place } else { format!("filtre : {} · {place}", filter.join(", ")) };
            let subtitle = match self.view {
                View::Inbox | View::Unread => format!("{unread} message{0} non lu{0} · {place}", if unread > 1 { "s" } else { "" }),
                _ => place,
            };
            w.list.set_header(&self.view.title(), &subtitle, tab);
        }
        let empty = match (&self.view, searching) {
            _ if self.accounts.is_empty() => "Ajoute un compte pour commencer",
            _ if self.only.any() => "Aucun message avec ce filtre",
            (_, true) => "Aucun résultat",
            (View::Inbox, _) => "Rien ici, le bureau est propre",
            _ => "Aucun message",
        };
        w.list.set_searching(searching);
        w.list.set_rows(rows, &self.accounts, &self.view, self.account.is_none(), self.sort, empty);
        let offline = self.accounts.iter().any(|a| matches!(self.states.get(&a.id), Some(AccountState::Offline(_))));
        w.list.set_banner(offline.then_some("Hors ligne : les actions seront appliquées à la reconnexion"));
        for b in &w.needs_selection {
            b.set_sensitive(!w.list.selected().is_empty());
        }
    }

    fn set_status(&self, w: &Widgets, link: Option<&str>) {
        let n = self.counts.views.get(&View::Inbox).copied().unwrap_or(0);
        w.status.set_label(&link.map_or_else(|| format!("{n} message{0} non lu{0}   ·   {1}", if n > 1 { "s" } else { "" }, updated(self.last_sync)), str::to_owned));
    }

    // --- Sélection et lecture ----------------------------------------------

    fn selection(&mut self, w: &mut Widgets, ids: &[MessageId]) -> Outcome {
        w.list.set_bulk(ids.len());
        for b in &w.needs_selection {
            b.set_sensitive(!ids.is_empty());
        }
        if w.list.is_selecting() {
            // Cocher n'ouvre pas le message, et ne le marque donc pas comme lu.
            self.open = ids.last().copied();
            w.reader.show_many(ids.len());
            return Ok(());
        }
        match ids {
            [] => {
                self.open = None;
                w.reader.show_none();
            }
            [id] if self.open == Some(*id) && w.reader.root.visible_child_name().as_deref() == Some("message") => {}
            [id] => {
                self.open = Some(*id);
                self.body_error = None;
                w.reader.clear_reply();
                let m = self.store.borrow().message(*id)?;
                let spam = m.folder.role == Some(FolderRole::Spam);
                let trusted = !spam && self.setting(&format!("images:{}", m.row.from.addr.to_lowercase()), "") == "1";
                let unsubscribed = self.store.borrow().setting(&format!("unsubscribed:{}", m.row.from.addr.to_lowercase()))?.and_then(|t| t.parse().ok());
                self.options = Options { images: trusted, unsubscribed, ..Options::default() };
                if !m.row.is_read && !spam {
                    self.store.borrow_mut().apply(&[*id], &Action::SetRead(true))?;
                    self.push();
                    self.refresh(w);
                }
                self.show_open(w)?;
                self.fetch_body(&m);
            }
            many => {
                self.open = many.last().copied();
                w.reader.show_many(many.len());
            }
        }
        Ok(())
    }

    /// Options de lecture d'un message : images de confiance, désinscription déjà demandée.
    fn options_for(&self, m: &MessageDetail) -> Result<Options, epistola_sync::Error> {
        let spam = m.folder.role == Some(FolderRole::Spam);
        let trusted = !spam && self.setting(&format!("images:{}", m.row.from.addr.to_lowercase()), "") == "1";
        let unsubscribed = self.store.borrow().setting(&format!("unsubscribed:{}", m.row.from.addr.to_lowercase()))?.and_then(|t| t.parse().ok());
        Ok(Options { images: trusted, unsubscribed, ..Options::default() })
    }

    fn window_title(m: &MessageDetail) -> String {
        let subject = if m.row.subject.is_empty() { "(sans objet)" } else { &m.row.subject };
        format!("{} — {subject}", m.row.from.display())
    }

    fn logo(&self, m: &MessageDetail) -> Option<gtk::gdk::Texture> {
        (!spoofed(m)).then(|| self.logos.get(m.row.from.domain())).flatten()
    }

    /// Affiche le message sélectionné dans le panneau de droite.
    fn show_open(&mut self, w: &mut Widgets) -> Outcome {
        if w.list.selected().len() > 1 {
            return Ok(());
        }
        if let Some(m) = self.detail()? {
            let thread = self.store.borrow().thread(&m)?;
            let players = match self.setting("players", "auto").as_str() {
                "never" => None,
                mode => Some(mode == "auto"),
            };
            let logo = self.logo(&m);
            // Un message usurpé ou écrit ici ne dit rien de la société nommée.
            let received = !matches!(m.folder.role, Some(FolderRole::Sent | FolderRole::Drafts));
            w.reader.breaches = if received && !spoofed(&m) { self.breaches.of_sender(m.row.from.domain()) } else { Vec::new() };
            w.reader.safety = self.store.borrow().safety(m.row.id)?;
            w.reader.show(&m, &thread, self.options, players, logo.as_ref(), self.body_error.as_deref());
        }
        Ok(())
    }

    /// Ouvre le message dans une fenêtre indépendante, ou ramène celle qui l'affiche déjà.
    fn open_window(&mut self, w: &mut Widgets, root: &adw::ApplicationWindow, id: MessageId) -> Outcome {
        if let Some(win) = self.windows.values().find(|win| win.id == id) {
            win.window.present();
            return Ok(());
        }
        let m = self.message(id)?;
        if m.folder.role == Some(FolderRole::Drafts) {
            return self.resume_draft(root, &m);
        }
        let key = self.window_seq;
        self.window_seq += 1;
        let (tx, rx) = relm4::channel::<Msg>();
        let app_sender = self.sender.clone();
        // Chaque geste de la fenêtre revient à l'application, avec sa clé.
        relm4::spawn_local(async move {
            while let Some(msg) = rx.recv().await {
                app_sender.emit(Msg::Window(key, Box::new(msg)));
            }
        });
        let subject = if m.row.subject.is_empty() { "(sans objet)" } else { &m.row.subject };
        let application = root.application().expect("application GTK");
        let mut win = MessageWindow::new(&application, key, id, subject, &tx, &self.sender);
        win.options = self.options_for(&m)?;
        let title = Self::window_title(&m);
        win.window.set_title(Some(&title));
        win.title.set_label(subject);
        win.title.set_tooltip_text(Some(subject));
        self.windows.insert(key, win);
        self.render_window(key)?;
        if let Some(win) = self.windows.get(&key) {
            win.window.present();
        }
        self.fetch_body(&m);
        // Le clic dans la liste marque aussi le message comme lu.
        let spam = m.folder.role == Some(FolderRole::Spam);
        if !m.row.is_read && !spam && self.store.borrow().message(id).is_ok_and(|x| !x.row.is_read) {
            self.store.borrow_mut().apply(&[id], &Action::SetRead(true))?;
            self.push();
            self.refresh(w);
        }
        Ok(())
    }

    /// Redessine une fenêtre de lecture à partir de la base.
    fn render_window(&mut self, key: i64) -> Outcome {
        let Some(win) = self.windows.get(&key) else { return Ok(()) };
        let (id, options, error) = (win.id, win.options, win.body_error.clone());
        let m = self.message(id)?;
        let thread = self.store.borrow().thread(&m)?;
        let players = match self.setting("players", "auto").as_str() {
            "never" => None,
            mode => Some(mode == "auto"),
        };
        let logo = self.logo(&m);
        let received = !matches!(m.folder.role, Some(FolderRole::Sent | FolderRole::Drafts));
        let breaches = if received && !spoofed(&m) { self.breaches.of_sender(m.row.from.domain()) } else { Vec::new() };
        let safety = self.store.borrow().safety(m.row.id)?;
        let antivirus = self.antivirus;
        let title = Self::window_title(&m);
        let subject = if m.row.subject.is_empty() { "(sans objet)" } else { m.row.subject.as_str() };
        let menu = crate::reader::header_menu(&m, options);
        let Some(win) = self.windows.get_mut(&key) else { return Ok(()) };
        win.title.set_label(subject);
        win.title.set_tooltip_text(Some(subject));
        win.window.set_title(Some(&title));
        win.menu.set_menu_model(Some(&menu));
        win.reader.antivirus = antivirus;
        win.reader.breaches = breaches;
        win.reader.safety = safety;
        win.reader.show(&m, &thread, options, players, logo.as_ref(), error.as_deref());
        Ok(())
    }

    fn refresh_all_windows(&mut self) -> Outcome {
        let keys: Vec<i64> = self.windows.keys().copied().collect();
        for key in keys {
            self.render_window(key)?;
        }
        Ok(())
    }

    fn refresh_windows(&mut self, ids: &[MessageId]) -> Outcome {
        let keys: Vec<i64> = self.windows.iter().filter(|(_, win)| ids.contains(&win.id)).map(|(key, _)| *key).collect();
        for key in keys {
            let Some(id) = self.windows.get(&key).map(|win| win.id) else { continue };
            if self.store.borrow().message(id).is_ok() {
                self.render_window(key)?;
            } else if let Some(win) = self.windows.remove(&key) {
                win.window.close();
            }
        }
        Ok(())
    }

    /// Seules les fenêtres qui attendaient le logo de leur expéditeur sont réaffichées.
    fn refresh_logo_windows(&mut self) -> Outcome {
        let keys: Vec<i64> = self.windows.iter().filter(|(_, win)| !win.reader.has_logo).map(|(key, _)| *key).collect();
        for key in keys {
            let Some(id) = self.windows.get(&key).map(|win| win.id) else { continue };
            let m = self.message(id)?;
            if self.logo(&m).is_some() {
                self.render_window(key)?;
            }
        }
        Ok(())
    }

    fn fetch_body(&mut self, m: &MessageDetail) {
        if m.body_state != "cached" {
            match &self.engine {
                Some(e) => e.fetch_body(m.row.account_id, m.row.id),
                None => self.sender.emit(Msg::Sync(SyncEvent::BodyFailed(m.row.id, "Synchronisation indisponible".into()))),
            }
        }
    }

    fn preferences(&mut self, root: &adw::ApplicationWindow, page: Option<&str>) {
        self.antivirus_row = Some(dialogs::preferences(root, &self.store, page, self.antivirus, &self.sender));
        self.sender.emit(Msg::Rescan);
    }

    fn antivirus_changed(&mut self, w: &mut Widgets, state: Antivirus) -> Outcome {
        if self.antivirus != state {
            self.antivirus = state;
            w.reader.antivirus = state;
            if let Some(update) = &self.antivirus_row {
                update(state);
            }
            self.show_files(w)?;
            let keys: Vec<i64> = self.windows.keys().copied().collect();
            for key in keys {
                let Some(id) = self.windows.get(&key).map(|win| win.id) else { continue };
                let Some(m) = self.message(id).ok().filter(|m| m.body_state == "cached") else { continue };
                let safety = self.store.borrow().safety(id)?;
                if let Some(win) = self.windows.get_mut(&key) {
                    win.reader.antivirus = state;
                    win.reader.safety = safety;
                    win.reader.show_files(&m, win.options);
                }
            }
        }
        Ok(())
    }

    fn show_files(&mut self, w: &mut Widgets) -> Outcome {
        if w.list.selected().len() <= 1 && let Some(m) = self.detail()?.filter(|m| m.body_state == "cached") {
            w.reader.safety = self.store.borrow().safety(m.row.id)?;
            w.reader.show_files(&m, self.options);
        }
        Ok(())
    }

    /// L'antivirus vient de finir un message : seules ses pièces jointes changent.
    fn refresh_scanned_windows(&mut self, id: MessageId) -> Outcome {
        let safety = self.store.borrow().safety(id)?;
        let Some(m) = self.message(id).ok().filter(|m| m.body_state == "cached") else { return Ok(()) };
        for win in self.windows.values_mut().filter(|win| win.id == id) {
            win.reader.safety = safety.clone();
            win.reader.show_files(&m, win.options);
        }
        Ok(())
    }

    /// Première de ces pièces jointes que l'antivirus n'a pas encore vue.
    fn unscanned(&self, id: MessageId, parts: &[usize]) -> Result<Option<usize>, epistola_sync::Error> {
        let Antivirus::Ready(d) = self.antivirus else { return Ok(None) };
        let safety = self.store.borrow().safety(id)?;
        let fresh = |p: usize| safety.iter().find(|s| s.part == p).and_then(|s| s.scan.as_ref()).is_some_and(|s| s.signatures >= d.version);
        Ok(parts.iter().copied().find(|p| !self.demo && !fresh(*p) && !self.cleared.contains(&(id, *p))))
    }

    /// Attend le verdict, puis reprend le geste. Sans réponse de l'antivirus, le geste continue.
    fn scan_first(&self, w: &Widgets, id: MessageId, part: usize, then: Msg) {
        self.toast(w, "Analyse du fichier avant de continuer…");
        let s = self.sender.clone();
        let store = self.store.borrow().reopen();
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || epistola_sync::scan_message(&store?, id)).await;
            if !matches!(done, Ok(Ok(()))) {
                s.emit(Msg::Toast("L'antivirus ne répond pas, ce fichier n'est pas analysé".into()));
            }
            s.emit(Msg::Sync(SyncEvent::Scanned(id)));
            // Une seule tentative : un verdict, ou l'accord donné ici, évite de tourner en rond.
            s.emit(if matches!(done, Ok(Ok(()))) { then } else { Msg::Cleared(id, part, Box::new(then)) });
        });
    }

    /// Vrai si le geste peut continuer. Sinon l'analyse est lancée, ou la question posée.
    fn allowed(&mut self, w: &Widgets, root: &adw::ApplicationWindow, id: MessageId, part: usize, open: bool, then: Msg) -> Result<bool, epistola_sync::Error> {
        if self.unscanned(id, &[part])?.is_some() {
            self.scan_first(w, id, part, then);
            return Ok(false);
        }
        let safety = self.store.borrow().safety(id)?.into_iter().find(|s| s.part == part).unwrap_or_default();
        let accepted = self.cleared.remove(&(id, part));
        let ask = |title: &str, body: &str, action: &str| {
            dialogs::confirm(root, title, body, action, &self.sender, move || Msg::Cleared(id, part, Box::new(then.clone())));
        };
        if let Some(virus) = safety.threat().filter(|_| !accepted) {
            ask("Ouvrir un fichier infecté ?", &format!("ClamAV y a reconnu {virus}. Continue seulement si tu es certain que c'est une fausse alerte."), "Ouvrir quand même");
            return Ok(false);
        }
        if open && !accepted && !safety.warnings.is_empty() {
            ask("Ouvrir ce fichier ?", &format!("{}.\n\nOuvre-le seulement si tu attendais ce fichier de cet expéditeur.", safety.warnings.join(".\n")), "Ouvrir");
            return Ok(false);
        }
        Ok(true)
    }

    fn attachment(&self, id: MessageId, part: usize) -> Result<(String, Vec<u8>), epistola_sync::Error> {
        let missing = || epistola_sync::Error::Refused("Cette pièce jointe n'est pas disponible".into());
        let m = self.message(id)?;
        let a = m.attachments.iter().find(|a| a.part == part).ok_or_else(missing)?;
        let raw = std::fs::read(m.eml_path.as_ref().ok_or_else(missing)?)?;
        Ok((mime::safe_filename(&a.filename), mime::attachment_bytes(&raw, part).ok_or_else(missing)?))
    }

    // --- Fenêtres de lecture indépendantes ---------------------------------

    fn window_allowed(&mut self, win: &MessageWindow, key: i64, id: MessageId, part: usize, open: bool, then: Msg) -> Result<bool, epistola_sync::Error> {
        if self.unscanned(id, &[part])?.is_some() {
            self.window_scan_first(win, key, id, part, then);
            return Ok(false);
        }
        let safety = self.store.borrow().safety(id)?.into_iter().find(|s| s.part == part).unwrap_or_default();
        let accepted = self.cleared.remove(&(id, part));
        let ask = |title: &str, body: &str, action: &str| {
            dialogs::confirm(&win.window, title, body, action, &win.sender, move || Msg::Cleared(id, part, Box::new(then.clone())));
        };
        if let Some(virus) = safety.threat().filter(|_| !accepted) {
            ask("Ouvrir un fichier infecté ?", &format!("ClamAV y a reconnu {virus}. Continue seulement si tu es certain que c'est une fausse alerte."), "Ouvrir quand même");
            return Ok(false);
        }
        if open && !accepted && !safety.warnings.is_empty() {
            ask("Ouvrir ce fichier ?", &format!("{}.\n\nOuvre-le seulement si tu attendais ce fichier de cet expéditeur.", safety.warnings.join(".\n")), "Ouvrir");
            return Ok(false);
        }
        Ok(true)
    }

    fn window_scan_first(&self, win: &MessageWindow, key: i64, id: MessageId, part: usize, then: Msg) {
        win.toast("Analyse du fichier avant de continuer…");
        let s = self.sender.clone();
        let sender = win.sender.clone();
        let store = self.store.borrow().reopen();
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || epistola_sync::scan_message(&store?, id)).await;
            if !matches!(done, Ok(Ok(()))) {
                sender.emit(Msg::Toast("L'antivirus ne répond pas, ce fichier n'est pas analysé".into()));
            }
            s.emit(Msg::Sync(SyncEvent::Scanned(id)));
            sender.emit(if matches!(done, Ok(Ok(()))) { then } else { Msg::Cleared(id, part, Box::new(then)) });
        });
        let _ = key;
    }

    fn window_send(&mut self, win: &MessageWindow, account: AccountId, draft: Draft, mut draft_id: Option<String>, at: Option<i64>) -> Outcome {
        let undo: i64 = self.setting("undo_send", "5").parse().unwrap_or(5);
        let delay = at.map_or(undo, |t| (t - now()).max(undo));
        let pending = epistola_sync::queue_send(&mut self.store.borrow_mut(), &self.paths.outbox(), account, &draft, draft_id.clone(), delay)?;
        if at.is_some() && let Some(id) = draft_id.take() {
            epistola_sync::discard_draft(&mut self.store.borrow_mut(), account, &id)?;
        }
        self.push();
        let to = draft.to.first().or(draft.cc.first()).or(draft.bcc.first()).map(|a| format_addresses(std::slice::from_ref(a))).unwrap_or_default();
        let text = at.map_or_else(|| format!("Message pour {to} en cours d'envoi"), |t| format!("Message pour {to} programmé : {}", text::full_time(t, now())));
        let delay = if at.is_some() { 8 } else { delay };
        self.queue_refresh();
        if delay > 0 {
            let toast = adw::Toast::builder().title(glib::markup_escape_text(&text)).button_label("Annuler").timeout(delay as u32).build();
            let s = self.sender.clone();
            let draft = Box::new(draft);
            toast.connect_button_clicked(move |_| s.emit(Msg::UndoSend { pending, account, draft: draft.clone(), draft_id: draft_id.clone() }));
            win.toasts.add_toast(toast);
        } else {
            win.toast(&text);
        }
        Ok(())
    }

    fn window_act(&mut self, w: &mut Widgets, win: &mut MessageWindow, act: Act) -> Result<bool, epistola_sync::Error> {
        let id = win.id;
        let m = self.message(id)?;
        let (action, text, close) = match act {
            Act::Archive => (Action::Move(Target::Archive), "Message archivé".to_owned(), true),
            Act::Trash => (Action::Move(Target::Trash), "Message mis à la corbeille".to_owned(), true),
            Act::Spam => (Action::Move(Target::Spam), "Message classé en Pourriel".to_owned(), true),
            Act::Quarantine => (Action::Move(Target::Spam), "Message mis en quarantaine".to_owned(), true),
            Act::NotSpam => (Action::Move(Target::Inbox), "Message remis en réception".to_owned(), true),
            Act::MoveTo(folder) => (Action::Move(Target::Folder(folder)), "Message déplacé".to_owned(), true),
            Act::Snooze(t) => (Action::Snooze(t), t.map_or("Rappel annulé".into(), |t| format!("Rappel {}", text::full_time(t, now()))), false),
            Act::ToggleFlag => (Action::SetFlagged(!m.row.is_flagged), String::new(), false),
            Act::ToggleRead => (Action::SetRead(!m.row.is_read), String::new(), false),
            Act::Label(name) => {
                let add = !m.labels.contains(&name);
                (Action::Label { name: name.clone(), add }, format!("Étiquette {name} {}", if add { "ajoutée" } else { "retirée" }), false)
            }
            Act::ToggleVip => {
                self.store.borrow().set_vip(&m.row.from.addr, !m.row.is_vip)?;
                win.toast(&format!("{} {}", m.row.from.display(), if m.row.is_vip { "retiré des VIP" } else { "ajouté aux VIP" }));
                self.refresh(w);
                win.dirty = true;
                return Ok(true);
            }
            Act::DeleteForever => {
                dialogs::confirm(&win.window, "Supprimer définitivement ?", "Cette suppression ne peut pas être annulée, ni ici ni sur le serveur.", "Supprimer", &win.sender, move || {
                    Msg::Act(Act::DeleteForeverConfirmed)
                });
                return Ok(true);
            }
            Act::DeleteForeverConfirmed => (Action::DeleteForever, String::new(), true),
            Act::Classify(category, mailbox, always) => {
                self.store.borrow_mut().classify_manually(id, category, mailbox)?;
                let from = m.row.from.addr.clone();
                if always {
                    self.store.borrow_mut().learn_sender(&from, category, mailbox)?;
                } else {
                    let toast = adw::Toast::builder()
                        .title(glib::markup_escape_text(&format!("Toujours classer {from} en {} ?", category.label())))
                        .button_label("Oui")
                        .timeout(10)
                        .build();
                    let s = self.sender.clone();
                    toast.connect_button_clicked(move |_| s.emit(Msg::Learn(from.clone(), category, mailbox)));
                    win.toasts.add_toast(toast);
                }
                self.push();
                self.refresh(w);
                return Ok(false);
            }
        };
        let undo = self.store.borrow_mut().apply(&[id], &action)?;
        self.push();
        self.refresh(w);
        if close {
            if !text.is_empty() && !undo.is_empty() {
                self.toast_undo(w, &text, Msg::Undo(undo));
            }
            return Ok(false);
        }
        if !text.is_empty() && !undo.is_empty() {
            let t = adw::Toast::builder().title(glib::markup_escape_text(&text)).button_label("Annuler").timeout(5).build();
            let s = self.sender.clone();
            t.connect_button_clicked(move |_| s.emit(Msg::Undo(undo.clone())));
            win.toasts.add_toast(t);
        }
        win.dirty = true;
        Ok(true)
    }

    fn window_message(&mut self, w: &mut Widgets, root: &adw::ApplicationWindow, key: i64, win: &mut MessageWindow, msg: Msg) -> Result<bool, epistola_sync::Error> {
        let id = win.id;
        match msg {
            Msg::Reading(change) => {
                change(&mut win.options);
                win.dirty = true;
            }
            Msg::AlwaysImages => {
                let m = self.message(id)?;
                self.store.borrow().set_setting(&format!("images:{}", m.row.from.addr.to_lowercase()), "1")?;
                win.options.images = true;
                win.dirty = true;
            }
            Msg::RetryBody => {
                let m = self.message(id)?;
                win.body_error = None;
                self.store.borrow().set_body_state(m.row.id, "none")?;
                win.dirty = true;
                self.fetch_body(&m);
            }
            Msg::ShowSource => {
                if let Some(path) = self.message(id)?.eml_path {
                    dialogs::source(&win.window, &std::fs::read(path)?);
                }
            }
            Msg::Preview(part) => {
                win.options.preview = if win.options.preview == Some(part) { None } else { Some(part) };
                win.dirty = true;
            }
            Msg::OpenAttachment(_, part) => {
                if !self.window_allowed(win, key, id, part, true, Msg::OpenAttachment(id, part))? {
                    return Ok(true);
                }
                let (name, data) = self.attachment(id, part)?;
                if danger::is_program(&name) {
                    win.toast("Ce type de fichier peut exécuter un programme : enregistre-le si tu es sûr de sa source");
                    return Ok(true);
                }
                let dir = self.paths.cache.join("ouverts").join(format!("{id}-{part}"));
                std::fs::create_dir_all(&dir)?;
                let file = dir.join(name);
                std::fs::write(&file, data)?;
                let s = win.sender.clone();
                gtk::FileLauncher::new(Some(&gio::File::for_path(file))).launch(Some(&win.window), gio::Cancellable::NONE, move |r| {
                    if let Err(e) = r {
                        s.emit(Msg::Toast(format!("Ouverture impossible : {e}")));
                    }
                });
            }
            Msg::SaveAttachment(_, part) => {
                if !self.window_allowed(win, key, id, part, false, Msg::SaveAttachment(id, part))? {
                    return Ok(true);
                }
                let (name, data) = self.attachment(id, part)?;
                let s = win.sender.clone();
                gtk::FileDialog::builder().title("Enregistrer la pièce jointe").initial_name(name).build().save(Some(&win.window), gio::Cancellable::NONE, move |r| {
                    if let Some(path) = r.ok().and_then(|f| f.path()) {
                        s.emit(Msg::Toast(match std::fs::write(&path, &data) {
                            Ok(()) => "Pièce jointe enregistrée".into(),
                            Err(e) => format!("Enregistrement impossible : {e}"),
                        }));
                    }
                });
            }
            Msg::SaveAll(_) => {
                let parts: Vec<usize> = self.message(id)?.attachments.iter().filter(|a| !a.is_inline && a.mime_type != "text/calendar").map(|a| a.part).collect();
                if let Some(part) = self.unscanned(id, &parts)? {
                    self.window_scan_first(win, key, id, part, Msg::SaveAll(id));
                    return Ok(true);
                }
                let threats: Vec<usize> = self.store.borrow().safety(id)?.iter().filter(|s| s.threat().is_some()).map(|s| s.part).collect();
                let (blocked, parts): (Vec<_>, Vec<_>) = parts.into_iter().partition(|p| threats.contains(p));
                parts.iter().for_each(|p| {
                    self.cleared.remove(&(id, *p));
                });
                if !blocked.is_empty() {
                    win.toast("Les fichiers infectés ne seront pas enregistrés");
                }
                if parts.is_empty() {
                    return Ok(true);
                }
                let all = parts.into_iter().map(|p| self.attachment(id, p)).collect::<Result<Vec<_>, _>>()?;
                let s = win.sender.clone();
                files::save_all(&win.window, all, move |text| s.emit(Msg::Toast(text)));
            }
            Msg::Cleared(_, part, then) => {
                self.cleared.insert((id, part));
                win.sender.emit(*then);
            }
            Msg::Unsubscribe => {
                let m = self.message(id)?;
                if let Some(way) = crate::reader::unsubscribe_way(&m) {
                    let who = m.row.from.display();
                    let text = match &way {
                        Way::OneClick(_) => format!("Epistola envoie la demande au site de {who}. Rien d'autre à faire."),
                        Way::Mail { to, .. } => format!("Epistola envoie un mail de désinscription à {to}, depuis ton adresse."),
                        Way::Page(_) => format!("{who} demande de confirmer sur sa page, qui va s'ouvrir dans ton navigateur."),
                    };
                    dialogs::confirm(&win.window, "Se désinscrire ?", &text, if matches!(way, Way::Page(_)) { "Ouvrir la page" } else { "Se désinscrire" }, &win.sender, move || Msg::UnsubscribeBy(id, way.clone()));
                }
            }
            Msg::UnsubscribeBy(_, way) => self.unsubscribe(&win.window, id, way)?,
            Msg::OpenLink(uri) => self.open_link(&win.window, &uri),
            Msg::HoverLink(_) => {}
            Msg::Reply(kind) => {
                let m = self.message(id)?;
                let d = self.reply_draft(&m, kind)?;
                self.compose(&win.window, m.row.account_id, d, None, From::New)?;
            }
            Msg::ExpandReply => {
                let m = self.message(id)?;
                let mut d = self.reply_draft(&m, ReplyKind::Sender)?;
                d.body = format!("{}{}", win.reader.reply.text(), d.body);
                win.reader.clear_reply();
                self.compose(&win.window, m.row.account_id, d, None, From::Text)?;
            }
            Msg::QuickReply(text) => {
                let m = self.message(id)?;
                let mut d = self.reply_draft(&m, ReplyKind::Sender)?;
                d.body = format!("{text}{}", d.body);
                self.sign(m.row.account_id, &mut d)?;
                self.window_send(win, m.row.account_id, d, None, None)?;
                win.reader.clear_reply();
            }
            Msg::Act(act) => return self.window_act(w, win, act),
            Msg::PickCategory => {
                let from = Some(self.message(id)?.row.from.addr);
                dialogs::classify(&win.window, from, &win.sender);
            }
            Msg::PickFolder => {
                let account = self.message(id)?.row.account_id;
                dialogs::choose(&win.window, "Déplacer vers…", dialogs::move_targets(&self.store.borrow(), account), None, &win.sender);
            }
            Msg::PickLabel => {
                let m = self.message(id)?;
                let names = self.store.borrow().label_names(Some(m.row.account_id))?;
                let items = names
                    .into_iter()
                    .map(|n| (if m.labels.contains(&n) { format!("✓ {n}") } else { n.clone() }, Msg::Act(Act::Label(n))))
                    .collect();
                dialogs::choose(&win.window, "Étiqueter…", items, Some(|n| Msg::Act(Act::Label(n))), &win.sender);
            }
            Msg::PickReminder => dialogs::snooze(&win.window, &win.sender),
            Msg::Toast(text) => win.toast(&text),
            Msg::New => self.compose(&win.window, self.default_account(), Draft::default(), None, From::New)?,
            Msg::Security => self.preferences(root, Some("security")),
            Msg::Signatures => {
                root.present();
                self.preferences(root, Some("signatures"));
            }
            other => self.sender.emit(other),
        }
        Ok(true)
    }

    // --- Gestes ------------------------------------------------------------

    fn act(&mut self, w: &mut Widgets, root: &adw::ApplicationWindow, ids: Vec<MessageId>, act: Act) -> Outcome {
        if ids.is_empty() {
            return Ok(());
        }
        let rows: Vec<_> = ids.iter().filter_map(|id| w.list.row(*id)).cloned().collect();
        let n = ids.len();
        let plural = |one: &str, many: &str| if n == 1 { one.to_owned() } else { format!("{n} {many}") };
        let (action, text) = match act {
            Act::Archive => (Action::Move(Target::Archive), plural("Message archivé", "messages archivés")),
            Act::Trash => (Action::Move(Target::Trash), plural("Message mis à la corbeille", "messages mis à la corbeille")),
            Act::Spam => (Action::Move(Target::Spam), plural("Message classé en Pourriel", "messages classés en Pourriel")),
            Act::Quarantine => (Action::Move(Target::Spam), plural("Message mis en quarantaine", "messages mis en quarantaine")),
            Act::NotSpam => (Action::Move(Target::Inbox), plural("Message remis en réception", "messages remis en réception")),
            Act::MoveTo(f) => (Action::Move(Target::Folder(f)), plural("Message déplacé", "messages déplacés")),
            Act::Snooze(t) => (
                Action::Snooze(t),
                t.map_or("Rappel annulé".into(), |t| format!("Rappel {}", text::full_time(t, now()))),
            ),
            // Tout le lot prend le même état : signalé si l'un ne l'est pas.
            Act::ToggleFlag => (Action::SetFlagged(rows.iter().any(|r| !r.is_flagged)), String::new()),
            Act::ToggleRead => (Action::SetRead(rows.iter().any(|r| !r.is_read)), String::new()),
            Act::Label(name) => {
                let add = {
                    let s = self.store.borrow();
                    ids.iter().any(|id| s.message(*id).is_ok_and(|m| !m.labels.contains(&name)))
                };
                (Action::Label { name: name.clone(), add }, format!("Étiquette {name} {}", if add { "ajoutée" } else { "retirée" }))
            }
            Act::Classify(c, mailbox, always) => return self.classify(w, &ids, c, mailbox, always),
            Act::ToggleVip => {
                for r in &rows {
                    self.store.borrow().set_vip(&r.from.addr, !r.is_vip)?;
                }
                if let [r] = rows.as_slice() {
                    self.toast(w, &format!("{} {}", r.from.display(), if r.is_vip { "retiré des VIP" } else { "ajouté aux VIP" }));
                }
                self.refresh(w);
                return Ok(());
            }
            Act::DeleteForever => {
                let ids = ids.clone();
                dialogs::confirm(root, "Supprimer définitivement ?", "Cette suppression ne peut pas être annulée, ni ici ni sur le serveur.", "Supprimer", &self.sender, move || {
                    Msg::ActOn(ids.clone(), Act::DeleteForeverConfirmed)
                });
                return Ok(());
            }
            Act::DeleteForeverConfirmed => (Action::DeleteForever, String::new()),
        };

        let next = w.list.neighbour(&ids);
        let undo = self.store.borrow_mut().apply(&ids, &action)?;
        self.push();
        self.refresh(w);
        if !text.is_empty() && !undo.is_empty() {
            self.toast_undo(w, &text, Msg::Undo(undo));
        }
        if w.list.is_selecting() {
            self.sender.emit(Msg::Selecting(false));
            return Ok(());
        }
        let was_open = self.open.is_some_and(|o| ids.contains(&o));
        if was_open {
            if ids.iter().all(|id| w.list.row(*id).is_none()) {
                let next: Vec<_> = next.into_iter().collect();
                self.open = None;
                w.list.select(&next);
                self.selection(w, &next)?;
            } else {
                self.show_open(w)?;
            }
        }
        self.refresh_windows(&ids)?;
        Ok(())
    }

    fn dropped(&mut self, w: &mut Widgets, root: &adw::ApplicationWindow, ids: Vec<MessageId>, view: View) -> Outcome {
        let act = match view {
            View::Inbox => Act::NotSpam,
            View::Archive => Act::Archive,
            View::Trash => Act::Trash,
            View::Spam => Act::Spam,
            View::Flagged if ids.iter().any(|id| w.list.row(*id).is_some_and(|r| !r.is_flagged)) => Act::ToggleFlag,
            View::ToKeep => return self.drop_on_label(w, root, ids, LABEL_KEEP.into()),
            View::Label(name) => return self.drop_on_label(w, root, ids, name),
            _ => return Ok(()),
        };
        self.act(w, root, ids, act)
    }

    /// Un dossier du serveur reçoit le message ; une simple étiquette s'y ajoute.
    fn drop_on_label(&mut self, w: &mut Widgets, root: &adw::ApplicationWindow, ids: Vec<MessageId>, name: String) -> Outcome {
        let mut by_account: HashMap<AccountId, Vec<MessageId>> = HashMap::new();
        for id in ids {
            if let Some(r) = w.list.row(id) {
                by_account.entry(r.account_id).or_default().push(id);
            }
        }
        for (account, mut ids) in by_account {
            let gmail = self.accounts.iter().any(|a| a.id == account && a.is_gmail);
            let folder = self.store.borrow().label_folder(account, &name)?.filter(|_| !gmail);
            let act = match folder {
                Some(f) => Act::MoveTo(f.id),
                None => {
                    // Lâcher ajoute toujours, sans jamais retirer.
                    ids.retain(|id| self.store.borrow().message(*id).is_ok_and(|m| !m.labels.contains(&name)));
                    Act::Label(name.clone())
                }
            };
            self.act(w, root, ids, act)?;
        }
        Ok(())
    }

    fn classify(&mut self, w: &mut Widgets, ids: &[MessageId], category: Category, mailbox: Option<SmartMailbox>, always: bool) -> Outcome {
        for id in ids {
            self.store.borrow_mut().classify_manually(*id, category, mailbox)?;
        }
        // La règle n'est retenue qu'avec un accord explicite.
        if let [id] = ids {
            let from = self.store.borrow().message(*id)?.row.from.addr;
            if always {
                self.store.borrow_mut().learn_sender(&from, category, mailbox)?;
                self.toast(w, &format!("Les mails de {from} iront dans {}", category.label()));
                self.navigate(w);
                return Ok(());
            }
            let toast = adw::Toast::builder()
                .title(glib::markup_escape_text(&format!("Toujours classer {from} en {} ?", category.label())))
                .button_label("Oui")
                .timeout(10)
                .build();
            let s = self.sender.clone();
            toast.connect_button_clicked(move |_| s.emit(Msg::Learn(from.clone(), category, mailbox)));
            w.toasts.add_toast(toast);
        }
        self.navigate(w);
        Ok(())
    }

    fn push(&self) {
        if let Some(e) = &self.engine {
            e.push();
        }
    }

    // --- Écriture ----------------------------------------------------------

    fn default_account(&self) -> AccountId {
        self.account.or(self.accounts.first().map(|a| a.id)).unwrap_or(0)
    }

    fn reply_draft(&self, m: &MessageDetail, kind: ReplyKind) -> Result<Draft, epistola_sync::Error> {
        let raw = m.eml_path.as_ref().and_then(|p| std::fs::read(p).ok());
        let original = Original {
            message_id: m.message_id.clone(),
            references: m.references.clone(),
            from: m.row.from.clone(),
            reply_to: raw.as_deref().map(|r| mime::parse_headers(r).reply_to).unwrap_or_default(),
            to: m.row.to.clone(),
            cc: m.cc.clone(),
            subject: m.row.subject.clone(),
            date: m.row.date,
            text: m.text.clone().unwrap_or_else(|| m.row.snippet.clone()),
        };
        let own: Vec<String> = self.accounts.iter().map(|a| a.address.clone()).collect();
        let mut d = reply(&original, kind, &own, now());
        if kind == ReplyKind::Forward
            && let Some(raw) = raw {
                for a in m.attachments.iter().filter(|a| !a.is_inline) {
                    let dir = self.paths.cache.join("transferts").join(format!("{}-{}", m.row.id, a.part));
                    std::fs::create_dir_all(&dir)?;
                    let file = dir.join(mime::safe_filename(&a.filename));
                    std::fs::write(&file, mime::attachment_bytes(&raw, a.part).unwrap_or_default())?;
                    d.attachments.push(file);
                }
            }
        Ok(d)
    }

    fn compose(&self, root: &impl IsA<gtk::Window>, account: AccountId, mut draft: Draft, draft_id: Option<String>, from: From) -> Outcome {
        if self.accounts.is_empty() {
            return Err(epistola_sync::Error::Refused("Ajoute d'abord un compte".into()));
        }
        if matches!(from, From::New | From::Text) {
            self.sign(account, &mut draft)?;
        }
        let unsaved = matches!(from, From::Text | From::Unsent);
        compose::open(root, &self.store, self.paths.outbox(), &self.sender, compose::Start { account, draft, draft_id, unsaved });
        Ok(())
    }

    fn sign(&self, account: AccountId, draft: &mut Draft) -> Outcome {
        if let Some(s) = self.store.borrow().default_signature(account)? {
            draft.body = signature::replace(&draft.body, Some(&s.body));
        }
        Ok(())
    }

    fn resume_draft(&self, root: &impl IsA<gtk::Window>, m: &MessageDetail) -> Outcome {
        let (draft, id) = epistola_sync::read_draft(&self.store.borrow(), m.row.id, &self.paths.cache)?;
        self.compose(root, m.row.account_id, draft, id, From::Saved)
    }

    fn send(&mut self, w: &mut Widgets, account: AccountId, draft: Draft, mut draft_id: Option<String>, at: Option<i64>) -> Outcome {
        let undo: i64 = self.setting("undo_send", "5").parse().unwrap_or(5);
        let delay = at.map_or(undo, |t| (t - now()).max(undo));
        let pending = epistola_sync::queue_send(&mut self.store.borrow_mut(), &self.paths.outbox(), account, &draft, draft_id.clone(), delay)?;
        if at.is_some() && let Some(id) = draft_id.take() {
            // Le message programmé remplace son brouillon, qui pourrait sinon partir une seconde fois.
            epistola_sync::discard_draft(&mut self.store.borrow_mut(), account, &id)?;
        }
        self.push();
        let to = draft.to.first().or(draft.cc.first()).or(draft.bcc.first()).map(|a| format_addresses(std::slice::from_ref(a))).unwrap_or_default();
        let text = at.map_or_else(|| format!("Message pour {to} en cours d'envoi"), |t| format!("Message pour {to} programmé : {}", text::full_time(t, now())));
        let delay = if at.is_some() { 8 } else { delay };
        self.queue_refresh();
        if delay > 0 {
            let toast = adw::Toast::builder().title(glib::markup_escape_text(&text)).button_label("Annuler").timeout(delay as u32).build();
            let s = self.sender.clone();
            let draft = Box::new(draft);
            toast.connect_button_clicked(move |_| s.emit(Msg::UndoSend { pending, account, draft: draft.clone(), draft_id: draft_id.clone() }));
            w.toasts.add_toast(toast);
        } else {
            self.toast(w, &text);
        }
        Ok(())
    }

    // --- Retours -----------------------------------------------------------

    fn sync_event(&mut self, w: &mut Widgets, event: SyncEvent) -> Outcome {
        match event {
            SyncEvent::State(id, state) => {
                if state == AccountState::Connected {
                    self.last_sync = Some(now());
                }
                let offline = |s: Option<&AccountState>| matches!(s, Some(AccountState::Offline(_)));
                let changed = offline(self.states.get(&id)) != offline(Some(&state));
                self.states.insert(id, state);
                w.sidebar.set_status(&self.accounts, &self.states, self.last_sync);
                self.set_status(w, None);
                if changed {
                    self.queue_refresh();
                }
            }
            SyncEvent::Changed => self.queue_refresh(),
            SyncEvent::NewMail(ids) => {
                self.notify(&ids, "Nouveau message");
                self.queue_refresh();
            }
            SyncEvent::BodyReady(id) => {
                self.sender.emit(Msg::Rescan);
                if self.open == Some(id) {
                    self.show_open(w)?;
                }
                self.refresh_windows(&[id])?;
                self.queue_refresh();
            }
            SyncEvent::BodyFailed(id, e) => {
                if self.open == Some(id) {
                    self.body_error = Some(e.clone());
                    self.show_open(w)?;
                }
                for win in self.windows.values_mut().filter(|win| win.id == id) {
                    win.body_error = Some(e.clone());
                }
                self.refresh_windows(&[id])?;
            }
            SyncEvent::Antivirus(state) => self.antivirus_changed(w, state)?,
            SyncEvent::Scanned(id) => {
                if self.open == Some(id) {
                    self.show_files(w)?;
                }
                self.refresh_scanned_windows(id)?;
            }
            SyncEvent::Threat(id, name) => {
                let from = self.store.borrow().message(id)?.row.from;
                self.toast(w, &format!("Menace détectée dans un mail de {} : {name}", from.display()));
                self.refresh_windows(&[id])?;
                self.queue_refresh();
            }
            SyncEvent::ActionFailed(e) => self.toast(w, &e),
        }
        Ok(())
    }

    fn notify(&mut self, ids: &[MessageId], title: &str) {
        let mode = self.setting("notify", "all");
        if mode == "none" {
            return;
        }
        let store = self.store.borrow();
        let rows: Vec<_> = ids
            .iter()
            .filter_map(|id| store.message(*id).ok())
            .map(|m| m.row)
            .filter(|r| title == "Rappel" || mode == "all" || r.is_vip || r.category == Some(Category::Primary))
            .collect();
        drop(store);
        let app = relm4::main_application();
        if rows.len() > 3 {
            let n = gio::Notification::new(&format!("{} nouveaux messages", rows.len()));
            let mut senders: Vec<&str> = Vec::new();
            for r in &rows {
                if !senders.contains(&r.from.display()) {
                    senders.push(r.from.display());
                }
            }
            let more = senders.len().saturating_sub(4);
            senders.truncate(4);
            n.set_body(Some(&(senders.join(", ") + &if more > 0 { format!(" et {more} autre{}", if more > 1 { "s" } else { "" }) } else { String::new() })));
            app.send_notification(Some("new-mail"), &n);
            return;
        }
        for r in rows {
            let n = gio::Notification::new(&if title == "Rappel" { format!("Rappel : {}", r.from.display()) } else { r.from.display().to_owned() });
            let subject = if r.subject.is_empty() { "(sans objet)" } else { &r.subject };
            n.set_body(Some(&if r.snippet.is_empty() { subject.to_owned() } else { format!("{subject}\n{}", r.snippet) }));
            n.set_default_action_and_target_value("app.open-message", Some(&r.id.to_variant()));
            app.send_notification(Some(&format!("mail-{}", r.id)), &n);
            self.notified.push(r.id);
        }
    }

    /// Badge de l'icône, et notifications des messages lus entre-temps, ici ou ailleurs.
    fn update_desktop(&mut self) {
        if self.demo {
            return;
        }
        let store = self.store.borrow();
        crate::badge::show(store.count(None, &View::Inbox, true).unwrap_or(0));
        let app = relm4::main_application();
        self.notified.retain(|id| {
            let waiting = store.message(*id).is_ok_and(|m| !m.row.is_read);
            if !waiting {
                app.withdraw_notification(&format!("mail-{id}"));
            }
            waiting
        });
    }

    fn toast(&self, w: &Widgets, text: &str) {
        w.toasts.add_toast(adw::Toast::new(&glib::markup_escape_text(text)));
    }

    fn toast_undo(&self, w: &Widgets, text: &str, undo: Msg) {
        let t = adw::Toast::builder().title(glib::markup_escape_text(text)).button_label("Annuler").timeout(5).build();
        let s = self.sender.clone();
        t.connect_button_clicked(move |_| s.emit(undo.clone()));
        w.toasts.add_toast(t);
    }

    fn apply_density(&self, w: &Widgets) {
        if self.setting("density", "comfortable") == "compact" {
            w.list.root.add_css_class("ep-compact");
            w.list.set_density(true);
        } else {
            w.list.set_density(false);
            w.list.root.remove_css_class("ep-compact");
        }
    }

    fn unsubscribe(&mut self, root: &impl IsA<gtk::Window>, id: MessageId, way: Way) -> Outcome {
        if self.demo {
            self.sender.emit(Msg::Unsubscribed(id));
            return Ok(());
        }
        match way {
            Way::OneClick(url) => {
                let s = self.sender.clone();
                glib::spawn_future_local(async move {
                    s.emit(match one_click(&url).await {
                        Ok(()) => Msg::Unsubscribed(id),
                        Err(e) => Msg::Toast(format!("Désinscription refusée par le site : {e}")),
                    });
                });
            }
            Way::Mail { to, subject, body } => {
                let account = self.store.borrow().message(id)?.row.account_id;
                let draft = Draft { to: vec![Address::new(None, &to)], subject, body, ..Default::default() };
                epistola_sync::queue_send(&mut self.store.borrow_mut(), &self.paths.outbox(), account, &draft, None, 0)?;
                self.push();
                self.sender.emit(Msg::Unsubscribed(id));
            }
            Way::Page(url) => self.open_link(root, &url),
        }
        Ok(())
    }

    fn open_link(&self, root: &impl IsA<gtk::Window>, uri: &str) {
        let scheme = uri.split(':').next().unwrap_or("").to_ascii_lowercase();
        if scheme == "mailto" {
            let to = uri[7..].split('?').next().unwrap_or("");
            let to = glib::Uri::unescape_string(to, None::<&str>).map(|s| s.to_string()).unwrap_or_default();
            let draft = Draft { to: epistola_core::compose::parse_addresses(&to).unwrap_or_default(), ..Default::default() };
            if let Err(e) = self.compose(root, self.default_account(), draft, None, From::New) {
                self.sender.emit(Msg::Toast(e.to_string()));
            }
            return;
        }
        // Un mail ne doit pouvoir lancer ni fichier local ni autre application.
        if !matches!(scheme.as_str(), "http" | "https") {
            return self.sender.emit(Msg::Toast("Lien d'un type inhabituel, non ouvert".into()));
        }
        let s = self.sender.clone();
        gtk::UriLauncher::new(uri).launch(Some(root), gio::Cancellable::NONE, move |r| {
            if let Err(e) = r {
                s.emit(Msg::Toast(format!("Ouverture impossible : {e}")));
            }
        });
    }
}

/// Demande de désinscription de la RFC 8058, sans cookie ni redirection.
async fn one_click(url: &str) -> Result<(), String> {
    use webkit6::soup::{self, prelude::*};
    let session = soup::Session::builder().timeout(20).user_agent("Mozilla/5.0").build();
    let message = soup::Message::new("POST", url).map_err(|e| e.to_string())?;
    message.set_flags(soup::MessageFlags::NO_REDIRECT);
    message.set_request_body_from_bytes(Some("application/x-www-form-urlencoded"), Some(&glib::Bytes::from_static(ONE_CLICK.as_bytes())));
    session.send_and_read_future(&message, glib::Priority::DEFAULT).await.map_err(|e| e.to_string())?;
    match message.status_code() {
        200..=299 => Ok(()),
        n => Err(format!("erreur {n}")),
    }
}

// --- Construction de la fenêtre ---------------------------------------------

fn build(root: &adw::ApplicationWindow, s: &Sender<Msg>, list_width: i32, app: &App) -> Widgets {
    let bar = gtk::Box::builder().css_classes(["ep-toolbar"]).build();
    let brand = gtk::Box::builder().spacing(10).valign(gtk::Align::Center).margin_end(26).build();
    brand.append(&gtk::Image::builder().icon_name(APP_ID).pixel_size(46).build());
    let name = label("Epistola", &["serif", "ep-brand"]);
    brand.append(&name);
    bar.append(&brand);

    type Tool = (&'static str, &'static str, &'static str, Msg, bool);
    let groups: [Vec<Tool>; 3] = [
        vec![
            ("Boîtes", "sidebar-show-symbolic", "Afficher ou masquer la colonne (F9)", Msg::ToggleSidebar, false),
            ("Relever", "view-refresh-symbolic", "Relever le courrier (F5)", Msg::SyncNow, false),
            ("Nouveau", "document-edit-symbolic", "Nouveau message (Ctrl+N)", Msg::New, false),
        ],
        vec![
            ("Supprimer", "user-trash-symbolic", "Mettre à la corbeille (Suppr)", Msg::Act(Act::Trash), true),
            ("Archiver", "epistola-archive-symbolic", "Archiver (E)", Msg::Act(Act::Archive), true),
            ("Indésirable", "dialog-warning-symbolic", "Classer en Pourriel", Msg::Act(Act::Spam), true),
            ("Déplacer", "epistola-move-symbolic", "Déplacer vers un dossier (M)", Msg::PickFolder, true),
            ("Lu / non lu", "epistola-unread-symbolic", "Marquer lu ou non lu (U)", Msg::Act(Act::ToggleRead), true),
        ],
        vec![
            ("Répondre", "mail-reply-sender-symbolic", "Répondre (Ctrl+R)", Msg::Reply(ReplyKind::Sender), true),
            ("À tous", "mail-reply-all-symbolic", "Répondre à tous (Ctrl+Maj+R)", Msg::Reply(ReplyKind::All), true),
            ("Transférer", "mail-forward-symbolic", "Transférer (Ctrl+L)", Msg::Reply(ReplyKind::Forward), true),
            ("Signaler", "epistola-flag-symbolic", "Signaler (F)", Msg::Act(Act::ToggleFlag), true),
            ("Rappeler", "alarm-symbolic", "Rappeler plus tard (S)", Msg::PickReminder, true),
        ],
    ];
    let mut needs_selection = Vec::new();
    let mut tools = Vec::new();
    for (i, group) in groups.into_iter().enumerate() {
        if i > 0 {
            bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        }
        for (text, icon, tip, msg, selection) in group {
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content.append(&gtk::Image::from_icon_name(icon));
            content.append(&gtk::Label::new(Some(text)));
            let b = gtk::Button::builder().css_classes(["ep-tool"]).child(&content).tooltip_text(tip).valign(gtk::Align::Center).build();
            b.update_property(&[gtk::accessible::Property::Label(text)]);
            on_click(&b, s, move || msg.clone());
            bar.append(&b);
            if selection {
                needs_selection.push(b.clone());
            }
            tools.push(b);
        }
    }
    bar.append(&gtk::Box::builder().hexpand(true).build());
    let search = gtk::SearchEntry::builder().placeholder_text("Rechercher").css_classes(["ep-search"]).valign(gtk::Align::Center).width_request(250).search_delay(180).tooltip_text("from: subject: is:unread has:attachment before: larger: -exclu (a OR b)").build();
    let s2 = s.clone();
    search.connect_search_changed(move |e| s2.emit(Msg::Search(e.text().into())));
    let s2 = s.clone();
    search.connect_stop_search(move |_| s2.emit(Msg::Escape));
    let s2 = s.clone();
    search.connect_activate(move |_| s2.emit(Msg::Step(0)));
    bar.append(&search);
    bar.append(&finder::button(s));
    bar.append(&gtk::WindowControls::builder().side(gtk::PackType::End).margin_start(12).valign(gtk::Align::Center).build());

    let sidebar = Sidebar::new(s);
    let list = MessageList::new(s, app.logos.clone(), app.sort);
    let reader = Reader::new(s);
    let paned = gtk::Paned::builder().start_child(&list.root).end_child(&reader.root).position(list_width).resize_start_child(false).shrink_start_child(false).shrink_end_child(false).build();
    let split = adw::OverlaySplitView::builder().sidebar(&sidebar.root).content(&paned).min_sidebar_width(308.0).max_sidebar_width(308.0).vexpand(true).build();

    let status_bar = gtk::Box::builder().css_classes(["ep-status"]).build();
    let status = ellipsis("", &[]);
    status.set_hexpand(true);
    status_bar.append(&status);
    let hints = ellipsis("Ctrl+N Nouveau · Ctrl+R Répondre · Suppr · E Archiver · F1 Aide", &[]);
    status_bar.append(&hints);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&gtk::WindowHandle::builder().child(&bar).build());
    content.append(&split);
    content.append(&status_bar);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&content));
    root.set_content(Some(&toasts));

    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 1620px").expect("condition constante"));
    narrow.add_setter(&search, "width-request", Some(&180.to_value()));
    narrow.add_setter(&name, "visible", Some(&false.to_value()));
    narrow.add_setter(&paned, "position", Some(&440.to_value()));
    let spare = [tools[9].clone(), tools[11].clone(), tools[12].clone()];
    // Un seul point de rupture est actif à la fois : les deux resserrent la barre.
    root.connect_current_breakpoint_notify(move |w| {
        for b in &tools {
            if w.current_breakpoint().is_some() { b.add_css_class("compact") } else { b.remove_css_class("compact") }
        }
    });
    root.add_breakpoint(narrow);
    let small = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 1180px").expect("condition constante"));
    small.add_setter(&split, "collapsed", Some(&true.to_value()));
    small.add_setter(&search, "width-request", Some(&150.to_value()));
    small.add_setter(&name, "visible", Some(&false.to_value()));
    small.add_setter(&paned, "position", Some(&440.to_value()));
    // Ces gestes restent au clavier, dans le panneau et dans la fenêtre de lecture.
    for b in &spare {
        small.add_setter(b, "visible", Some(&false.to_value()));
    }
    small.add_setter(&hints, "visible", Some(&false.to_value()));
    root.add_breakpoint(small);

    Widgets { toasts, paned, split, sidebar, list, reader, search, status, needs_selection }
}

/// Actions de la fenêtre principale, et de chaque fenêtre de lecture.
pub(crate) fn action_list() -> Vec<(&'static str, Msg, &'static [&'static str])> {
    vec![
        ("new", Msg::New, &["<Ctrl>n"]),
        ("reply", Msg::Reply(ReplyKind::Sender), &["<Ctrl>r"]),
        ("reply-all", Msg::Reply(ReplyKind::All), &["<Ctrl><Shift>r"]),
        ("forward", Msg::Reply(ReplyKind::Forward), &["<Ctrl>l"]),
        ("archive", Msg::Act(Act::Archive), &["<Ctrl><Shift>a"]),
        ("trash", Msg::Act(Act::Trash), &[]),
        ("spam", Msg::Act(Act::Spam), &[]),
        ("not-spam", Msg::Act(Act::NotSpam), &[]),
        ("delete-forever", Msg::Act(Act::DeleteForever), &[]),
        ("flag", Msg::Act(Act::ToggleFlag), &[]),
        ("read", Msg::Act(Act::ToggleRead), &[]),
        ("vip", Msg::Act(Act::ToggleVip), &[]),
        ("snooze-pick", Msg::PickReminder, &[]),
        ("move", Msg::PickFolder, &[]),
        ("label", Msg::PickLabel, &[]),
        ("classify", Msg::PickCategory, &[]),
        ("toggle-text", Msg::Reading(|o| o.force_text ^= true), &[]),
        ("toggle-original", Msg::Reading(|o| o.original ^= true), &[]),
        ("show-source", Msg::ShowSource, &[]),
        ("search", Msg::FocusSearch, &["<Ctrl>k", "<Ctrl>f"]),
        ("sync", Msg::SyncNow, &["F5"]),
        ("sidebar", Msg::ToggleSidebar, &["F9"]),
        ("preferences", Msg::Preferences, &["<Ctrl>comma"]),
        ("shortcuts", Msg::Shortcuts, &["<Ctrl>question"]),
        ("help", Msg::Help, &["F1"]),
        ("about", Msg::About, &[]),
        ("quit", Msg::Quit, &["<Ctrl>q"]),
    ]
}

fn actions(root: &adw::ApplicationWindow, s: &Sender<Msg>) {
    let app = relm4::main_application();
    for (name, msg, accels) in action_list() {
        let a = gio::SimpleAction::new(name, None);
        let (s, window) = (s.clone(), root.downgrade());
        a.connect_activate(move |_, _| {
            // Une fenêtre ouverte depuis un menu rendrait ensuite le clavier à ce menu, déjà fermé.
            let focus = window.upgrade().and_then(|w| gtk::prelude::GtkWindowExt::focus(&w));
            if let Some(owner) = focus.and_then(|f| f.ancestor(gtk::Popover::static_type())).and_then(|p| p.parent()) {
                owner.grab_focus();
            }
            s.emit(msg.clone());
        });
        root.add_action(&a);
        app.set_accels_for_action(&format!("win.{name}"), accels);
    }
    let open = gio::SimpleAction::new("open-message", Some(glib::VariantTy::INT64));
    let s = s.clone();
    open.connect_activate(move |_, id| {
        if let Some(id) = id.and_then(|v| v.get::<i64>()) {
            s.emit(Msg::OpenMessage(id));
        }
    });
    app.add_action(&open);
}

/// Raccourcis à une touche, muets pendant la saisie.
fn keys(root: &adw::ApplicationWindow, s: &Sender<Msg>) {
    let c = gtk::EventControllerKey::new();
    let (s, window) = (s.clone(), root.downgrade());
    c.connect_key_pressed(move |_, key, _, state| {
        use gtk::gdk::{Key, ModifierType as M};
        let Some(window) = window.upgrade() else { return glib::Propagation::Proceed };
        let mods = state & (M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK | M::SUPER_MASK);
        let typing = gtk::prelude::GtkWindowExt::focus(&window).is_some_and(|f| f.is::<gtk::Editable>() || f.is::<gtk::TextView>());
        if typing && key != Key::Escape {
            return glib::Propagation::Proceed;
        }
        let msg = if mods.is_empty() {
            match key {
                Key::j | Key::Down => Msg::Step(1),
                Key::k | Key::Up => Msg::Step(-1),
                Key::Return | Key::KP_Enter => Msg::Activate,
                Key::e => Msg::Act(Act::Archive),
                Key::Delete => Msg::Act(Act::Trash),
                Key::f => Msg::Act(Act::ToggleFlag),
                Key::u => Msg::Act(Act::ToggleRead),
                Key::s => Msg::PickReminder,
                Key::m => Msg::PickFolder,
                Key::l => Msg::PickLabel,
                Key::slash => Msg::FocusSearch,
                Key::Escape => Msg::Escape,
                _ => return glib::Propagation::Proceed,
            }
        } else if mods == M::SHIFT_MASK {
            match key {
                Key::Delete => Msg::Act(Act::DeleteForever),
                // « / » demande Maj sur un clavier français.
                Key::slash => Msg::FocusSearch,
                _ => return glib::Propagation::Proceed,
            }
        } else if mods == M::CONTROL_MASK && key == Key::a {
            Msg::SelectAll
        } else if mods.contains(M::ALT_MASK) {
            // AZERTY : les chiffres du haut arrivent comme « & é " ' ( - è _ ç ».
            let digits = [Key::ampersand, Key::eacute, Key::quotedbl, Key::apostrophe, Key::parenleft, Key::minus, Key::egrave, Key::underscore, Key::ccedilla];
            let n = key.to_unicode().and_then(|c| c.to_digit(10)).map(|n| n as usize).or_else(|| digits.iter().position(|d| *d == key).map(|i| i + 1)).or((key == Key::agrave).then_some(0));
            match n {
                Some(n) => Msg::AccountNumber(n),
                None => return glib::Propagation::Proceed,
            }
        } else {
            return glib::Propagation::Proceed;
        };
        s.emit(msg);
        glib::Propagation::Stop
    });
    root.add_controller(c);
}

#[cfg(test)]
mod unsubscribe_tests {
    use super::*;
    use std::io::{Read, Write};

    /// Répond une fois avec ce statut et rend la requête reçue.
    fn serve(status: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/stop", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0; 1024];
            while !String::from_utf8_lossy(&got).contains(ONE_CLICK) {
                let n = c.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            write!(c, "HTTP/1.1 {status}\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8(got).unwrap()
        });
        (url, t)
    }

    #[test]
    fn one_click_posts_and_never_follows() {
        let context = glib::MainContext::new();
        context.with_thread_default(|| {
            let (url, t) = serve("200 OK");
            context.block_on(one_click(&url)).unwrap();
            let got = t.join().unwrap();
            assert!(got.starts_with("POST /stop") && got.ends_with(ONE_CLICK), "{got}");
            let (url, t) = serve("302 Found");
            assert!(context.block_on(one_click(&url)).is_err());
            t.join().unwrap();
        }).unwrap();
    }
}
