//! Liste des messages : virtualisée, groupée par jour, mise à jour par différence.

use crate::app::{Act, Msg};
use crate::avatar::avatar;
use crate::logos::{Logos, sender_avatar};
use crate::widgets::*;
use epistola_core::parcel::{Badge, STEPS, Tone};
use epistola_core::text::Hint;
use epistola_core::{Account, Category, MessageId, View, text};
use epistola_store::{MessageRow, Only, Sort};
use relm4::Sender;
use relm4::adw;
use relm4::gtk::{self, gdk, gio, glib, prelude::*};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// Ce qu'affiche une ligne ; deux lignes égales n'ont pas à être redessinées.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    row: MessageRow,
    day: Option<String>,
    who: String,
    time: String,
    snippet: String,
    hints: Vec<Hint>,
    logo: Option<gdk::Texture>,
    /// Boîte qui a reçu le message, quand la liste en mélange plusieurs.
    account: Option<Account>,
}

/// Allume ou éteint un filtre.
type Set = fn(&mut Only, bool);

pub struct MessageList {
    pub root: gtk::Box,
    title: gtk::Label,
    subtitle: gtk::Label,
    tabs: gtk::Box,
    /// `None` : l'onglet Tout.
    tab_buttons: Vec<(Option<Category>, gtk::ToggleButton)>,
    header: gtk::Stack,
    select: gtk::ToggleButton,
    sorts: Vec<(Sort, gtk::CheckButton)>,
    filter: gtk::MenuButton,
    compact: gtk::CheckButton,
    keep: gtk::Button,
    logos: Rc<Logos>,
    bulk_label: gtk::Label,
    banner: gtk::Label,
    body: gtk::Stack,
    empty: gtk::Label,
    pub view: gtk::ListView,
    model: gio::ListStore,
    selection: gtk::MultiSelection,
    items: Vec<Item>,
    quiet: Rc<Cell<bool>>,
}

impl MessageList {
    pub fn new(sender: &Sender<Msg>, logos: Rc<Logos>, sort: Sort) -> Self {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["ep-list-pane"]).width_request(340).build();
        let head = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(20).margin_start(26).margin_end(24).margin_bottom(4).build();
        let title = ellipsis("", &["serif", "ep-list-title"]);
        let subtitle = ellipsis("", &["meta"]);
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
        texts.append(&title);
        texts.append(&subtitle);
        let names = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        names.append(&texts);
        let select = gtk::ToggleButton::builder().tooltip_text("Sélectionner plusieurs messages").css_classes(["ep-icon", "ep-select"]).valign(gtk::Align::Center).build();
        select.set_child(Some(&adw::ButtonContent::builder().icon_name("epistola-select-symbolic").label("Sélectionner").build()));
        select.update_property(&[gtk::accessible::Property::Label("Sélectionner plusieurs messages")]);
        let s = sender.clone();
        select.connect_toggled(move |b| s.emit(Msg::Selecting(b.is_active())));
        names.append(&select);
        let keep = link_button("Enregistrer", sender, || Msg::KeepSearch);
        keep.set_tooltip_text(Some("Garder cette recherche dans la colonne de gauche"));
        keep.set_visible(false);
        names.append(&keep);
        let (sort_button, sorts, compact) = sort_menu(sender, sort);
        names.append(&sort_button);
        let filter = filter_menu(sender);
        names.append(&filter);

        let bulk = gtk::Box::builder().spacing(4).valign(gtk::Align::Center).build();
        let bulk_label = label("", &["ep-sender"]);
        bulk_label.set_hexpand(true);
        bulk.append(&bulk_label);
        let bulk_all = link_button("Tout", sender, || Msg::SelectAll);
        bulk_all.set_tooltip_text(Some("Tout sélectionner (Ctrl+A)"));
        bulk.append(&bulk_all);
        for (icon, tip, msg) in [
            ("epistola-archive-symbolic", "Archiver", Msg::Act(Act::Archive)), ("user-trash-symbolic", "Corbeille", Msg::Act(Act::Trash)),
            ("epistola-move-symbolic", "Déplacer vers…", Msg::PickFolder), ("epistola-tag-symbolic", "Étiqueter…", Msg::PickLabel),
            ("epistola-read-symbolic", "Marquer lu ou non lu", Msg::Act(Act::ToggleRead)), ("epistola-flag-symbolic", "Signaler", Msg::Act(Act::ToggleFlag)),
            ("dialog-warning-symbolic", "Indésirable", Msg::Act(Act::Spam)),
        ] {
            bulk.append(&icon_button(icon, tip, sender, move || msg.clone()));
        }
        bulk.append(&icon_button("window-close-symbolic", "Quitter la sélection", sender, || Msg::Selecting(false)));
        let header = gtk::Stack::new();
        header.add_named(&names, Some("title"));
        header.add_named(&bulk, Some("bulk"));
        head.append(&header);

        let tabs = gtk::Box::builder().css_classes(["ep-tabs"]).homogeneous(false).margin_top(12).build();
        let mut tab_buttons: Vec<(Option<Category>, gtk::ToggleButton)> = Vec::new();
        for c in [None].into_iter().chain(Category::ALL.iter().copied().map(Some)) {
            let b = gtk::ToggleButton::builder().label(c.map_or("Tout", Category::label)).hexpand(true).build();
            if let Some((_, first)) = tab_buttons.first() {
                b.set_group(Some(first));
            }
            let s = sender.clone();
            b.connect_clicked(move |_| s.emit(Msg::SelectCategory(c)));
            tabs.append(&b);
            tab_buttons.push((c, b));
        }
        head.append(&tabs);
        root.append(&head);
        let banner = label("", &["ep-offline"]);
        banner.set_wrap(true);
        banner.set_visible(false);
        root.append(&banner);

        let model = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::MultiSelection::new(Some(model.clone()));
        let factory = gtk::SignalListItemFactory::new();
        let s = sender.clone();
        let sel = selection.clone();
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let Some(data) = item.item().and_downcast::<glib::BoxedAnyObject>() else { return };
            let data = data.borrow::<Item>();
            item.set_accessible_label(&format!("{}{}, {}, {}{}", if data.row.is_read { "" } else { "Non lu, " }, data.who, data.row.subject, data.time, data.row.parcel.as_ref().map_or(String::new(), |b| format!(", {}", b.text)) + &data.account.as_ref().map_or(String::new(), |a| format!(", {}", a.short_label))));
            item.set_child(Some(&build_row(&data, &s, &sel, item)));
        });
        factory.connect_unbind(|_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                item.set_child(gtk::Widget::NONE);
            }
        });
        let view = gtk::ListView::builder().model(&selection).factory(&factory).css_classes(["ep-list"]).build();
        view.update_property(&[gtk::accessible::Property::Label("Messages")]);
        let s = sender.clone();
        view.connect_activate(move |_, _| s.emit(Msg::Activate));
        // Sur la vue elle-même : le double-clic survit au redessin d'une ligne qui vient d'être lue.
        let open = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let (sel, s, selecting) = (selection.clone(), sender.clone(), select.clone());
        open.connect_pressed(move |g, n_press, _, _| {
            if n_press != 2 || selecting.is_active() {
                return;
            }
            let mods = g.current_event_state() & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK);
            if !mods.is_empty() {
                return;
            }
            // Le premier clic a déjà sélectionné la ligne ; on ouvre celle-là.
            if let [id] = ids(&sel).as_slice() {
                s.emit(Msg::OpenWindow(*id));
            }
        });
        view.add_controller(open);

        let quiet = Rc::new(Cell::new(false));
        let (s, q) = (sender.clone(), quiet.clone());
        selection.connect_selection_changed(move |sel, _, _| {
            if !q.get() {
                s.emit(Msg::Selected(ids(sel)));
            }
        });

        let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&view).build();
        let s = sender.clone();
        scroll.connect_edge_reached(move |_, edge| {
            if edge == gtk::PositionType::Bottom {
                s.emit(Msg::LoadMore);
            }
        });
        let empty = gtk::Label::builder().css_classes(["meta"]).wrap(true).justify(gtk::Justification::Center).margin_start(40).margin_end(40).build();
        let body = gtk::Stack::new();
        body.add_named(&scroll, Some("list"));
        body.add_named(&empty, Some("empty"));
        root.append(&body);
        Self { root, title, subtitle, tabs, tab_buttons, header, select, sorts, filter, compact, keep, logos, bulk_label, banner, body, empty, view, model, selection, items: Vec::new(), quiet }
    }

    pub fn set_header(&self, title: &str, subtitle: &str, tab: Option<Option<Category>>) {
        self.title.set_label(title);
        self.subtitle.set_label(subtitle);
        self.tabs.set_visible(tab.is_some());
        for (c, b) in &self.tab_buttons {
            b.set_active(Some(*c) == tab);
        }
    }

    /// Non lus de chaque onglet.
    pub fn set_unread(&self, unread: &HashMap<Category, i64>) {
        for (c, b) in self.tab_buttons.iter().filter_map(|(c, b)| Some((c.as_ref()?, b))) {
            let n = unread.get(c).copied().unwrap_or(0);
            b.set_label(&match n {
                0 => c.label().to_owned(),
                1..=99 => format!("{} {n}", c.label()),
                _ => format!("{} 99+", c.label()),
            });
            set_class(b, "waiting", n > 0);
            b.set_tooltip_text((n > 0).then(|| format!("{n} non lu{}", if n > 1 { "s" } else { "" })).as_deref());
        }
    }

    pub fn set_bulk(&self, count: usize) {
        let selecting = self.select.is_active();
        self.header.set_visible_child_name(if count > 1 || selecting { "bulk" } else { "title" });
        self.bulk_label.set_label(&match count {
            0 => "Coche des messages".to_owned(),
            1 => "1 sélectionné".to_owned(),
            n => format!("{n} sélectionnés"),
        });
    }

    pub fn is_selecting(&self) -> bool {
        self.select.is_active()
    }

    /// Mode sélection : une case à la place des pastilles, et un clic coche la ligne.
    pub fn set_selecting(&self, on: bool) {
        self.select.set_active(on);
        set_class(&self.root, "ep-selecting", on);
    }

    pub fn set_filter(&self, only: Only) {
        set_class(&self.filter, "active", only.any());
    }

    pub fn set_density(&self, compact: bool) {
        self.compact.set_active(compact);
    }

    pub fn set_searching(&self, on: bool) {
        self.keep.set_visible(on);
    }

    pub fn set_sort(&self, sort: Sort) {
        for (s, b) in &self.sorts {
            b.set_active(*s == sort);
        }
    }

    pub fn set_banner(&self, text: Option<&str>) {
        self.banner.set_visible(text.is_some());
        self.banner.set_label(text.unwrap_or_default());
    }

    pub fn set_rows(&mut self, rows: Vec<MessageRow>, accounts: &[Account], view: &View, show_account: bool, sort: Sort, empty: &str) {
        let now = epistola_store::now();
        let mut previous = String::new();
        let new: Vec<Item> = rows
            .into_iter()
            .map(|row| {
                let outgoing = matches!(view, View::Sent | View::Drafts);
                let who = if outgoing {
                    let to = row.to.iter().map(|a| a.display()).collect::<Vec<_>>().join(", ");
                    if to.is_empty() { "Sans destinataire".into() } else { format!("À : {to}") }
                } else {
                    row.from.display().to_owned()
                };
                let time = row.snoozed_until.filter(|t| *t > now).map_or_else(|| text::short_time(row.date, now), |t| text::full_time(t, now));
                let account = accounts.iter().find(|a| show_account && a.id == row.account_id).cloned();
                let day = match sort {
                    Sort::Newest | Sort::Oldest => text::day_label(row.date, now),
                    Sort::Sender if !outgoing => who.to_uppercase(),
                    _ => String::new(),
                };
                let first = day != previous;
                previous.clone_from(&day);
                let (snippet, hints) = text::tidy(&row.snippet);
                // Un expéditeur que le serveur dit usurpé n'emprunte pas le logo de la marque.
                let logo = (!outgoing && *view != View::Spam && row.authenticated != Some(false)).then(|| self.logos.get(row.from.domain())).flatten();
                Item { snippet, hints, logo, account, day: first.then_some(day), who, time, row }
            })
            .collect();
        self.empty.set_label(empty);
        self.body.set_visible_child_name(if new.is_empty() { "empty" } else { "list" });
        // Ne touche qu'à la partie qui change : le défilement et la sélection restent en place.
        let start = self.items.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let end = self.items[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
        let removed = self.items.len() - start - end;
        let added: Vec<glib::BoxedAnyObject> = new[start..new.len() - end].iter().cloned().map(glib::BoxedAnyObject::new).collect();
        if removed > 0 || !added.is_empty() {
            self.quiet.set(true);
            let selected = self.selected();
            self.model.splice(start as u32, removed as u32, &added);
            self.items = new;
            self.quiet.set(false);
            if self.selected() != selected {
                self.select(&selected);
            }
        }
    }

    /// Sélectionne sans prévenir l'application.
    pub fn select(&self, wanted: &[MessageId]) {
        self.quiet.set(true);
        self.selection.unselect_all();
        for (i, item) in self.items.iter().enumerate() {
            if wanted.contains(&item.row.id) {
                self.selection.select_item(i as u32, false);
            }
        }
        self.quiet.set(false);
    }

    pub fn select_all(&self) {
        self.selection.select_all();
    }

    pub fn selected(&self) -> Vec<MessageId> {
        ids(&self.selection)
    }

    pub fn row(&self, id: MessageId) -> Option<&MessageRow> {
        self.items.iter().map(|i| &i.row).find(|r| r.id == id)
    }

    /// Message à ouvrir quand ceux-ci quittent la liste : le suivant, sinon le précédent.
    pub fn neighbour(&self, leaving: &[MessageId]) -> Option<MessageId> {
        let last = self.items.iter().rposition(|i| leaving.contains(&i.row.id))?;
        let stays = |i: &&Item| !leaving.contains(&i.row.id);
        self.items[last..].iter().find(stays).or_else(|| self.items[..last].iter().rev().find(stays)).map(|i| i.row.id)
    }

    /// Message `offset` lignes plus loin que la sélection.
    pub fn relative(&self, offset: isize) -> Option<MessageId> {
        let current = self.selected().last().and_then(|id| self.items.iter().position(|i| i.row.id == *id));
        let index = match current {
            Some(c) => c.checked_add_signed(offset)?,
            None => 0,
        };
        self.items.get(index).map(|i| i.row.id)
    }

    pub fn reveal(&self, id: MessageId) {
        if let Some(i) = self.items.iter().position(|i| i.row.id == id) {
            self.view.scroll_to(i as u32, gtk::ListScrollFlags::FOCUS, None);
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}

fn ids(sel: &gtk::MultiSelection) -> Vec<MessageId> {
    let set = sel.selection();
    (0..set.size() as u32)
        .filter_map(|i| sel.item(set.nth(i)).and_downcast::<glib::BoxedAnyObject>())
        .map(|o| o.borrow::<Item>().row.id)
        .collect()
}

fn sort_menu(sender: &Sender<Msg>, current: Sort) -> (gtk::MenuButton, Vec<(Sort, gtk::CheckButton)>, gtk::CheckButton) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.append(&label("TRIER PAR", &["ep-section"]));
    let mut buttons: Vec<(Sort, gtk::CheckButton)> = Vec::new();
    for (sort, _, name) in Sort::ALL {
        let b = gtk::CheckButton::builder().label(name).active(sort == current).build();
        if let Some((_, first)) = buttons.first() {
            b.set_group(Some(first));
        }
        let s = sender.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                s.emit(Msg::Sort(sort));
            }
        });
        content.append(&b);
        buttons.push((sort, b));
    }
    content.append(&label("AFFICHAGE", &["ep-section"]));
    let compact = gtk::CheckButton::with_label("Liste compacte");
    let s = sender.clone();
    compact.connect_toggled(move |b| s.emit(Msg::Density(b.is_active())));
    content.append(&compact);
    (menu_button("epistola-sort-symbolic", "Trier et densité", &content), buttons, compact)
}

fn filter_menu(sender: &Sender<Msg>) -> gtk::MenuButton {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.append(&label("N'AFFICHER QUE", &["ep-section"]));
    let filters: [(&str, Set); 3] = [("Non lus", |o, on| o.unread = on), ("Avec pièce jointe", |o, on| o.attachment = on), ("Signalés", |o, on| o.flagged = on)];
    for (name, set) in filters {
        let b = gtk::CheckButton::with_label(name);
        let s = sender.clone();
        b.connect_toggled(move |b| s.emit(Msg::Filter(set, b.is_active())));
        content.append(&b);
    }
    menu_button("epistola-filter-symbolic", "Filtrer", &content)
}

fn menu_button(icon: &str, tip: &str, content: &gtk::Box) -> gtk::MenuButton {
    let b = gtk::MenuButton::builder().icon_name(icon).tooltip_text(tip).css_classes(["ep-icon"]).valign(gtk::Align::Center).popover(&gtk::Popover::builder().child(content).build()).build();
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    b
}

fn small_icon(icon: &str, tip: &str) -> gtk::Image {
    gtk::Image::builder().icon_name(icon).pixel_size(14).css_classes(["meta"]).tooltip_text(tip).build()
}

/// Ce que l'aperçu contenait à la place des adresses.
fn hint(h: Hint) -> gtk::Box {
    let (icon, name) = match h {
        Hint::Image => ("epistola-image-symbolic", "Image"),
        Hint::Map => ("epistola-map-symbolic", "Lien Maps"),
        Hint::Video => ("epistola-video-symbolic", "Vidéo YouTube"),
        Hint::Link => ("epistola-link-symbolic", "Lien"),
    };
    let pill = gtk::Box::builder().css_classes(["ep-hint"]).spacing(4).build();
    pill.append(&gtk::Image::builder().icon_name(icon).pixel_size(13).build());
    pill.append(&label(name, &[]));
    pill
}

/// Pastille « En livraison · Livraison aujourd'hui », suivie des étapes franchies.
fn parcel(b: &Badge) -> gtk::Box {
    let tone = match b.tone {
        Tone::OnItsWay => "on-its-way",
        Tone::Delivered => "delivered",
        Tone::Late => "late",
        Tone::Cancelled => "cancelled",
    };
    let pill = gtk::Box::builder().css_classes(["ep-parcel", tone]).spacing(6).halign(gtk::Align::Start).build();
    pill.append(&ellipsis(&b.text, &[]));
    if b.step > 0 {
        let steps = gtk::Box::builder().spacing(2).valign(gtk::Align::Center).tooltip_text(format!("Étape {} sur {STEPS}", b.step)).build();
        for i in 0..STEPS {
            steps.append(&gtk::Box::builder().css_classes(if i < b.step { vec!["step", "reached"] } else { vec!["step"] }).build());
        }
        pill.append(&steps);
    }
    pill
}

fn build_row(d: &Item, sender: &Sender<Msg>, selection: &gtk::MultiSelection, item: &gtk::ListItem) -> gtk::Box {
    let r = &d.row;
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    if let Some(day) = d.day.as_ref().filter(|d| !d.is_empty()) {
        outer.append(&label(day, &["ep-day"]));
    }
    let row = gtk::Box::builder().css_classes(["ep-row"]).spacing(12).build();
    row.append(&gtk::Box::builder().css_classes(["ep-dot"]).valign(gtk::Align::Start).margin_top(6).opacity(if r.is_read { 0.0 } else { 1.0 }).build());
    // La case prend la place de la pastille au survol, ou pour toutes les lignes en mode sélection.
    let who = gtk::Overlay::builder().css_classes(["ep-who"]).valign(gtk::Align::Start).child(&sender_avatar(d.who.trim_start_matches("À : "), &r.from.addr, d.logo.as_ref(), 38)).build();
    let check = gtk::CheckButton::builder().css_classes(["ep-check"]).halign(gtk::Align::Center).valign(gtk::Align::Center).tooltip_text("Sélectionner").focusable(false).build();
    item.bind_property("selected", &check, "active").sync_create().build();
    who.add_overlay(&check);
    let pick = gtk::GestureClick::new();
    pick.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (sel, it) = (selection.clone(), item.downgrade());
    pick.connect_pressed(move |g, _, _, _| {
        if let Some(it) = it.upgrade() {
            g.set_state(gtk::EventSequenceState::Claimed);
            toggle(&sel, it.position());
        }
    });
    who.add_controller(pick);
    row.append(&who);
    let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).hexpand(true).build();
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let from = ellipsis(&d.who, &["from", if r.is_read { "read" } else { "unread" }]);
    from.set_hexpand(true);
    top.append(&from);
    if r.has_attachment {
        top.append(&gtk::Image::builder().icon_name("mail-attachment-symbolic").pixel_size(13).css_classes(["meta"]).tooltip_text("Pièce jointe").build());
    }
    if let Some(a) = &d.account {
        let chip = gtk::Box::builder().css_classes(["ep-chip"]).spacing(5).tooltip_text(format!("Reçu par {}", a.address)).build();
        chip.append(&avatar(a, 18));
        chip.append(&gtk::Label::builder().label(&a.short_label).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(12).build());
        top.append(&chip);
    }
    top.append(&label(&d.time, &["info"]));
    texts.append(&top);
    let second = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let subject = ellipsis(if r.subject.is_empty() { "(sans objet)" } else { &r.subject }, &["subject"]);
    subject.set_hexpand(true);
    second.append(&subject);
    if r.is_answered {
        second.append(&small_icon("mail-reply-sender-symbolic", "Répondu"));
    }
    if r.thread_count > 1 {
        let tip = format!("Fil de {} messages", r.thread_count);
        second.append(&small_icon("epistola-thread-symbolic", &tip));
        second.append(&label(&r.thread_count.to_string(), &["info"]));
    }
    if r.is_vip {
        second.append(&small_icon("starred-symbolic", "VIP"));
    }
    if r.is_flagged {
        let flag = small_icon("epistola-flag-symbolic", "Signalé");
        flag.add_css_class("flagged");
        second.append(&flag);
    }
    texts.append(&second);
    if let Some(b) = &r.parcel {
        // Pour ces mails, l'extrait ne serait que des liens.
        texts.append(&parcel(b));
    } else if !d.snippet.is_empty() {
        let s = ellipsis(&d.snippet, &["snippet"]);
        s.set_wrap(true);
        s.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        s.set_lines(2);
        texts.append(&s);
    }
    let category = r.category.filter(|c| *c != Category::Primary);
    if r.infected {
        let pill = gtk::Box::builder().css_classes(["ep-safety", "threat"]).spacing(5).halign(gtk::Align::Start).build();
        pill.append(&gtk::Image::builder().icon_name("epistola-threat-symbolic").pixel_size(13).build());
        pill.append(&label("Menace détectée", &[]));
        texts.append(&pill);
    }
    if (!d.hints.is_empty() && r.parcel.is_none()) || category.is_some() {
        let pills = gtk::Box::builder().spacing(5).margin_top(1).build();
        if r.parcel.is_none() {
            d.hints.iter().for_each(|h| pills.append(&hint(*h)));
        }
        if let Some(c) = category {
            pills.append(&label(c.label(), &["info"]));
        }
        texts.append(&pills);
    }
    row.append(&texts);
    // Le motif du classement est toujours consultable.
    row.set_tooltip_text(r.reason.as_deref().map(|m| format!("Classement : {m}")).as_deref());

    let quick = gtk::Box::builder().css_classes(["ep-quick"]).halign(gtk::Align::End).valign(gtk::Align::End).build();
    let id = r.id;
    for (icon, tip, act) in [
        ("epistola-archive-symbolic", "Archiver", Act::Archive),
        ("user-trash-symbolic", "Corbeille", Act::Trash),
        ("epistola-flag-symbolic", "Signaler", Act::ToggleFlag),
        (if r.is_read { "epistola-unread-symbolic" } else { "epistola-read-symbolic" }, if r.is_read { "Marquer non lu" } else { "Marquer lu" }, Act::ToggleRead),
    ] {
        let b = icon_button(icon, tip, sender, move || Msg::ActOn(vec![id], act.clone()));
        // Au clavier, ces actions passent par les raccourcis et la barre d'outils.
        b.set_focusable(false);
        quick.append(&b);
    }
    let overlay = gtk::Overlay::builder().child(&row).build();
    overlay.add_overlay(&quick);
    outer.append(&overlay);

    let menu = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
    let (s, sel, it) = (sender.clone(), selection.clone(), item.downgrade());
    menu.connect_pressed(move |g, _, x, y| {
        let (Some(item), Some(widget)) = (it.upgrade(), g.widget()) else { return };
        if !sel.is_selected(item.position()) {
            sel.select_item(item.position(), true);
        }
        g.set_state(gtk::EventSequenceState::Claimed);
        s.emit(Msg::ContextMenu(widget, x, y));
    });
    outer.add_controller(menu);

    // En mode sélection, toute la ligne coche.
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
    let (sel, it) = (selection.clone(), item.downgrade());
    click.connect_pressed(move |g, _, _, _| {
        let selecting = g.widget().and_then(|w| w.ancestor(gtk::ListView::static_type())).and_then(|l| l.parent()?.parent()?.parent()).is_some_and(|p| p.has_css_class("ep-selecting"));
        if let Some(it) = it.upgrade().filter(|_| selecting) {
            g.set_state(gtk::EventSequenceState::Claimed);
            toggle(&sel, it.position());
        }
    });
    outer.add_controller(click);

    // Glisser vers un dossier : toute la sélection suit si la ligne en fait partie.
    let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
    let (sel, it) = (selection.clone(), item.downgrade());
    drag.connect_prepare(move |_, _, _| {
        let it = it.upgrade()?;
        let wanted = if sel.is_selected(it.position()) { ids(&sel) } else { vec![id] };
        Some(gdk::ContentProvider::for_value(&glib::BoxedAnyObject::new(wanted).to_value()))
    });
    let (sel, it) = (selection.clone(), item.downgrade());
    drag.connect_drag_begin(move |_, drag| {
        let n = it.upgrade().filter(|it| sel.is_selected(it.position())).map_or(1, |_| sel.selection().size());
        let text = if n > 1 { format!("{n} messages") } else { "1 message".to_owned() };
        if let Ok(icon) = gtk::DragIcon::for_drag(drag).downcast::<gtk::DragIcon>() {
            icon.set_child(Some(&gtk::Label::builder().label(text).css_classes(["ep-drag"]).build()));
        }
    });
    outer.add_controller(drag);
    outer
}

fn toggle(sel: &gtk::MultiSelection, position: u32) {
    if sel.is_selected(position) {
        sel.unselect_item(position);
    } else {
        sel.select_item(position, false);
    }
}
