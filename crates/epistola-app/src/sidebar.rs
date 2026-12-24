//! Colonne de gauche : sélecteur de compte intégré, favoris, boîtes, étiquettes.

use crate::app::Msg;
use crate::widgets::*;
use epistola_core::{Account, AccountId, AccountState, View};
use epistola_store::Counts;
use relm4::Sender;
use relm4::gtk::{self, gdk, glib, prelude::*};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// Favoris, boîtes intelligentes, étiquettes, autres dossiers ; la couleur ne sert qu'aux étiquettes.
type Shape = [Vec<(View, String)>; 4];

pub struct Sidebar {
    pub root: gtk::Box,
    accounts: gtk::Box,
    nav: gtk::Box,
    status: gtk::Label,
    retry: gtk::Button,
    rows: Vec<(View, gtk::Button, gtk::Label)>,
    /// Structure affichée : on ne reconstruit que si elle change.
    shape: Shape,
    /// « Autres dossiers », repliés au départ.
    others: Option<gtk::ToggleButton>,
    others_open: Rc<Cell<bool>>,
    /// Recherches enregistrées, et leur bouton.
    searches: Vec<(String, String)>,
    search_rows: Vec<(String, gtk::Button)>,
    search_box: gtk::Box,
    scheduled: gtk::Button,
    account_buttons: Vec<(Option<AccountId>, gtk::Button, gtk::Label)>,
    account_shape: Vec<Account>,
    sender: Sender<Msg>,
}

pub fn icon(view: &View) -> &'static str {
    match view {
        View::Inbox => "epistola-inbox-symbolic",
        View::Vip => "starred-symbolic",
        View::Flagged => "epistola-flag-symbolic",
        View::Sent => "mail-send-symbolic",
        View::Drafts => "document-edit-symbolic",
        View::Archive => "epistola-archive-symbolic",
        View::All => "view-list-symbolic",
        View::Trash => "user-trash-symbolic",
        View::Spam => "dialog-warning-symbolic",
        View::Reminders => "alarm-symbolic",
        View::Today => "x-office-calendar-symbolic",
        View::Unread => "mail-unread-symbolic",
        View::Parcels => "package-x-generic-symbolic",
        View::Invoices => "epistola-receipt-symbolic",
        View::Threats => "epistola-threat-symbolic",
        View::ToKeep | View::Label(_) => "epistola-bookmark-symbolic",
    }
}

impl Sidebar {
    pub fn new(sender: &Sender<Msg>) -> Self {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["ep-sidebar"]).build();
        root.append(&gtk::Label::builder().label("COMPTE").xalign(0.0).margin_start(10).css_classes(["ep-section"]).build());
        let accounts = gtk::Box::builder().margin_start(12).margin_end(12).spacing(2).build();
        let scroll = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).child(&accounts).build();
        root.append(&scroll);
        root.append(&gtk::Separator::builder().margin_start(10).margin_end(10).build());
        let nav = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_start(10).margin_end(10).build();
        root.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&nav).build());

        let scheduled = gtk::Button::builder().css_classes(["ep-nav", "ep-scheduled"]).margin_start(10).margin_end(10).visible(false).build();
        on_click(&scheduled, sender, || Msg::Scheduled);
        root.append(&scheduled);
        let foot = gtk::Box::builder().css_classes(["ep-foot"]).build();
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).spacing(2).build();
        let status = label("", &[]);
        status.set_wrap(true);
        let retry = link_button("Réessayer", sender, || Msg::SyncNow);
        retry.set_halign(gtk::Align::Start);
        texts.append(&status);
        texts.append(&retry);
        foot.append(&texts);
        let settings = gtk::Button::builder().css_classes(["flat"]).valign(gtk::Align::Center).tooltip_text("Réglages (Ctrl+,)").build();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.append(&gtk::Image::from_icon_name("emblem-system-symbolic"));
        content.append(&gtk::Label::new(Some("Réglages")));
        settings.set_child(Some(&content));
        on_click(&settings, sender, || Msg::Preferences);
        foot.append(&settings);
        let menu = gtk::gio::Menu::new();
        for (text, action) in [("Aide", "win.help"), ("Raccourcis clavier", "win.shortcuts"), ("À propos d'Epistola", "win.about")] {
            menu.append(Some(text), Some(action));
        }
        let help = gtk::MenuButton::builder().icon_name("epistola-help-symbolic").menu_model(&menu).direction(gtk::ArrowType::Up).valign(gtk::Align::Center).css_classes(["ep-icon"]).tooltip_text("Aide et à propos").build();
        help.update_property(&[gtk::accessible::Property::Label("Aide et à propos")]);
        foot.append(&help);
        root.append(&foot);

        Self {
            root, accounts, nav, status, retry, rows: Vec::new(), shape: Shape::default(), others: None, others_open: Rc::default(),
            searches: Vec::new(), search_rows: Vec::new(), search_box: gtk::Box::new(gtk::Orientation::Vertical, 0), scheduled,
            account_buttons: Vec::new(), account_shape: Vec::new(), sender: sender.clone(),
        }
    }

    pub fn update(&mut self, accounts: &[Account], active: Option<AccountId>, view: &View, search: &str, counts: &Counts, favourites: Option<&[String]>) {
        let searching = !search.is_empty();
        if self.account_shape != accounts || self.account_buttons.is_empty() {
            self.build_accounts(accounts);
        }
        let total: i64 = counts.inbox_by_account.values().sum();
        for (id, button, badge) in &self.account_buttons {
            let n = id.map_or(total, |id| counts.inbox_by_account.get(&id).copied().unwrap_or(0));
            badge.set_visible(n > 0);
            badge.set_label(&if n > 99 { "99+".into() } else { n.to_string() });
            set_class(button, "active", *id == active);
            let name = id.and_then(|id| accounts.iter().find(|a| a.id == id)).map_or("Toutes les boîtes", |a| a.address.as_str());
            button.set_tooltip_text(Some(&format!("{name}\nClic droit : paramètres")));
            button.update_property(&[gtk::accessible::Property::Label(&format!("{name}, {n} non lus"))]);
        }

        let labels = || counts.labels.iter().map(|(name, color, _)| (View::Label(name.clone()), color.clone()));
        let fixed = |v: &View| (v.clone(), String::new());
        // « Menaces » n'apparaît que s'il y en a.
        let threats = *view == View::Threats || counts.views.get(&View::Threats).is_some_and(|n| *n > 0);
        let mut shape: Shape = match favourites {
            None => {
                [View::FOLDERS.iter().map(fixed).collect(), View::SMART.iter().map(fixed).collect(), labels().collect(), Vec::new()]
            }
            Some(keys) => {
                let chosen = |v: &View| *v == View::Inbox || keys.contains(&v.key());
                let all = View::FOLDERS.iter().chain(&View::SMART).map(fixed).chain(labels());
                [
                    all.filter(|(v, _)| chosen(v)).collect(),
                    View::SMART.iter().filter(|v| !chosen(v)).map(fixed).collect(),
                    labels().filter(|(v, _)| !chosen(v)).collect(),
                    View::FOLDERS.iter().filter(|v| !chosen(v)).map(fixed).collect(),
                ]
            }
        };
        if !threats {
            shape.iter_mut().for_each(|part| part.retain(|(v, _)| *v != View::Threats));
        }
        if shape[3].iter().any(|(v, _)| v == view) {
            self.others_open.set(true);
            if let Some(b) = &self.others {
                b.set_active(true);
            }
        }
        if shape != self.shape || self.rows.is_empty() {
            self.build_nav(shape);
        }
        for (v, button, count) in &self.rows {
            let n = match v {
                View::Label(name) => counts.labels.iter().find(|l| l.0 == *name).map_or(0, |l| l.2),
                // Un total d'archives n'appelle aucune action.
                View::Archive => 0,
                v => counts.views.get(v).copied().unwrap_or(0),
            };
            count.set_label(&if n > 0 { n.to_string() } else { String::new() });
            set_class(button, "active", !searching && v == view);
        }
    }

    pub fn set_extras(&mut self, searches: &[(String, String)], current: &str, scheduled: usize) {
        if self.searches != searches || self.search_rows.len() != searches.len() {
            clear(&self.search_box);
            self.search_rows.clear();
            self.searches = searches.to_vec();
            if !searches.is_empty() {
                self.search_box.append(&label("RECHERCHES", &["ep-section"]));
            }
            for (name, query) in searches {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 13);
                row.append(&gtk::Image::from_icon_name("epistola-search-symbolic"));
                let title = ellipsis(name, &[]);
                title.set_hexpand(true);
                row.append(&title);
                let button = gtk::Button::builder().css_classes(["ep-nav"]).child(&row).tooltip_text(format!("{query}\nClic droit : retirer")).build();
                let q = query.clone();
                on_click(&button, &self.sender, move || Msg::RunSearch(q.clone()));
                let (s, n, b) = (self.sender.clone(), name.clone(), button.downgrade());
                crate::account::on_secondary(&button, move || {
                    let Some(b) = b.upgrade() else { return };
                    let remove = gtk::Button::builder().label("Retirer cette recherche").css_classes(["flat"]).build();
                    let popover = gtk::Popover::builder().child(&remove).build();
                    popover.set_parent(&b);
                    let (s, n, p) = (s.clone(), n.clone(), popover.downgrade());
                    remove.connect_clicked(move |_| {
                        if let Some(p) = p.upgrade() {
                            p.popdown();
                        }
                        s.emit(Msg::SaveSearch(n.clone(), None));
                    });
                    popover.connect_closed(|p| {
                        let p = p.clone();
                        glib::idle_add_local_once(move || p.unparent());
                    });
                    popover.popup();
                });
                self.search_box.append(&button);
                self.search_rows.push((query.clone(), button));
            }
        }
        for (query, b) in &self.search_rows {
            set_class(b, "active", query == current);
        }
        self.scheduled.set_visible(scheduled > 0);
        if scheduled > 0 {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 13);
            row.append(&gtk::Image::from_icon_name("epistola-scheduled-symbolic"));
            let name = label("Envois programmés", &[]);
            name.set_hexpand(true);
            row.append(&name);
            row.append(&label(&scheduled.to_string(), &["ep-count"]));
            self.scheduled.set_child(Some(&row));
        }
    }

    pub fn set_status(&self, accounts: &[Account], states: &HashMap<AccountId, AccountState>, last_sync: Option<i64>) {
        let mut problems = Vec::new();
        let (mut connected, mut busy) = (0, false);
        for a in accounts {
            match states.get(&a.id) {
                Some(AccountState::Connected) => connected += 1,
                Some(AccountState::Syncing) => {
                    connected += 1;
                    busy = true;
                }
                Some(AccountState::Offline(_)) => problems.push(format!("{} : hors ligne", a.short_label)),
                Some(AccountState::AuthError(_)) => problems.push(format!("{} : connexion refusée", a.short_label)),
                Some(AccountState::Connecting) => busy = true,
                None => {}
            }
        }
        self.retry.set_visible(!problems.is_empty());
        let tooltip: Vec<String> = accounts
            .iter()
            .filter_map(|a| match states.get(&a.id) {
                Some(AccountState::Offline(e) | AccountState::AuthError(e)) => Some(format!("{} : {e}", a.address)),
                _ => None,
            })
            .collect();
        self.status.set_tooltip_text((!tooltip.is_empty()).then(|| tooltip.join("\n")).as_deref());
        self.status.set_label(&if !problems.is_empty() {
            problems.join("\n")
        } else if accounts.is_empty() {
            "Aucun compte".into()
        } else {
            let first = if busy { "Synchronisation…".to_owned() } else { updated(last_sync) };
            format!("{first}\n{connected} compte{0} connecté{0}", if connected > 1 { "s" } else { "" })
        });
    }

    fn build_accounts(&mut self, accounts: &[Account]) {
        clear(&self.accounts);
        self.account_buttons.clear();
        self.account_shape = accounts.to_vec();
        let all = gtk::Grid::builder().row_spacing(4).column_spacing(4).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
        for i in 0..4 {
            all.attach(&gtk::Box::builder().css_classes(["ep-dot"]).build(), i % 2, i / 2, 1, 1);
        }
        let avatar = gtk::CenterBox::builder().css_classes(["ep-avatar", "ep-all"]).center_widget(&all).build();
        self.account_button(None, "Toutes", &avatar);
        for a in accounts {
            self.account_button(Some(a.id), &a.short_label, &crate::avatar::avatar(a, 44));
        }
        let add = gtk::Button::builder().css_classes(["ep-account"]).tooltip_text("Ajouter un compte").build();
        let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).build();
        content.append(&gtk::Image::builder().icon_name("list-add-symbolic").css_classes(["ep-add"]).halign(gtk::Align::Center).margin_top(11).build());
        content.append(&gtk::Label::new(Some("Ajouter")));
        add.set_child(Some(&content));
        on_click(&add, &self.sender, || Msg::AddAccount);
        self.accounts.append(&add);
    }

    fn account_button(&mut self, id: Option<AccountId>, name: &str, avatar: &gtk::CenterBox) {
        let ring = gtk::Box::builder().css_classes(["ep-ring"]).halign(gtk::Align::Center).build();
        ring.append(avatar);
        let badge = gtk::Label::builder().css_classes(["ep-badge"]).halign(gtk::Align::End).valign(gtk::Align::Start).build();
        let overlay = gtk::Overlay::builder().child(&ring).halign(gtk::Align::Center).build();
        overlay.add_overlay(&badge);
        let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        content.append(&overlay);
        content.append(&gtk::Label::builder().label(name).css_classes(["ep-name"]).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(10).build());
        let button = gtk::Button::builder().css_classes(["ep-account"]).child(&content).build();
        on_click(&button, &self.sender, move || Msg::SelectAccount(id));
        let s = self.sender.clone();
        crate::account::on_secondary(&button, move || s.emit(Msg::AccountSettings(id)));
        self.accounts.append(&button);
        self.account_buttons.push((id, button, badge));
    }

    fn build_nav(&mut self, shape: Shape) {
        clear(&self.nav);
        self.rows.clear();
        self.others = None;
        for (title, views) in ["FAVORIS", "BOÎTES INTELLIGENTES", "ÉTIQUETTES", "AUTRES DOSSIERS"].into_iter().zip(&shape) {
            let labels = title == "ÉTIQUETTES";
            if labels {
                // Les recherches passent avant les étiquettes, qui peuvent être nombreuses.
                self.nav.append(&self.search_box);
            }
            if views.is_empty() && (!labels || self.account_shape.is_empty()) {
                continue;
            }
            let mut to = self.nav.clone();
            if title == "AUTRES DOSSIERS" {
                let head = gtk::ToggleButton::builder().css_classes(["ep-section", "ep-others"]).active(self.others_open.get()).build();
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                content.append(&label(title, &[]));
                content.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
                head.set_child(Some(&content));
                self.nav.append(&head);
                to = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let revealer = gtk::Revealer::builder().child(&to).build();
                head.bind_property("active", &revealer, "reveal-child").sync_create().build();
                let open = self.others_open.clone();
                head.connect_toggled(move |h| open.set(h.is_active()));
                self.nav.append(&revealer);
                self.others = Some(head);
            } else if labels {
                let head = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                let name = label("DOSSIERS ET ÉTIQUETTES", &["ep-section"]);
                name.set_hexpand(true);
                head.append(&name);
                head.append(&icon_button("epistola-new-folder-symbolic", "Nouveau dossier", &self.sender, || Msg::NewFolder));
                head.append(&icon_button("epistola-filters-symbolic", "Gérer les dossiers", &self.sender, || Msg::Folders));
                head.add_css_class("ep-labels-head");
                self.nav.append(&head);
            } else {
                self.nav.append(&label(title, &["ep-section"]));
            }
            for (view, color) in views {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 13);
                if let View::Label(_) = view {
                    let swatch = gtk::Box::builder().css_classes(["ep-swatch"]).valign(gtk::Align::Center).build();
                    tint(&swatch, color);
                    row.append(&swatch);
                } else {
                    row.append(&gtk::Image::from_icon_name(icon(view)));
                }
                let name = ellipsis(&view.title(), &[]);
                name.set_hexpand(true);
                row.append(&name);
                let count = label("", &["ep-count"]);
                row.append(&count);
                let button = gtk::Button::builder().css_classes(["ep-nav"]).child(&row).build();
                let v = view.clone();
                on_click(&button, &self.sender, move || Msg::SelectView(v.clone()));
                if let View::Label(name) = view {
                    let (s, n, b) = (self.sender.clone(), name.clone(), button.downgrade());
                    crate::account::on_secondary(&button, move || {
                        if let Some(b) = b.upgrade() {
                            s.emit(Msg::LabelMenu(b.upcast(), n.clone()));
                        }
                    });
                }
                if !matches!(view, View::Sent | View::Drafts | View::All | View::Reminders | View::Today | View::Unread | View::Parcels | View::Invoices | View::Vip) {
                    let drop = gtk::DropTarget::new(glib::BoxedAnyObject::static_type(), gdk::DragAction::MOVE);
                    let (s, v) = (self.sender.clone(), view.clone());
                    drop.connect_drop(move |_, value, _, _| {
                        let Ok(ids) = value.get::<glib::BoxedAnyObject>().map(|o| o.try_borrow::<Vec<epistola_core::MessageId>>().map(|i| i.clone()).unwrap_or_default()) else { return false };
                        s.emit(Msg::Dropped(ids, v.clone()));
                        true
                    });
                    button.add_controller(drop);
                }
                to.append(&button);
                self.rows.push((view.clone(), button, count));
            }
        }
        self.shape = shape;
    }
}

pub fn updated(last: Option<i64>) -> String {
    match last.map(|t| (epistola_store::now() - t) / 60) {
        None => "Pas encore relevé".into(),
        Some(0) => "Mis à jour à l'instant".into(),
        Some(n) if n < 60 => format!("Mis à jour il y a {n} min"),
        Some(n) => format!("Mis à jour il y a {} h", n / 60),
    }
}
