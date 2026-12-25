//! Ajout de compte, réglages, choix d'un dossier, d'une étiquette ou d'une date.

use crate::app::{Act, Msg, Shared};
use crate::widgets::*;
use epistola_core::{AuthKind, Category, FolderRole, Security, SmartMailbox};
use epistola_store::{NewAccount, Store};
use epistola_sync::{Secrets, SystemAccount};
use epistola_sync::Antivirus;
use relm4::Sender;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub fn confirm(parent: &impl IsA<gtk::Widget>, title: &str, body: &str, action: &str, sender: &Sender<Msg>, msg: impl Fn() -> Msg + 'static) {
    let d = adw::AlertDialog::new(Some(title), Some(body));
    d.add_responses(&[("cancel", "Annuler"), ("ok", action)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let s = sender.clone();
    d.connect_response(Some("ok"), move |_, _| s.emit(msg()));
    d.present(Some(parent));
}

/// Liste filtrable ; chaque ligne porte le message à émettre.
pub fn choose(parent: &impl IsA<gtk::Widget>, title: &str, items: Vec<(String, Msg)>, create: Option<fn(String) -> Msg>, sender: &Sender<Msg>) {
    let dialog = adw::Dialog::builder().title(title).content_width(400).content_height(460).build();
    let search = gtk::SearchEntry::builder().placeholder_text(if create.is_some() { "Chercher ou créer…" } else { "Chercher…" }).build();
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).valign(gtk::Align::Start).build();
    for (name, _) in &items {
        list.append(&adw::ActionRow::builder().title(glib::markup_escape_text(name)).activatable(true).build());
    }
    let names: Vec<String> = items.iter().map(|(n, _)| epistola_core::text::fold(n)).collect();
    let (s, n) = (search.clone(), names.clone());
    list.set_filter_func(move |row| n.get(row.index() as usize).is_some_and(|n| n.contains(&epistola_core::text::fold(&s.text()))));
    let l = list.clone();
    search.connect_search_changed(move |_| l.invalidate_filter());
    let messages: Rc<Vec<Msg>> = Rc::new(items.into_iter().map(|(_, m)| m).collect());
    let (s, d) = (sender.clone(), dialog.clone());
    list.connect_row_activated(move |_, row| {
        if let Some(m) = messages.get(row.index() as usize) {
            s.emit(m.clone());
        }
        d.close();
    });
    let d = dialog.downgrade();
    search.connect_stop_search(move |_| {
        d.upgrade().iter().for_each(|d| {
            d.close();
        });
    });
    let (s, d, l) = (sender.clone(), dialog.clone(), list.clone());
    search.connect_activate(move |e| {
        let text = e.text().trim().to_owned();
        let wanted = epistola_core::text::fold(&text);
        match (names.iter().position(|n| *n == wanted), create) {
            (Some(i), _) => l.row_at_index(i as i32).iter().for_each(|r| r.emit_activate()),
            (None, Some(make)) if !text.is_empty() => {
                s.emit(make(text));
                d.close();
            }
            _ => {
                if let Some(i) = names.iter().position(|n| n.contains(&wanted)) {
                    l.row_at_index(i as i32).iter().for_each(|r| r.emit_activate());
                }
            }
        }
    });
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(16).margin_end(16).margin_bottom(16).build();
    content.append(&search);
    content.append(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).build());
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
    search.grab_focus();
}

/// `from` : expéditeur dont Epistola peut retenir le classement.
pub fn classify(parent: &impl IsA<gtk::Widget>, from: Option<String>, sender: &Sender<Msg>) {
    let dialog = adw::Dialog::builder().title("Classer en…").content_width(400).build();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(16).margin_start(16).margin_end(16).margin_bottom(16).build();
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let always = adw::SwitchRow::builder().title("S'en souvenir").build();
    let known = [("Transactions, boîte Colis", Category::Transactions, Some(SmartMailbox::Parcels)), ("Transactions, boîte Factures", Category::Transactions, Some(SmartMailbox::Invoices))];
    for (name, category, mailbox) in Category::ALL.iter().map(|&c| (c.label(), c, None)).chain(known) {
        let row = adw::ActionRow::builder().title(name).activatable(true).build();
        let (s, d, a) = (sender.clone(), dialog.downgrade(), always.clone());
        row.connect_activated(move |_| {
            s.emit(Msg::Act(Act::Classify(category, mailbox, a.is_active())));
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
        list.append(&row);
    }
    if let Some(from) = from {
        always.set_subtitle(&glib::markup_escape_text(&format!("Classer de la même façon tous les mails de {from}")));
        let group = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        group.append(&always);
        content.append(&group);
    }
    content.append(&list);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

/// Échéances proposées : ce soir, demain matin, lundi matin.
pub fn reminders() -> Vec<(&'static str, i64)> {
    use chrono::{Datelike, Duration, Local};
    let now = Local::now();
    let at = |days: i64, hour: u32| {
        (now.date_naive() + Duration::days(days)).and_hms_opt(hour, 0, 0).and_then(|d| d.and_local_timezone(Local).earliest()).map(|d| d.timestamp())
    };
    let to_monday = 7 - now.weekday().num_days_from_monday() as i64;
    [("Ce soir (18 h)", at(0, 18)), ("Demain matin (8 h)", at(1, 8)), ("Semaine prochaine (lundi 8 h)", at(to_monday, 8))]
        .into_iter()
        .filter_map(|(n, t)| Some((n, t?)))
        .filter(|(_, t)| *t > now.timestamp())
        .collect()
}

pub fn snooze(parent: &impl IsA<gtk::Widget>, sender: &Sender<Msg>) {
    let s = sender.clone();
    pick_time(parent, "Rappeler", "Rappeler à cette date", reminders(), move |t| s.emit(Msg::Act(Act::Snooze(Some(t)))));
}

/// Quelques échéances toutes prêtes, ou une date et une heure précises.
pub fn pick_time(parent: &impl IsA<gtk::Widget>, title: &str, action: &str, quick: Vec<(&'static str, i64)>, done: impl Fn(i64) + 'static) {
    let done = Rc::new(done);
    let dialog = adw::Dialog::builder().title(title).content_width(360).build();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(14).margin_start(16).margin_end(16).margin_bottom(16).build();
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    for (name, t) in quick {
        let row = adw::ActionRow::builder().title(name).activatable(true).build();
        let (f, d) = (done.clone(), dialog.clone());
        row.connect_activated(move |_| {
            f(t);
            d.close();
        });
        list.append(&row);
    }
    content.append(&list);
    let calendar = gtk::Calendar::new();
    content.append(&calendar);
    let time = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
    let hour = gtk::SpinButton::with_range(0.0, 23.0, 1.0);
    hour.set_value(8.0);
    let minute = gtk::SpinButton::with_range(0.0, 55.0, 5.0);
    for w in [hour.upcast_ref::<gtk::Widget>(), gtk::Label::new(Some("h")).upcast_ref(), minute.upcast_ref()] {
        time.append(w);
    }
    content.append(&time);
    let ok = gtk::Button::builder().label(action).css_classes(["ep-send"]).halign(gtk::Align::Center).build();
    let d = dialog.clone();
    ok.connect_clicked(move |b| {
        let when = chrono::NaiveDate::from_ymd_opt(calendar.year(), calendar.month() as u32 + 1, calendar.day() as u32)
            .and_then(|x| x.and_hms_opt(hour.value() as u32, minute.value() as u32, 0))
            .and_then(|x| x.and_local_timezone(chrono::Local).earliest())
            .map(|x| x.timestamp())
            .filter(|t| *t > epistola_store::now());
        match when {
            Some(t) => {
                done(t);
                d.close();
            }
            None => b.set_label("Choisis une date à venir"),
        }
    });
    content.append(&ok);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

pub fn source(parent: &impl IsA<gtk::Widget>, raw: &[u8]) {
    let dialog = adw::Dialog::builder().title("Source du message").content_width(860).content_height(640).build();
    let text = gtk::TextView::builder().editable(false).monospace(true).wrap_mode(gtk::WrapMode::Char).left_margin(14).right_margin(14).build();
    // Au-delà, l'affichage deviendrait lent pour des pièces jointes encodées.
    text.buffer().set_text(&String::from_utf8_lossy(&raw[..raw.len().min(400_000)]).replace('\0', "\u{fffd}"));
    let view = adw::ToolbarView::builder().content(&gtk::ScrolledWindow::builder().child(&text).vexpand(true).build()).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

/// Ce que partagent les deux façons d'ajouter un compte.
#[derive(Clone)]
struct AddAccount {
    store: Shared,
    secrets: Secrets,
    sender: Sender<Msg>,
    dialog: adw::Dialog,
    error: adw::Banner,
}

impl AddAccount {
    fn fail(&self, message: &str) {
        self.error.set_title(&glib::markup_escape_text(message));
        self.error.set_revealed(true);
    }

    /// Vérifie la connexion puis ajoute. Sans `secret`, le bureau garde les identifiants.
    fn enroll(&self, new: NewAccount, secret: Option<String>, button: &gtk::Button) {
        self.error.set_revealed(false);
        let before = button.label().unwrap_or_default();
        button.set_label("Vérification…");
        // Un seul ajout à la fois, par l'une ou l'autre voie.
        if let Some(content) = self.dialog.child() {
            content.set_sensitive(false);
        }
        let (this, button) = (self.clone(), button.clone());
        glib::spawn_future_local(async move {
            let (candidate, secrets) = (new.clone(), this.secrets.clone());
            let checked = gio::spawn_blocking(move || -> epistola_sync::Result<()> {
                // Compte provisoire en mémoire : rien n'est gardé si la vérification échoue.
                let mut scratch = Store::open_in_memory()?;
                let id = scratch.add_account(&candidate)?;
                let account = scratch.account(id)?;
                let Some(secret) = secret else { return epistola_sync::check_account_blocking(&account, &secrets) };
                let typed = Secrets::Memory(Arc::new(Mutex::new(HashMap::from([(account.secret_ref.clone(), secret.clone())]))));
                epistola_sync::check_account_blocking(&account, &typed)?;
                epistola_sync::runtime()?.block_on(secrets.set(&account.secret_ref, &secret))
            })
            .await
            .unwrap_or_else(|_| Err(epistola_sync::Error::Network("vérification interrompue".into())));
            let result = checked.map_err(|e| e.to_string()).and_then(|()| this.store.borrow_mut().add_account(&new).map_err(|e| e.to_string()));
            match result {
                Ok(_) => {
                    this.sender.emit(Msg::AccountsChanged);
                    this.dialog.close();
                }
                Err(e) => {
                    this.fail(&e);
                    button.set_label(&before);
                    if let Some(content) = this.dialog.child() {
                        content.set_sensitive(true);
                    }
                }
            }
        });
    }

    /// Comptes en ligne du bureau, relus quand la fenêtre redevient active.
    fn system_group(&self, parent: &impl IsA<gtk::Widget>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("Déjà sur ce système").visible(false).build();
        // La démonstration ne touche pas aux vrais comptes.
        if !matches!(self.secrets, Secrets::Keyring) {
            return group;
        }
        if glib::find_program_in_path("gnome-control-center").is_some() {
            let manage = gtk::Button::builder().label("Gérer…").tooltip_text("Ouvrir les Comptes en ligne du système").css_classes(["flat"]).valign(gtk::Align::Center).build();
            let ctx = self.clone();
            manage.connect_clicked(move |_| {
                if let Err(e) = gio::Subprocess::newv(&["gnome-control-center".as_ref(), "online-accounts".as_ref()], gio::SubprocessFlags::NONE) {
                    ctx.fail(&format!("Réglages du système : {e}"));
                }
            });
            group.set_header_suffix(Some(&manage));
        }
        let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::default();
        self.load(&group, &rows);
        if let Some(window) = parent.root().and_downcast::<gtk::Window>() {
            let (ctx, g, r) = (self.clone(), group.clone(), rows.clone());
            let handler = window.connect_is_active_notify(move |w| {
                if w.is_active() {
                    ctx.load(&g, &r);
                }
            });
            let handler = Cell::new(Some(handler));
            self.dialog.connect_closed(move |_| {
                if let Some(h) = handler.take() {
                    window.disconnect(h);
                }
            });
        }
        group
    }

    fn load(&self, group: &adw::PreferencesGroup, rows: &Rc<RefCell<Vec<adw::ActionRow>>>) {
        let (this, group, rows) = (self.clone(), group.clone(), rows.clone());
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(epistola_sync::system_accounts_blocking).await;
            // Relire la liste pendant une vérification effacerait le bouton en cours.
            if this.dialog.child().is_some_and(|c| !c.is_sensitive()) {
                return;
            }
            let found = match found {
                Ok(Ok(Some(f))) => f,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(e)) => return tracing::warn!("{e}"),
            };
            for row in rows.borrow_mut().drain(..) {
                group.remove(&row);
            }
            group.set_description(Some(if found.is_empty() {
                "Aucun compte de messagerie dans les Comptes en ligne du système."
            } else {
                "Epistola s'y connecte sans te redemander ton mot de passe."
            }));
            let known: Vec<String> = this.store.borrow().accounts().unwrap_or_default().into_iter().map(|a| a.address).collect();
            for account in found {
                let row = this.system_row(account, &known);
                group.add(&row);
                rows.borrow_mut().push(row);
            }
            group.set_visible(true);
        });
    }

    fn system_row(&self, found: SystemAccount, known: &[String]) -> adw::ActionRow {
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&found.address)).subtitle(glib::markup_escape_text(&found.provider)).build();
        match found.account {
            Ok(new) if known.contains(&new.address) => row.add_suffix(&label("Déjà ajouté", &["meta"])),
            Ok(new) => {
                let add = gtk::Button::builder().label("Ajouter").valign(gtk::Align::Center).build();
                let ctx = self.clone();
                add.connect_clicked(move |b| ctx.enroll(new.clone(), None, b));
                row.add_suffix(&add);
                row.set_activatable_widget(Some(&add));
            }
            Err(reason) => {
                row.set_subtitle(&glib::markup_escape_text(&format!("{} · {reason}", found.provider)));
            }
        }
        row
    }
}

const SECURITY: [Security; 2] = [Security::Tls, Security::StartTls];

pub fn add_account(parent: &impl IsA<gtk::Widget>, store: &Shared, secrets: &Secrets, sender: &Sender<Msg>) {
    let dialog = adw::Dialog::builder().title("Ajouter un compte").content_width(480).build();
    let page = adw::PreferencesPage::new();
    let error = adw::Banner::new("");
    let ctx = AddAccount { store: store.clone(), secrets: secrets.clone(), sender: sender.clone(), dialog: dialog.clone(), error: error.clone() };
    page.add(&ctx.system_group(parent));
    let main = adw::PreferencesGroup::builder().title("Avec un mot de passe").build();
    let name = adw::EntryRow::builder().title("Ton nom").build();
    let address = adw::EntryRow::builder().title("Adresse mail").input_purpose(gtk::InputPurpose::Email).build();
    let password = adw::PasswordEntryRow::builder().title("Mot de passe").build();
    for w in [name.upcast_ref::<gtk::Widget>(), address.upcast_ref(), password.upcast_ref()] {
        main.add(w);
    }
    page.add(&main);
    let gmail_help = adw::PreferencesGroup::builder().visible(false).build();
    let help = adw::ActionRow::builder()
        .title("Gmail demande un mot de passe d'application")
        .subtitle("Crée-le dans ton compte Google (validation en deux étapes requise), puis colle-le ci-dessus.")
        .activatable(true)
        .build();
    help.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let s = sender.clone();
    help.connect_activated(move |_| s.emit(Msg::OpenLink("https://myaccount.google.com/apppasswords".into())));
    gmail_help.add(&help);
    page.add(&gmail_help);

    let servers = adw::PreferencesGroup::builder().title("Serveurs").description("Proposés d'après l'adresse, à corriger si ton hébergeur en indique d'autres.").build();
    let row = |t: &str| adw::EntryRow::builder().title(t).build();
    let (login, imap, smtp) = (row("Identifiant"), row("Réception (IMAP)"), row("Envoi (SMTP)"));
    let port = |t: &str, v: f64| {
        let r = adw::SpinRow::with_range(1.0, 65535.0, 1.0);
        r.set_title(t);
        r.set_value(v);
        r
    };
    let (imap_port, smtp_port) = (port("Port IMAP", 993.0), port("Port SMTP", 465.0));
    let security = |t: &str| adw::ComboRow::builder().title(t).model(&gtk::StringList::new(&["TLS", "STARTTLS"])).build();
    let (imap_security, smtp_security) = (security("Chiffrement IMAP"), security("Chiffrement SMTP"));
    for w in [login.upcast_ref::<gtk::Widget>(), imap.upcast_ref(), imap_port.upcast_ref(), imap_security.upcast_ref(), smtp.upcast_ref(), smtp_port.upcast_ref(), smtp_security.upcast_ref()] {
        servers.add(w);
    }
    page.add(&servers);
    // Les ports usuels suivent le chiffrement choisi.
    for (combo, port, tls, starttls) in [(&imap_security, &imap_port, 993.0, 143.0), (&smtp_security, &smtp_port, 465.0, 587.0)] {
        let port = port.clone();
        combo.connect_selected_notify(move |c| port.set_value(if c.selected() == 0 { tls } else { starttls }));
    }

    let add = gtk::Button::builder().label("Vérifier et ajouter").css_classes(["ep-send"]).halign(gtk::Align::Center).margin_top(8).margin_bottom(16).build();
    let gmail = Rc::new(Cell::new(false));
    {
        let (login, imap, smtp, gmail, gmail_help) = (login.clone(), imap.clone(), smtp.clone(), gmail.clone(), gmail_help.clone());
        address.connect_changed(move |a| {
            let text = a.text().trim().to_lowercase();
            login.set_text(&text);
            let domain = text.split_once('@').map_or("", |(_, d)| d);
            gmail.set(matches!(domain, "gmail.com" | "googlemail.com"));
            gmail_help.set_visible(gmail.get());
            if gmail.get() {
                imap.set_text("imap.gmail.com");
                smtp.set_text("smtp.gmail.com");
            } else if domain.contains('.') {
                imap.set_text(&format!("imap.{domain}"));
                smtp.set_text(&format!("smtp.{domain}"));
            }
        });
    }

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.add_top_bar(&error);
    view.set_content(Some(&page));
    view.add_bottom_bar(&add);
    dialog.set_child(Some(&view));

    add.connect_clicked(move |button| {
        let text = |e: &adw::EntryRow| e.text().trim().to_owned();
        let addr = text(&address).to_lowercase();
        let Some((local, domain)) = addr.split_once('@').filter(|(l, d)| !l.is_empty() && d.contains('.')) else {
            error.set_title("Vérifie l'adresse mail");
            return error.set_revealed(true);
        };
        // Google affiche ce mot de passe par groupes séparés d'espaces.
        let secret = if gmail.get() { password.text().replace(' ', "") } else { password.text().to_string() };
        if secret.is_empty() || text(&imap).is_empty() || text(&smtp).is_empty() {
            error.set_title("Le mot de passe et les deux serveurs sont nécessaires");
            return error.set_revealed(true);
        }
        let label = domain.split('.').next().unwrap_or(local).to_owned();
        let new = NewAccount {
            display_name: Some(text(&name)).filter(|n| !n.is_empty()),
            short_label: label,
            imap: (text(&imap), imap_port.value() as u16, SECURITY[imap_security.selected() as usize % 2]),
            smtp: (text(&smtp), smtp_port.value() as u16, SECURITY[smtp_security.selected() as usize % 2]),
            login: text(&login),
            auth_kind: AuthKind::Password,
            is_gmail: gmail.get(),
            address: addr,
            secret_ref: None,
        };
        ctx.enroll(new, Some(secret), button);
    });
    dialog.present(Some(parent));
}

/// Réglages : une valeur texte par clé, avec sa valeur par défaut.
fn combo(store: &Shared, sender: &Sender<Msg>, title: &str, key: &'static str, options: &'static [(&'static str, &'static str)], default: usize) -> adw::ComboRow {
    let current = store.borrow().setting(key).ok().flatten();
    let names: Vec<&str> = options.iter().map(|(_, n)| *n).collect();
    let row = adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&names)).build();
    row.set_selected(options.iter().position(|(v, _)| current.as_deref() == Some(v)).unwrap_or(default) as u32);
    let (store, sender) = (store.clone(), sender.clone());
    row.connect_selected_notify(move |r| {
        if let Some((v, _)) = options.get(r.selected() as usize) {
            let saved = store.borrow().set_setting(key, v);
            sender.emit(saved.map_or_else(|e| Msg::Toast(e.to_string()), |()| Msg::SettingsChanged));
        }
    });
    row
}

fn remove_row(title: &str, subtitle: &str, tooltip: &str, on_remove: impl Fn() + 'static) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(glib::markup_escape_text(title)).subtitle(glib::markup_escape_text(subtitle)).build();
    let b = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text(tooltip).valign(gtk::Align::Center).css_classes(["flat"]).build();
    let r = row.clone();
    b.connect_clicked(move |_| {
        on_remove();
        r.set_visible(false);
    });
    row.add_suffix(&b);
    row
}

pub fn preferences(parent: &impl IsA<gtk::Widget>, store: &Shared, page_name: Option<&str>, antivirus: Antivirus, sender: &Sender<Msg>) -> AntivirusRow {
    let dialog = adw::PreferencesDialog::builder().title("Réglages").build();
    let page = adw::PreferencesPage::builder().title("Général").icon_name("emblem-system-symbolic").build();

    let accounts = adw::PreferencesGroup::builder().title("Comptes").build();
    for a in store.borrow().accounts().unwrap_or_default() {
        let host = if a.from_system() { format!("Compte du système · {}", a.imap_host) } else { a.imap_host.clone() };
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&a.address)).subtitle(glib::markup_escape_text(&host)).build();
        let b = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Retirer ce compte").valign(gtk::Align::Center).css_classes(["flat"]).build();
        let (s, d, id, addr, system) = (sender.clone(), dialog.clone(), a.id, a.address.clone(), a.from_system());
        b.connect_clicked(move |_| crate::account::remove_account(&d, id, &addr, system, &s));
        row.add_prefix(&crate::avatar::avatar(&a, 32));
        row.set_activatable(true);
        let (s, d) = (sender.clone(), dialog.clone());
        row.connect_activated(move |_| {
            d.close();
            s.emit(Msg::AccountSettings(Some(id)));
        });
        row.add_suffix(&b);
        accounts.add(&row);
    }
    let add = adw::ActionRow::builder().title("Ajouter un compte…").activatable(true).build();
    add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    let (s, d) = (sender.clone(), dialog.clone());
    add.connect_activated(move |_| {
        d.close();
        s.emit(Msg::AddAccount);
    });
    accounts.add(&add);
    page.add(&accounts);

    let look = adw::PreferencesGroup::builder().title("Apparence").build();
    look.add(&combo(store, sender, "Thème", "theme", &[("system", "Système"), ("light", "Clair"), ("dark", "Sombre")], 0));
    look.add(&combo(store, sender, "Densité de la liste", "density", &[("comfortable", "Confortable"), ("compact", "Compacte")], 0));
    page.add(&look);

    let mail = adw::PreferencesGroup::builder().title("Courrier").build();
    mail.add(&combo(store, sender, "Notifications", "notify", &[("all", "Tous les nouveaux mails"), ("primary", "Principale seulement"), ("none", "Aucune")], 0));
    mail.add(&combo(store, sender, "Délai pour annuler un envoi", "undo_send", &[("0", "Désactivé"), ("5", "5 secondes"), ("10", "10 secondes"), ("30", "30 secondes")], 1));
    let background = combo(store, sender, "Quand la fenêtre est fermée", "background", &[("off", "Quitter Epistola"), ("on", "Continuer à relever")], 0);
    background.set_subtitle("Continuer permet d'être prévenu fenêtre fermée. Ctrl+Q quitte vraiment.");
    mail.add(&background);
    let players = combo(store, sender, "Vidéos YouTube et cartes", "players", &[("auto", "Affichées d'office"), ("ask", "Sur demande"), ("never", "Jamais")], 0);
    players.set_subtitle("Les afficher contacte YouTube ou Google");
    mail.add(&players);
    let logos = combo(store, sender, "Logos des expéditeurs", "logos", &[("on", "Affichés"), ("off", "Initiales seulement")], 0);
    logos.set_subtitle("Les afficher contacte le site de l'expéditeur");
    mail.add(&logos);
    let breaches = combo(store, sender, "Fuites de données des sociétés", "breaches", &[("on", "Signalées"), ("off", "Non signalées")], 0);
    breaches.set_subtitle("La liste vient de Have I Been Pwned, sans lui dire qui t'écrit");
    mail.add(&breaches);
    page.add(&mail);
    let more = adw::PreferencesGroup::builder().title("Epistola").build();
    for (title, icon, msg) in [("Aide", "epistola-help-symbolic", Msg::Help), ("Raccourcis clavier", "input-keyboard-symbolic", Msg::Shortcuts), ("À propos et nouveautés", "help-about-symbolic", Msg::About)] {
        let row = adw::ActionRow::builder().title(title).activatable(true).build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        let (s, d) = (sender.clone(), dialog.downgrade());
        row.connect_activated(move |_| {
            d.upgrade().iter().for_each(|d| {
                d.close();
            });
            s.emit(msg.clone());
        });
        more.add(&row);
    }
    page.add(&more);
    dialog.add(&page);
    dialog.add(&crate::account::signatures_page(&dialog, store));

    let sorting = adw::PreferencesPage::builder().title("Classement").icon_name("user-bookmarks-symbolic").build();
    let rules = adw::PreferencesGroup::builder().title("Règles apprises").description("Créées seulement quand tu l'acceptes après avoir reclassé un message.").build();
    let learned = store.borrow().learned_rules().unwrap_or_default();
    if learned.is_empty() {
        rules.add(&adw::ActionRow::builder().title("Aucune règle").build());
    }
    for (pattern, category, count) in learned {
        let (st, s, p) = (store.clone(), sender.clone(), pattern.clone());
        rules.add(&remove_row(&pattern, &format!("{} · {count} mail{}", category.label(), if count > 1 { "s" } else { "" }), "Oublier cette règle", move || {
            let r = st.borrow_mut().forget_rule(&p);
            s.emit(r.map_or_else(|e| Msg::Toast(e.to_string()), |()| Msg::Refresh));
        }));
    }
    sorting.add(&rules);
    let images = adw::PreferencesGroup::builder().title("Images toujours affichées").description("Expéditeurs dont les images distantes sont chargées d'office.").build();
    let allowed = store.borrow().settings_with_prefix("images:").unwrap_or_default();
    if allowed.is_empty() {
        images.add(&adw::ActionRow::builder().title("Aucun expéditeur").build());
    }
    for a in allowed {
        let (st, key) = (store.clone(), format!("images:{a}"));
        images.add(&remove_row(&a, "", "Bloquer de nouveau", move || {
            if let Err(e) = st.borrow().remove_setting(&key) {
                tracing::error!("{e}");
            }
        }));
    }
    sorting.add(&images);
    dialog.add(&sorting);

    let sync = adw::PreferencesPage::builder().title("Synchronisation").icon_name("view-refresh-symbolic").build();
    for a in store.borrow().accounts().unwrap_or_default() {
        let group = adw::PreferencesGroup::builder().title(glib::markup_escape_text(&a.address)).description("Messages présents ici, sur le total du serveur.").build();
        for f in store.borrow().folders(a.id).unwrap_or_default() {
            let row = adw::ActionRow::builder().title(glib::markup_escape_text(&f.display_name)).build();
            let state = match f.server_count {
                Some(n) => format!("{} / {n}", f.total_count),
                None => "pas encore relevé".into(),
            };
            row.add_suffix(&label(&state, &["meta"]));
            group.add(&row);
        }
        sync.add(&group);
    }
    let failed = adw::PreferencesGroup::builder().title("Actions refusées").description("Les déplacements et drapeaux refusés ont été annulés ici ; un envoi peut être relancé.").build();
    let list = store.borrow().failed_actions().unwrap_or_default();
    if list.is_empty() {
        failed.add(&adw::ActionRow::builder().title("Tout est à jour").build());
    }
    for (id, kind, reason) in list {
        let title = match kind.as_str() {
            "send" => "Envoi",
            "append_sent" => "Copie dans Envoyés",
            "save_draft" => "Brouillon",
            "move" | "delete_forever" => "Déplacement",
            "create_folder" | "rename_folder" | "delete_folder" => "Dossier",
            _ => "Drapeau ou étiquette",
        };
        let st = store.clone();
        let row = remove_row(title, &reason, "Abandonner", move || {
            if let Err(e) = st.borrow_mut().dismiss_failed(id) {
                tracing::error!("{e}");
            }
        });
        if matches!(kind.as_str(), "send" | "append_sent" | "save_draft") {
            let b = gtk::Button::builder().label("Réessayer").valign(gtk::Align::Center).build();
            let (st, s, r) = (store.clone(), sender.clone(), row.clone());
            b.connect_clicked(move |_| {
                let done = st.borrow_mut().retry_failed_send(id);
                s.emit(done.map_or_else(|e| Msg::Toast(e.to_string()), |_| Msg::QueueChanged));
                r.set_visible(false);
            });
            row.add_suffix(&b);
        }
        failed.add(&row);
    }
    sync.add(&failed);
    dialog.add(&sync);
    let (security, update) = security_page(store, antivirus, sender);
    dialog.add(&security);
    if let Some(name) = page_name {
        dialog.set_visible_page_name(name);
    }
    dialog.present(Some(parent));
    update
}

pub type AntivirusRow = Box<dyn Fn(Antivirus)>;

const INSTALL: &str = "sudo apt install clamav-daemon";

fn antivirus_state(antivirus: Antivirus) -> (&'static str, String) {
    match antivirus {
        Antivirus::Ready(d) => {
            let date = d.date.and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.format("%d/%m/%Y").to_string());
            let age = if d.is_old() { ". Elles sont trop anciennes : vérifie le service clamav-freshclam." } else { "" };
            ("ClamAV est actif", format!("Définitions {}{age}", date.map_or("de date inconnue".into(), |d| format!("du {d}"))))
        }
        Antivirus::Unknown => ("Recherche de ClamAV…", String::new()),
        Antivirus::Off => ("Analyse désactivée", String::new()),
        Antivirus::Missing => ("ClamAV n'est pas installé", format!("Dans un terminal : {INSTALL}\nIl occupe environ 1,5 Go de mémoire en permanence.")),
        Antivirus::NoDefinitions => ("ClamAV attend ses définitions", "Il les télécharge en quelques minutes après l'installation. Epistola vérifie tout seul.".into()),
        Antivirus::Stopped => ("Le service de ClamAV est arrêté", "Ses définitions sont là, mais il ne tourne pas. Dans un terminal : sudo systemctl start clamav-daemon".into()),
        Antivirus::Unresponsive => ("ClamAV ne répond pas correctement", "Son service tourne, mais l'analyse échoue. Epistola réessaie tout seul.".into()),
        Antivirus::Starting => ("ClamAV démarre…", "Il charge ses définitions, ce qui peut prendre une minute.".into()),
    }
}

/// La page, et de quoi la mettre à jour quand l'antivirus change d'état.
fn security_page(store: &Shared, antivirus: Antivirus, sender: &Sender<Msg>) -> (adw::PreferencesPage, AntivirusRow) {
    let page = adw::PreferencesPage::builder().title("Sécurité").name("security").icon_name("epistola-safe-symbolic").build();
    let group = adw::PreferencesGroup::builder()
        .title("Antivirus")
        .description("ClamAV analyse les pièces jointes sur cet ordinateur, sans rien envoyer ailleurs. Il reconnaît surtout les virus déjà connus.")
        .build();
    let state = adw::ActionRow::builder().subtitle_selectable(true).build();
    let copy = gtk::Button::builder().label("Copier la commande").valign(gtk::Align::Center).build();
    copy.connect_clicked(|b| b.clipboard().set_text(INSTALL));
    state.add_suffix(&copy);
    let start = gtk::Button::builder().label("Démarrer").css_classes(["suggested-action"]).valign(gtk::Align::Center).build();
    on_click(&start, sender, || Msg::StartAntivirus);
    state.add_suffix(&start);
    group.add(&state);
    // La ligne suit l'état du service tant que la fenêtre est ouverte.
    let (row, copy, start) = (state.downgrade(), copy.downgrade(), start.downgrade());
    let update = move |antivirus: Antivirus| {
        if let (Some(row), Some(copy), Some(start)) = (row.upgrade(), copy.upgrade(), start.upgrade()) {
            let (title, detail) = antivirus_state(antivirus);
            row.set_title(title);
            row.set_subtitle(&glib::markup_escape_text(&detail));
            copy.set_visible(antivirus == Antivirus::Missing);
            start.set_visible(antivirus == Antivirus::Stopped && epistola_sync::can_start_antivirus());
        }
    };
    update(antivirus);
    let rescan = |row: adw::ComboRow| {
        let s = sender.clone();
        row.connect_selected_notify(move |_| s.emit(Msg::Rescan));
        row
    };
    group.add(&rescan(combo(store, sender, "Analyser les pièces jointes", "antivirus", &[("on", "Oui"), ("off", "Non")], 0)));
    group.add(&rescan(combo(store, sender, "Taille maximale analysée", "scan_max", &[("10", "10 Mo"), ("25", "25 Mo"), ("50", "50 Mo"), ("100", "100 Mo")], 1)));
    page.add(&group);
    (page, Box::new(update))
}

pub fn shortcuts(parent: &impl IsA<gtk::Widget>) {
    let dialog = adw::Dialog::builder().title("Raccourcis clavier").content_width(520).content_height(600).build();
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).valign(gtk::Align::Start).margin_start(16).margin_end(16).margin_bottom(16).build();
    for (keys, what) in crate::app::SHORTCUTS {
        let row = adw::ActionRow::builder().title(*what).build();
        row.add_suffix(&label(keys, &["meta"]));
        list.append(&row);
    }
    let view = adw::ToolbarView::builder().content(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).build()).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

/// Dossiers où l'on peut déplacer un message.
pub fn move_targets(store: &Store, account: i64) -> Vec<(String, Msg)> {
    store
        .folders(account)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| !matches!(f.role, Some(FolderRole::All | FolderRole::Drafts | FolderRole::Sent)))
        .map(|f| (if f.role == Some(FolderRole::Inbox) { "Boîte de réception".into() } else { f.display_name.clone() }, Msg::Act(Act::MoveTo(f.id))))
        .collect()
}
