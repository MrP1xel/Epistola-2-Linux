//! Recherche guidée : un formulaire qui écrit la requête à la place de l'utilisateur.

use crate::app::Msg;
use crate::widgets::*;
use relm4::Sender;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, glib};
use std::rc::Rc;

/// Période relative : une recherche enregistrée reste juste avec le temps.
const PERIODS: &[(&str, &str)] =
    &[("À tout moment", ""), ("7 derniers jours", "newer:7d"), ("30 derniers jours", "newer:30d"), ("3 derniers mois", "newer:3m"), ("12 derniers mois", "newer:1y"), ("Plus ancien qu'un an", "older:1y")];

struct Form {
    texts: [(&'static str, gtk::Entry); 4],
    checks: [(&'static str, gtk::CheckButton); 3],
    period: gtk::DropDown,
    dates: [(&'static str, gtk::Entry); 2],
}

impl Form {
    fn query(&self) -> Result<String, &'static str> {
        let mut parts = Vec::new();
        for (key, e) in &self.texts {
            let v = e.text().replace('"', " ");
            let v = v.trim();
            if !v.is_empty() {
                parts.push(if key.is_empty() { v.to_owned() } else { format!("{key}:\"{v}\"") });
            }
        }
        parts.extend(self.checks.iter().filter(|(_, c)| c.is_active()).map(|(q, _)| (*q).to_owned()));
        parts.extend(PERIODS.get(self.period.selected() as usize).map(|p| p.1.to_owned()).filter(|p| !p.is_empty()));
        for (key, e) in &self.dates {
            let v = e.text();
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            let day = chrono::NaiveDate::parse_from_str(v, "%d/%m/%Y").ok().filter(|d| (1970..2100).contains(&chrono::Datelike::year(d))).ok_or("Écris la date comme 24/12/2026")?;
            // « Jusqu'au » comprend le jour indiqué.
            let day = if *key == "before" { day + chrono::Duration::days(1) } else { day };
            parts.push(format!("{key}:{}", day.format("%Y-%m-%d")));
        }
        Ok(parts.join(" "))
    }

    fn clear(&self) {
        self.texts.iter().chain(&self.dates).for_each(|(_, e)| e.set_text(""));
        self.checks.iter().for_each(|(_, c)| c.set_active(false));
        self.period.set_selected(0);
    }
}

pub fn button(sender: &Sender<Msg>) -> gtk::MenuButton {
    let entry = |hint: &str| gtk::Entry::builder().placeholder_text(hint).hexpand(true).build();
    let form = Rc::new(Form {
        texts: [("from", entry("Nom ou adresse")), ("to", entry("Nom ou adresse")), ("subject", entry("Mots de l'objet")), ("", entry("N'importe où dans le message"))],
        checks: [("has:attachment", gtk::CheckButton::with_label("Avec pièce jointe")), ("is:unread", gtk::CheckButton::with_label("Non lus")), ("is:flagged", gtk::CheckButton::with_label("Signalés"))],
        period: gtk::DropDown::from_strings(&PERIODS.iter().map(|p| p.0).collect::<Vec<_>>()),
        dates: [("after", entry("jj/mm/aaaa")), ("before", entry("jj/mm/aaaa"))],
    });
    let grid = gtk::Grid::builder().row_spacing(8).column_spacing(12).width_request(380).build();
    let line = |row: i32, name: &str, w: &gtk::Widget| {
        grid.attach(&gtk::Label::builder().label(name).xalign(1.0).css_classes(["meta"]).mnemonic_widget(w).build(), 0, row, 1, 1);
        grid.attach(w, 1, row, 1, 1);
    };
    for (i, (name, (_, e))) in ["De", "À", "Objet", "Contient"].iter().zip(&form.texts).enumerate() {
        line(i as i32, name, e.upcast_ref());
    }
    line(4, "Période", form.period.upcast_ref());
    line(5, "Du", form.dates[0].1.upcast_ref());
    line(6, "Jusqu'au", form.dates[1].1.upcast_ref());
    let checks = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    form.checks.iter().for_each(|(_, c)| checks.append(c));
    grid.attach(&checks, 0, 7, 2, 1);

    let error = label("", &["ep-error"]);
    error.set_visible(false);
    let buttons = gtk::Box::builder().spacing(6).build();
    let reset = gtk::Button::builder().label("Effacer").css_classes(["ep-link"]).build();
    let save = gtk::Button::builder().label("Enregistrer…").css_classes(["ep-link"]).tooltip_text("Garder cette recherche dans la colonne de gauche").build();
    let run = gtk::Button::builder().label("Rechercher").css_classes(["ep-send"]).build();
    buttons.append(&reset);
    buttons.append(&gtk::Box::builder().hexpand(true).build());
    buttons.append(&save);
    buttons.append(&run);
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(8).margin_bottom(8).margin_start(8).margin_end(8).build();
    content.append(&grid);
    content.append(&error);
    content.append(&buttons);
    let popover = gtk::Popover::builder().child(&content).build();

    let act = {
        let (s, f, p) = (sender.clone(), form.clone(), popover.downgrade());
        move |make: fn(String) -> Msg| match f.query() {
            Ok(q) if q.is_empty() => {
                error.set_label("Remplis au moins un champ");
                error.set_visible(true);
            }
            Ok(q) => {
                error.set_visible(false);
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                s.emit(make(q));
            }
            Err(e) => {
                error.set_label(e);
                error.set_visible(true);
            }
        }
    };
    for (_, e) in form.texts.iter().chain(&form.dates) {
        let act = act.clone();
        e.connect_activate(move |_| act(Msg::RunSearch));
    }
    let a = act.clone();
    run.connect_clicked(move |_| a(Msg::RunSearch));
    save.connect_clicked(move |_| act(Msg::NameSearch));
    reset.connect_clicked(move |_| form.clear());

    let b = gtk::MenuButton::builder().icon_name("epistola-filters-symbolic").tooltip_text("Filtres de recherche").css_classes(["ep-icon"]).valign(gtk::Align::Center).popover(&popover).build();
    b.update_property(&[gtk::accessible::Property::Label("Filtres de recherche")]);
    b
}

/// Demande un nom ; `done` reçoit le texte saisi.
pub fn ask_name(parent: &impl IsA<gtk::Widget>, title: &str, body: &str, current: &str, action: &str, done: impl Fn(String) + 'static) {
    let d = adw::AlertDialog::new(Some(title), (!body.is_empty()).then_some(body));
    let entry = gtk::Entry::builder().text(current).activates_default(true).build();
    d.set_extra_child(Some(&entry));
    d.add_responses(&[("cancel", "Annuler"), ("ok", action)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    d.set_response_enabled("ok", !current.trim().is_empty());
    let weak = d.downgrade();
    entry.connect_changed(move |e| {
        if let Some(d) = weak.upgrade() {
            d.set_response_enabled("ok", !e.text().trim().is_empty());
        }
    });
    let e = entry.clone();
    d.connect_response(Some("ok"), move |_, _| {
        let name = e.text().trim().to_owned();
        if !name.is_empty() {
            done(name);
        }
    });
    d.present(Some(parent));
    glib::idle_add_local_once(move || {
        entry.grab_focus();
    });
}
