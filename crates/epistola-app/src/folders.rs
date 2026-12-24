//! Dossiers et étiquettes : créer, renommer, ranger, masquer, supprimer.

use crate::app::{Msg, Shared};
use crate::finder::ask_name;
use crate::widgets::*;
use epistola_core::{Account, AccountId, LABEL_KEEP};
use epistola_store::{PendingKind, Result};
use relm4::Sender;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, glib};

#[derive(Debug, Clone)]
pub enum Change {
    Create { account: AccountId, name: String, on_server: bool },
    Rename(String, String),
    Delete(String),
    Move { name: String, up: bool },
    Hide(String, bool),
}

/// Applique un changement dans `accounts`. Renvoie ce qu'il faut annoncer.
pub fn apply(store: &Shared, accounts: &[AccountId], change: &Change) -> Result<Option<String>> {
    let mut s = store.borrow_mut();
    let taken = |s: &epistola_store::Store, a, name: &str| Ok::<_, epistola_store::Error>(s.label_names(Some(a))?.iter().any(|n| epistola_core::text::fold(n) == epistola_core::text::fold(name)));
    match change {
        Change::Create { account, name, on_server } => {
            if taken(&s, *account, name)? {
                return Ok(Some(format!("« {name} » existe déjà")));
            }
            if *on_server {
                s.enqueue(*account, None, &PendingKind::CreateFolder { name: name.clone() })?;
                return Ok(Some(format!("Création du dossier « {name} »")));
            }
            s.upsert_label(*account, name, None)?;
        }
        Change::Rename(old, new) => {
            for &a in accounts {
                if !s.label_names(Some(a))?.contains(old) {
                    continue;
                }
                if old != new && taken(&s, a, new)? && epistola_core::text::fold(old) != epistola_core::text::fold(new) {
                    return Ok(Some(format!("« {new} » existe déjà")));
                }
                match s.label_folder(a, old)? {
                    Some(f) => {
                        s.enqueue(a, None, &PendingKind::RenameFolder { folder: f.id, name: new.clone() })?;
                    }
                    None => s.rename_label(a, old, new)?,
                }
            }
        }
        Change::Delete(name) => {
            for &a in accounts {
                match s.label_folder(a, name)? {
                    Some(f) => {
                        s.enqueue(a, None, &PendingKind::DeleteFolder { folder: f.id })?;
                    }
                    None => s.delete_label(a, name)?,
                }
            }
        }
        Change::Move { name, up } => s.move_label(name, *up)?,
        Change::Hide(name, hide) => {
            s.hide_label(name, *hide)?;
            if *hide {
                return Ok(Some(format!("« {name} » est masqué. Il reste dans « Gérer les dossiers ».")));
            }
        }
    }
    Ok(None)
}

pub fn create(parent: &impl IsA<gtk::Widget>, accounts: &[Account], current: Option<AccountId>, sender: &Sender<Msg>) {
    let Some(first) = accounts.first() else { return };
    let d = adw::AlertDialog::new(Some("Nouveau dossier"), None);
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let name = adw::EntryRow::builder().title("Nom").activates_default(true).build();
    let names: Vec<&str> = accounts.iter().map(|a| a.address.as_str()).collect();
    let account = adw::ComboRow::builder().title("Compte").model(&gtk::StringList::new(&names)).build();
    let chosen = accounts.iter().position(|a| Some(a.id) == current).unwrap_or(0);
    account.set_selected(chosen as u32);
    let kind = adw::ComboRow::builder().title("Type").model(&gtk::StringList::new(&["Dossier", "Étiquette"])).build();
    kind.set_subtitle("Un message est dans un seul dossier, mais peut porter plusieurs étiquettes");
    // Pour Gmail, les deux ne font qu'un.
    let gmail: Vec<bool> = accounts.iter().map(|a| a.is_gmail).collect();
    kind.set_visible(!gmail.get(chosen).copied().unwrap_or(first.is_gmail));
    let k = kind.clone();
    let g = gmail.clone();
    account.connect_selected_notify(move |r| k.set_visible(!g.get(r.selected() as usize).copied().unwrap_or(false)));
    list.append(&name);
    list.append(&account);
    list.append(&kind);
    d.set_extra_child(Some(&list));
    d.add_responses(&[("cancel", "Annuler"), ("ok", "Créer")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    d.set_response_enabled("ok", false);
    let weak = d.downgrade();
    name.connect_changed(move |e| {
        if let Some(d) = weak.upgrade() {
            d.set_response_enabled("ok", !e.text().trim().is_empty());
        }
    });
    let (s, n, ids) = (sender.clone(), name.clone(), accounts.iter().map(|a| a.id).collect::<Vec<_>>());
    d.connect_response(Some("ok"), move |_, _| {
        let i = account.selected() as usize;
        let on_server = gmail.get(i).copied().unwrap_or(false) || kind.selected() == 0;
        if let Some(&account) = ids.get(i) {
            s.emit(Msg::Folder(Change::Create { account, name: n.text().trim().to_owned(), on_server }));
        }
    });
    d.present(Some(parent));
    glib::idle_add_local_once(move || {
        name.grab_focus();
    });
}

pub fn rename(parent: &impl IsA<gtk::Widget>, name: &str, sender: &Sender<Msg>) {
    let (s, old) = (sender.clone(), name.to_owned());
    ask_name(parent, "Renommer", "", name, "Renommer", move |new| {
        if new != old {
            s.emit(Msg::Folder(Change::Rename(old.clone(), new)));
        }
    });
}

pub fn delete(parent: &impl IsA<gtk::Widget>, store: &Shared, accounts: &[Account], name: &str, sender: &Sender<Msg>) {
    let moved = accounts.iter().any(|a| !a.is_gmail && store.borrow().label_folder(a.id, name).is_ok_and(|f| f.is_some()));
    let body = if moved { "Le dossier disparaît aussi du serveur. Ses messages vont à la corbeille." } else { "Les messages qui la portent restent où ils sont." };
    let n = name.to_owned();
    crate::dialogs::confirm(parent, &format!("Supprimer « {name} » ?"), body, "Supprimer", sender, move || Msg::Folder(Change::Delete(n.clone())));
}

/// Menu du clic droit sur une étiquette de la colonne.
pub fn menu(at: &gtk::Widget, name: &str, sender: &Sender<Msg>) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let popover = gtk::Popover::builder().child(&content).css_classes(["ep-menu"]).build();
    let n = || name.to_owned();
    let mut items = vec![("Monter", Msg::Folder(Change::Move { name: n(), up: true })), ("Descendre", Msg::Folder(Change::Move { name: n(), up: false })), ("Masquer", Msg::Folder(Change::Hide(n(), true)))];
    // Le classement automatique compte sur ce nom.
    if name != LABEL_KEEP {
        items.insert(0, ("Renommer…", Msg::RenameFolder(n())));
        items.push(("Supprimer…", Msg::DeleteFolder(n())));
    }
    items.push(("Gérer les dossiers…", Msg::Folders));
    for (text, msg) in items {
        let b = gtk::Button::builder().label(text).css_classes(["flat"]).build();
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        let (s, p) = (sender.clone(), popover.downgrade());
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            s.emit(msg.clone());
        });
        content.append(&b);
    }
    popover.set_parent(at);
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

pub fn manage(parent: &impl IsA<gtk::Widget>, store: &Shared, sender: &Sender<Msg>) {
    let dialog = adw::Dialog::builder().title("Dossiers et étiquettes").content_width(520).content_height(560).build();
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).valign(gtk::Align::Start).build();
    fill(&list, store, sender, &dialog);
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(16).margin_end(16).margin_bottom(16).build();
    let hint = label("L'interrupteur montre ou masque le dossier dans la colonne. Ses messages ne bougent pas.", &["meta"]);
    hint.set_wrap(true);
    content.append(&hint);
    content.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&list).vexpand(true).build());
    let bar = adw::HeaderBar::new();
    let add = gtk::Button::builder().icon_name("epistola-new-folder-symbolic").tooltip_text("Nouveau dossier").build();
    let (s, d) = (sender.clone(), dialog.clone());
    add.connect_clicked(move |_| {
        d.close();
        s.emit(Msg::NewFolder);
    });
    bar.pack_start(&add);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&bar);
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

fn fill(list: &gtk::ListBox, store: &Shared, sender: &Sender<Msg>, dialog: &adw::Dialog) {
    list.remove_all();
    let names = store.borrow().label_names(None).unwrap_or_default();
    let hidden = store.borrow().hidden_labels().unwrap_or_default();
    if names.is_empty() {
        list.append(&adw::ActionRow::builder().title("Aucun dossier pour l'instant").build());
    }
    let last = names.len().saturating_sub(1);
    for (i, name) in names.iter().enumerate() {
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(name)).build();
        let shown = gtk::Switch::builder().active(!hidden.contains(name)).valign(gtk::Align::Center).tooltip_text("Afficher dans la colonne").build();
        let (s, n) = (sender.clone(), name.clone());
        shown.connect_active_notify(move |b| s.emit(Msg::Folder(Change::Hide(n.clone(), !b.is_active()))));
        for (icon, tip, up, on) in [("go-up-symbolic", "Monter", true, i > 0), ("go-down-symbolic", "Descendre", false, i < last)] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).valign(gtk::Align::Center).css_classes(["flat"]).sensitive(on).build();
            let (st, s, n, l, d) = (store.clone(), sender.clone(), name.clone(), list.downgrade(), dialog.downgrade());
            b.connect_clicked(move |_| {
                if let Err(e) = st.borrow_mut().move_label(&n, up) {
                    return s.emit(Msg::Toast(e.to_string()));
                }
                s.emit(Msg::Refresh);
                // Après le clic en cours : la ligne qui le porte disparaît.
                let (st, s, l, d) = (st.clone(), s.clone(), l.clone(), d.clone());
                glib::idle_add_local_once(move || {
                    if let (Some(l), Some(d)) = (l.upgrade(), d.upgrade()) {
                        fill(&l, &st, &s, &d);
                    }
                });
            });
            row.add_suffix(&b);
        }
        if name != LABEL_KEEP {
            for (icon, tip, make) in [("document-edit-symbolic", "Renommer", Msg::RenameFolder as fn(String) -> Msg), ("user-trash-symbolic", "Supprimer", Msg::DeleteFolder)] {
                let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).valign(gtk::Align::Center).css_classes(["flat"]).build();
                let (s, n, d) = (sender.clone(), name.clone(), dialog.downgrade());
                b.connect_clicked(move |_| {
                    if let Some(d) = d.upgrade() {
                        d.close();
                    }
                    s.emit(make(n.clone()));
                });
                row.add_suffix(&b);
            }
        }
        row.add_suffix(&shown);
        list.append(&row);
    }
}
