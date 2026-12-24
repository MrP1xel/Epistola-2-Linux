//! Paramètres d'un compte (clic droit) et signatures.

use crate::app::{Msg, Shared};
use crate::avatar::{self, COLORS, ICONS, IMAGES, avatar};
use crate::dialogs::confirm;
use crate::widgets::*;
use epistola_core::{Account, AccountId, Signature, View};
use relm4::Sender;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gdk, gio, glib};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

struct Editor {
    account: RefCell<Account>,
    store: Shared,
    sender: Sender<Msg>,
    images: PathBuf,
    preview: gtk::Box,
    /// Choix d'image, avec leur valeur, pour montrer celui en cours.
    choices: RefCell<Vec<(Option<String>, gtk::Button)>>,
    colors: RefCell<Vec<(String, gtk::Button)>>,
}

impl Editor {
    fn change(&self, edit: impl FnOnce(&mut Account)) {
        edit(&mut self.account.borrow_mut());
        if let Err(e) = self.store.borrow().customize_account(&self.account.borrow()) {
            self.sender.emit(Msg::Toast(e.to_string()));
        }
        self.sender.emit(Msg::AccountEdited);
        self.show();
    }

    fn show(&self) {
        let a = self.account.borrow();
        clear(&self.preview);
        self.preview.append(&avatar(&a, 84));
        for (value, b) in self.choices.borrow().iter() {
            // Les pastilles proposées suivent la couleur choisie.
            b.set_child(Some(&avatar(&Account { avatar: value.clone(), ..a.clone() }, 40)));
            set_class(b, "active", *value == a.avatar);
        }
        for (color, b) in self.colors.borrow().iter() {
            set_class(b, "active", color.eq_ignore_ascii_case(&a.color));
        }
    }

    fn set_avatar(&self, value: Option<String>) {
        let before = self.account.borrow().avatar.clone();
        if before != value {
            self.change(|a| a.avatar = value);
            avatar::forget(before.as_deref(), &self.images);
        }
    }
}

fn choice(tooltip: &str) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["ep-pick"]).tooltip_text(tooltip).halign(gtk::Align::Center).build();
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b
}

fn grid(columns: u32) -> gtk::FlowBox {
    gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).max_children_per_line(columns).min_children_per_line(6).row_spacing(4).column_spacing(2).homogeneous(true).build()
}

/// `None` : l'ensemble « Toutes », qui n'a que des favoris.
pub fn settings(parent: &impl IsA<gtk::Widget>, store: &Shared, account: Option<Account>, labels: &[String], images: PathBuf, sender: &Sender<Msg>) {
    let title = account.as_ref().map_or("Toutes les boîtes".to_owned(), |a| a.address.clone());
    let dialog = adw::PreferencesDialog::builder().title(title).content_width(560).content_height(720).build();
    let id = account.as_ref().map(|a| a.id);
    if let Some(a) = account {
        dialog.add(&identity(&dialog, store, a, images, sender));
    }
    dialog.add(&favourites(store, id, labels, sender));
    dialog.present(Some(parent));
}

fn identity(dialog: &adw::PreferencesDialog, store: &Shared, account: Account, images: PathBuf, sender: &Sender<Msg>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Compte").icon_name("avatar-default-symbolic").build();
    let id = account.id;
    let from_system = account.from_system();
    let address = account.address.clone();
    let ed = Rc::new(Editor {
        account: RefCell::new(account),
        store: store.clone(),
        sender: sender.clone(),
        images,
        preview: gtk::Box::builder().halign(gtk::Align::Center).build(),
        choices: RefCell::default(),
        colors: RefCell::default(),
    });

    let names = adw::PreferencesGroup::new();
    let picture = adw::PreferencesGroup::new();
    picture.add(&ed.preview);
    page.add(&picture);
    let short = adw::EntryRow::builder().title("Nom du compte").text(&ed.account.borrow().short_label).build();
    let e = ed.clone();
    short.connect_changed(move |r| {
        let text = r.text().trim().to_owned();
        if !text.is_empty() && text != e.account.borrow().short_label {
            e.change(|a| a.short_label = text);
        }
    });
    let full = adw::EntryRow::builder().title("Ton nom, vu par tes destinataires").text(ed.account.borrow().display_name.as_deref().unwrap_or("")).build();
    let e = ed.clone();
    full.connect_changed(move |r| {
        let text = Some(r.text().trim().to_owned()).filter(|t| !t.is_empty());
        if text != e.account.borrow().display_name {
            e.change(|a| a.display_name = text);
        }
    });
    names.add(&short);
    names.add(&full);
    page.add(&names);

    let look = adw::PreferencesGroup::builder().title("Couleur").build();
    let colors = grid(11);
    for c in COLORS {
        let b = choice("Couleur");
        let dot = gtk::Box::builder().css_classes(["ep-color"]).build();
        tint(&dot, c);
        b.set_child(Some(&dot));
        let e = ed.clone();
        b.connect_clicked(move |_| e.change(|a| a.color = (*c).to_owned()));
        colors.append(&b);
        ed.colors.borrow_mut().push(((*c).to_owned(), b));
    }
    look.add(&colors);
    page.add(&look);

    let pictures = adw::PreferencesGroup::builder().title("Image").build();
    let browse = gtk::Button::builder().label("Choisir un fichier…").css_classes(["flat"]).valign(gtk::Align::Center).build();
    pictures.set_header_suffix(Some(&browse));
    let icons = grid(9);
    let add = |to: &gtk::FlowBox, value: Option<String>, name: &str| {
        let b = choice(name);
        let (e, v) = (ed.clone(), value.clone());
        b.connect_clicked(move |_| e.set_avatar(v.clone()));
        to.append(&b);
        ed.choices.borrow_mut().push((value, b));
    };
    add(&icons, None, "Initiale");
    for (key, name) in ICONS {
        add(&icons, Some(format!("icon:{key}")), name);
    }
    for (key, name) in IMAGES {
        add(&icons, Some(format!("image:{key}")), name);
    }
    pictures.add(&icons);
    page.add(&pictures);
    let (e, d) = (ed.clone(), dialog.clone());
    browse.connect_clicked(move |b| {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Images"));
        filter.add_pixbuf_formats();
        let window = b.root().and_downcast::<gtk::Window>();
        let (e, d) = (e.clone(), d.clone());
        gtk::FileDialog::builder().title("Image du compte").default_filter(&filter).build().open(window.as_ref(), gio::Cancellable::NONE, move |r| {
            let Some(path) = r.ok().and_then(|f| f.path()) else { return };
            match avatar::import(&path, &e.images) {
                Ok(p) => e.set_avatar(Some(format!("file:{}", p.display()))),
                Err(err) => d.add_toast(adw::Toast::new(&glib::markup_escape_text(&format!("Image illisible : {err}")))),
            }
        });
    });

    let mail = adw::PreferencesGroup::builder().title("Signature").build();
    mail.add(&signature_choice(store, Some(id), "Signature de ce compte"));
    let manage = adw::ActionRow::builder().title("Gérer les signatures…").activatable(true).build();
    manage.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let (s, d) = (sender.clone(), dialog.clone());
    manage.connect_activated(move |_| {
        d.close();
        s.emit(Msg::Signatures);
    });
    mail.add(&manage);
    page.add(&mail);

    let end = adw::PreferencesGroup::new();
    let remove = adw::ActionRow::builder().title("Retirer ce compte…").activatable(true).css_classes(["error"]).build();
    let (s, d) = (sender.clone(), dialog.clone());
    remove.connect_activated(move |_| remove_account(&d, id, &address, from_system, &s));
    end.add(&remove);
    page.add(&end);
    ed.show();
    page
}

pub fn remove_account(dialog: &adw::PreferencesDialog, id: AccountId, address: &str, from_system: bool, sender: &Sender<Msg>) {
    let body = if from_system {
        "Le courrier local est effacé de cet ordinateur. Le compte reste dans les Comptes en ligne du système, et rien n'est supprimé sur le serveur."
    } else {
        "Le courrier local et le mot de passe enregistré sont effacés de cet ordinateur. Rien n'est supprimé sur le serveur."
    };
    confirm(dialog, &format!("Retirer {address} ?"), body, "Retirer", sender, move || Msg::RemoveAccount(id));
}

/// Favoris de départ, quand rien n'a encore été choisi.
fn usual() -> Vec<String> {
    View::FOLDERS.iter().map(View::key).collect()
}

fn favourites(store: &Shared, account: Option<AccountId>, labels: &[String], sender: &Sender<Msg>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Favoris").icon_name("starred-symbolic").build();
    let chosen = Rc::new(RefCell::new(store.borrow().favourites(account).ok().flatten().unwrap_or_else(usual)));
    let switches: Rc<RefCell<Vec<(String, adw::SwitchRow)>>> = Rc::default();
    let shape = adw::PreferencesGroup::new();
    let shared = adw::SwitchRow::builder().title("Mêmes favoris pour tous les comptes").subtitle("La colonne garde la même forme quand tu changes de compte").active(!store.borrow().separate_favourites().unwrap_or(false)).build();
    shape.add(&shared);
    page.add(&shape);
    let labels: Vec<View> = labels.iter().cloned().map(View::Label).collect();
    let groups: [(&str, &str, &[View]); 3] = [
        ("Dossiers", "Ceux que tu décoches restent accessibles dans « Autres dossiers », en bas de la colonne.", &View::FOLDERS[1..]),
        ("Boîtes intelligentes", "Une fois en favori, la boîte monte dans la section Favoris.", &View::SMART),
        ("Étiquettes", "", &labels),
    ];
    for (title, description, views) in groups {
        if views.is_empty() {
            continue;
        }
        let group = adw::PreferencesGroup::builder().title(title).description(description).build();
        for view in views {
            let key = view.key();
            let row = adw::SwitchRow::builder().title(glib::markup_escape_text(&view.title())).active(chosen.borrow().contains(&key)).build();
            row.add_prefix(&gtk::Image::from_icon_name(crate::sidebar::icon(view)));
            let (store, sender, chosen, k) = (store.clone(), sender.clone(), chosen.clone(), key.clone());
            row.connect_active_notify(move |r| {
                let mut c = chosen.borrow_mut();
                if c.contains(&k) == r.is_active() {
                    return;
                }
                c.retain(|x| *x != k);
                if r.is_active() {
                    c.push(k.clone());
                }
                let saved = store.borrow().set_favourites(account, &c);
                sender.emit(saved.map_or_else(|e| Msg::Toast(e.to_string()), |()| Msg::Refresh));
            });
            group.add(&row);
            switches.borrow_mut().push((key, row));
        }
        page.add(&group);
    }
    let (s, st, all) = (sender.clone(), store.clone(), switches.clone());
    let current = chosen.clone();
    shared.connect_active_notify(move |r| {
        let saved = st.borrow().set_setting("favourites_by_account", if r.is_active() { "0" } else { "1" });
        if let Err(e) = saved {
            return s.emit(Msg::Toast(e.to_string()));
        }
        // Les interrupteurs montrent la liste qui s'applique maintenant, sans l'enregistrer.
        let keys = st.borrow().favourites(account).ok().flatten().unwrap_or_else(usual);
        *current.borrow_mut() = keys.clone();
        for (key, row) in all.borrow().iter() {
            row.set_active(keys.contains(key));
        }
        s.emit(Msg::Refresh);
    });
    let group = adw::PreferencesGroup::new();
    let reset = adw::ActionRow::builder().title("Revenir aux favoris d'origine").activatable(true).build();
    reset.connect_activated(move |_| {
        let usual = usual();
        for (key, row) in switches.borrow().iter() {
            row.set_active(usual.contains(key));
        }
    });
    group.add(&reset);
    page.add(&group);
    page
}

// --- Signatures -------------------------------------------------------------

/// Choix de la signature d'un compte, ou de la globale.
fn signature_choice(store: &Shared, account: Option<AccountId>, title: &str) -> adw::ComboRow {
    let key = account.map_or("signature".to_owned(), |id| format!("signature:{id}"));
    let mut options: Vec<(String, String)> = Vec::new();
    if account.is_some() {
        options.push((String::new(), "Comme la globale".into()));
    }
    options.push(("none".into(), "Aucune".into()));
    options.extend(store.borrow().signatures().unwrap_or_default().into_iter().map(|s| (s.id.to_string(), s.name)));
    let current = store.borrow().setting(&key).ok().flatten().unwrap_or_default();
    let names: Vec<&str> = options.iter().map(|(_, n)| n.as_str()).collect();
    let row = adw::ComboRow::builder().title(glib::markup_escape_text(title)).model(&gtk::StringList::new(&names)).build();
    row.set_selected(options.iter().position(|(v, _)| *v == current).unwrap_or(0) as u32);
    let store = store.clone();
    row.connect_selected_notify(move |r| {
        let Some((value, _)) = options.get(r.selected() as usize) else { return };
        let saved = if value.is_empty() { store.borrow().remove_setting(&key) } else { store.borrow().set_setting(&key, value) };
        if let Err(e) = saved {
            tracing::error!("{e}");
        }
    });
    row
}

/// Page « Signatures » des réglages ; se redessine après chaque changement.
pub fn signatures_page(dialog: &adw::PreferencesDialog, store: &Shared) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title("Signatures").name("signatures").icon_name("document-edit-symbolic").build();
    fill_signatures(&page, dialog, store, &Rc::default());
    page
}

fn fill_signatures(page: &adw::PreferencesPage, dialog: &adw::PreferencesDialog, store: &Shared, shown: &Rc<RefCell<Vec<adw::PreferencesGroup>>>) {
    for g in shown.borrow_mut().drain(..) {
        page.remove(&g);
    }
    let again: Rc<dyn Fn()> = {
        let (p, d, s, g) = (page.downgrade(), dialog.downgrade(), store.clone(), shown.clone());
        Rc::new(move || {
            if let (Some(p), Some(d)) = (p.upgrade(), d.upgrade()) {
                fill_signatures(&p, &d, &s, &g);
            }
        })
    };
    let list = adw::PreferencesGroup::builder().title("Mes signatures").description("Ajoutées sous ton texte. Tu peux en changer dans chaque message.").build();
    let add = gtk::Button::builder().label("Nouvelle…").css_classes(["flat"]).valign(gtk::Align::Center).build();
    let (d, s, a) = (dialog.clone(), store.clone(), again.clone());
    add.connect_clicked(move |_| edit_signature(&d, &s, None, a.clone()));
    list.set_header_suffix(Some(&add));
    let signatures = store.borrow().signatures().unwrap_or_default();
    if signatures.is_empty() {
        list.add(&adw::ActionRow::builder().title("Aucune signature").build());
    }
    for sig in signatures {
        let first = sig.body.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_owned();
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&sig.name)).subtitle(glib::markup_escape_text(&first)).activatable(true).build();
        let remove = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Supprimer cette signature").valign(gtk::Align::Center).css_classes(["flat"]).build();
        let (s, a, id) = (store.clone(), again.clone(), sig.id);
        remove.connect_clicked(move |_| {
            if let Err(e) = s.borrow_mut().delete_signature(id) {
                tracing::error!("{e}");
            }
            a();
        });
        row.add_suffix(&remove);
        let (d, s, a) = (dialog.clone(), store.clone(), again.clone());
        row.connect_activated(move |_| edit_signature(&d, &s, Some(sig.clone()), a.clone()));
        list.add(&row);
    }
    page.add(&list);
    let usage = adw::PreferencesGroup::builder().title("Signature mise d'office").build();
    usage.add(&signature_choice(store, None, "Globale"));
    for a in store.borrow().accounts().unwrap_or_default() {
        let row = signature_choice(store, Some(a.id), &a.short_label);
        row.set_subtitle(&glib::markup_escape_text(&a.address));
        usage.add(&row);
    }
    page.add(&usage);
    shown.borrow_mut().extend([list, usage]);
}

fn edit_signature(parent: &adw::PreferencesDialog, store: &Shared, existing: Option<Signature>, done: Rc<dyn Fn()>) {
    let dialog = adw::Dialog::builder().title(if existing.is_some() { "Modifier la signature" } else { "Nouvelle signature" }).content_width(480).content_height(420).build();
    let group = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder().title("Nom, pour la retrouver").text(existing.as_ref().map_or("", |s| &s.name)).build();
    group.add(&name);
    let text = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).left_margin(12).right_margin(12).top_margin(10).bottom_margin(10).vexpand(true).build();
    text.update_property(&[gtk::accessible::Property::Label("Texte de la signature")]);
    text.buffer().set_text(existing.as_ref().map_or("", |s| &s.body));
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(16).margin_end(16).margin_bottom(16).build();
    content.append(&group);
    content.append(&gtk::ScrolledWindow::builder().child(&text).css_classes(["card"]).vexpand(true).build());
    content.append(&label("**gras**, *italique*, listes et liens en Markdown", &["meta"]));
    let save = gtk::Button::builder().label("Enregistrer").css_classes(["ep-send"]).halign(gtk::Align::Center).build();
    content.append(&save);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));

    let (store, d, buffer) = (store.clone(), dialog.clone(), text.buffer());
    save.connect_clicked(move |b| {
        let body = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).trim_end().to_owned();
        if body.trim().is_empty() {
            return b.set_label("Écris d'abord la signature");
        }
        let title = Some(name.text().trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| body.lines().find(|l| !l.trim().is_empty()).unwrap_or("Signature").chars().take(30).collect());
        let saved = match &existing {
            Some(s) => store.borrow().update_signature(&Signature { id: s.id, name: title, body }),
            None => {
                let first = store.borrow().signatures().is_ok_and(|s| s.is_empty());
                let added = store.borrow().add_signature(&title, &body);
                // La première sert partout, sauf si un choix a déjà été fait.
                added.and_then(|id| if first && store.borrow().setting("signature")?.is_none() { store.borrow().set_setting("signature", &id.to_string()) } else { Ok(()) })
            }
        };
        match saved {
            Ok(()) => {
                d.close();
                done();
            }
            Err(e) => b.set_label(&e.to_string()),
        }
    });
    dialog.present(Some(parent));
    text.grab_focus();
}

/// Clic droit ou appui long.
pub fn on_secondary(w: &impl IsA<gtk::Widget>, action: impl Fn() + Clone + 'static) {
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    let a = action.clone();
    click.connect_pressed(move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        a();
    });
    w.add_controller(click);
    let press = gtk::GestureLongPress::builder().touch_only(true).build();
    press.connect_pressed(move |g, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        action();
    });
    w.add_controller(press);
}
