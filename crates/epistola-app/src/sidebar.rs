//! Colonne de gauche : sélecteur de compte intégré, favoris, boîtes, étiquettes.

use crate::app::Msg;
use crate::widgets::*;
use epistola_core::{Account, AccountId, AccountState, View};
use epistola_store::Counts;
use relm4::Sender;
use relm4::gtk::{self, prelude::*};
use std::collections::HashMap;

pub struct Sidebar {
    pub root: gtk::Box,
    accounts: gtk::Box,
    nav: gtk::Box,
    status: gtk::Label,
    retry: gtk::Button,
    rows: Vec<(View, gtk::Button, gtk::Label)>,
    /// Structure affichée : on ne reconstruit que si elle change.
    shape: Vec<(View, String)>,
    account_buttons: Vec<(Option<AccountId>, gtk::Button, gtk::Label)>,
    account_shape: Vec<Account>,
    sender: Sender<Msg>,
}

fn icon(view: &View) -> &'static str {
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
        View::ToKeep | View::Label(_) => "user-bookmarks-symbolic",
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
        root.append(&foot);

        Self {
            root, accounts, nav, status, retry, rows: Vec::new(), shape: Vec::new(),
            account_buttons: Vec::new(), account_shape: Vec::new(), sender: sender.clone(),
        }
    }

    pub fn update(&mut self, accounts: &[Account], active: Option<AccountId>, view: &View, searching: bool, counts: &Counts) {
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
            button.set_tooltip_text(Some(name));
            button.update_property(&[gtk::accessible::Property::Label(&format!("{name}, {n} non lus"))]);
        }

        let mut shape: Vec<(View, String)> = [View::Inbox, View::Vip, View::Flagged, View::Sent, View::Drafts, View::Trash].map(|v| (v, String::new())).into();
        // Présents seulement quand ils servent, pour garder la colonne des maquettes.
        for v in [View::Archive, View::Spam, View::Reminders] {
            if *view == v || counts.views.get(&v).is_some_and(|n| *n > 0) {
                shape.push((v, String::new()));
            }
        }
        shape.push((View::All, String::new()));
        shape.extend([View::Today, View::Unread, View::Parcels, View::Invoices, View::ToKeep].map(|v| (v, String::new())));
        shape.extend(counts.labels.iter().map(|(name, color, _)| (View::Label(name.clone()), color.clone())));
        if shape != self.shape {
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
            let letter = a.display_name.as_deref().unwrap_or(&a.address);
            let avatar = gtk::CenterBox::builder().css_classes(["ep-avatar"]).center_widget(&gtk::Label::new(Some(&initials(letter).chars().take(1).collect::<String>()))).build();
            tint(&avatar, &a.color);
            self.account_button(Some(a.id), &a.short_label, &avatar);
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
        self.accounts.append(&button);
        self.account_buttons.push((id, button, badge));
    }

    fn build_nav(&mut self, shape: Vec<(View, String)>) {
        clear(&self.nav);
        self.rows.clear();
        for (view, color) in &shape {
            match view {
                View::Inbox => self.nav.append(&label("FAVORIS", &["ep-section"])),
                View::Today => self.nav.append(&label("BOÎTES INTELLIGENTES", &["ep-section"])),
                View::Label(_) if !self.rows.iter().any(|(v, ..)| matches!(v, View::Label(_))) => self.nav.append(&label("ÉTIQUETTES", &["ep-section"])),
                _ => {}
            }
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
            self.nav.append(&button);
            self.rows.push((view.clone(), button, count));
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

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}
