//! Envois programmés : choisir l'heure, puis revoir ce qui attend.

use crate::app::{Msg, Shared};
use epistola_core::{mime, text};
use relm4::Sender;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, glib};

#[derive(Debug, Clone, Copy)]
pub enum Later {
    Edit(i64),
    Now(i64),
    /// Le message retourne dans les brouillons.
    Cancel(i64),
}

/// Échéances proposées pour un envoi.
pub fn moments() -> Vec<(&'static str, i64)> {
    [("Dans une heure", epistola_store::now() + 3600)].into_iter().chain(crate::dialogs::reminders()).collect()
}

pub fn show(parent: &impl IsA<gtk::Widget>, store: &Shared, sender: &Sender<Msg>) {
    let dialog = adw::Dialog::builder().title("Envois programmés").content_width(560).content_height(420).build();
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).valign(gtk::Align::Start).build();
    let now = epistola_store::now();
    for s in store.borrow().scheduled().unwrap_or_default() {
        let subject = std::fs::read(&s.eml_path).map(|raw| mime::parse_headers(&raw).subject).unwrap_or_default();
        let subject = if subject.is_empty() { "(sans objet)".to_owned() } else { subject };
        let mut detail = format!("À {} · {}", s.recipients.join(", "), text::full_time(s.at, now));
        if let Some(e) = &s.error {
            detail += &format!("\nDernier essai : {e}");
        }
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&subject)).subtitle(glib::markup_escape_text(&detail)).build();
        for (icon, tip, what) in [
            ("document-edit-symbolic", "Modifier", Later::Edit(s.id)),
            ("mail-send-symbolic", "Envoyer maintenant", Later::Now(s.id)),
            ("user-trash-symbolic", "Annuler l'envoi et garder en brouillon", Later::Cancel(s.id)),
        ] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).valign(gtk::Align::Center).css_classes(["flat"]).build();
            let (s, d) = (sender.clone(), dialog.downgrade());
            b.connect_clicked(move |_| {
                if let Some(d) = d.upgrade() {
                    d.close();
                }
                s.emit(Msg::Later(what));
            });
            row.add_suffix(&b);
        }
        list.append(&row);
    }
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(16).margin_end(16).margin_bottom(16).build();
    let hint = gtk::Label::builder().label("Epistola doit être ouvert à l'heure prévue. Sinon, le message part à la prochaine ouverture.").wrap(true).xalign(0.0).css_classes(["meta"]).build();
    content.append(&hint);
    content.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&list).vexpand(true).build());
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}
