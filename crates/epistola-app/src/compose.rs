//! Fenêtre de rédaction : texte et Markdown léger, brouillon enregistré tout seul.

use crate::app::{Msg, Shared};
use crate::widgets::*;
use epistola_core::compose::{Draft, format_addresses, parse_addresses};
use epistola_core::{Account, AccountId};
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gio, glib};
use relm4::Sender;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

struct Compose {
    window: adw::Window,
    toasts: adw::ToastOverlay,
    accounts: Vec<Account>,
    from: gtk::DropDown,
    to: gtk::Entry,
    cc: gtk::Entry,
    bcc: gtk::Entry,
    subject: gtk::Entry,
    body: gtk::TextView,
    files_box: gtk::FlowBox,
    files: RefCell<Vec<PathBuf>>,
    /// Suite d'un fil, conservée telle quelle.
    base: Draft,
    /// Dernière version enregistrée, et compte où elle l'est.
    saved: RefCell<(Draft, AccountId, Option<String>)>,
    done: Cell<bool>,
    outbox: PathBuf,
    store: Shared,
    sender: Sender<Msg>,
}

pub struct Start {
    pub account: AccountId,
    pub draft: Draft,
    /// Identifiant du brouillon repris.
    pub draft_id: Option<String>,
}

pub fn open(parent: &impl IsA<gtk::Window>, store: &Shared, outbox: PathBuf, sender: &Sender<Msg>, start: Start) {
    let accounts = store.borrow().accounts().unwrap_or_default();
    let names: Vec<&str> = accounts.iter().map(|a| a.address.as_str()).collect();
    let from = gtk::DropDown::from_strings(&names);
    from.set_selected(accounts.iter().position(|a| a.id == start.account).unwrap_or(0) as u32);
    let entry = || gtk::Entry::builder().hexpand(true).build();
    let d = &start.draft;
    let window = adw::Window::builder().title("Nouveau message").default_width(760).default_height(680).transient_for(parent).css_classes(["epistola"]).build();
    let c = Rc::new(Compose {
        window,
        toasts: adw::ToastOverlay::new(),
        accounts,
        from,
        to: entry(),
        cc: entry(),
        bcc: entry(),
        subject: entry(),
        body: gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).left_margin(20).right_margin(20).top_margin(16).bottom_margin(16).vexpand(true).build(),
        files_box: gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).margin_start(14).margin_end(14).max_children_per_line(4).build(),
        files: RefCell::new(d.attachments.clone()),
        base: d.clone(),
        saved: RefCell::new((d.clone(), start.account, start.draft_id)),
        done: Cell::new(false),
        outbox,
        store: store.clone(),
        sender: sender.clone(),
    });
    c.to.set_text(&format_addresses(&d.to));
    c.cc.set_text(&format_addresses(&d.cc));
    c.bcc.set_text(&format_addresses(&d.bcc));
    c.subject.set_text(&d.subject);
    c.body.buffer().set_text(&d.body);
    c.body.buffer().place_cursor(&c.body.buffer().start_iter());
    build(&c);
    c.window.present();
    if d.to.is_empty() { c.to.grab_focus() } else { c.body.grab_focus() };
}

fn field(name: &str, w: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::builder().css_classes(["ep-field"]).spacing(8).build();
    row.append(&gtk::Label::builder().label(name).xalign(0.0).mnemonic_widget(w).build());
    row.append(w);
    row
}

fn build(c: &Rc<Compose>) {
    let header = adw::HeaderBar::new();
    let send = gtk::Button::builder().label("Envoyer").css_classes(["ep-send"]).tooltip_text("Ctrl+Entrée").build();
    let attach = gtk::Button::builder().icon_name("mail-attachment-symbolic").tooltip_text("Joindre des fichiers").build();
    let discard = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Supprimer ce brouillon").build();
    header.pack_end(&send);
    header.pack_end(&attach);
    header.pack_start(&discard);

    let form = gtk::Box::new(gtk::Orientation::Vertical, 0);
    form.append(&field("De", &c.from));
    let to_row = field("À", &c.to);
    let more = gtk::ToggleButton::builder().label("Cc Cci").css_classes(["flat"]).valign(gtk::Align::Center).build();
    to_row.append(&more);
    form.append(&to_row);
    let copies = gtk::Box::new(gtk::Orientation::Vertical, 0);
    copies.append(&field("Cc", &c.cc));
    copies.append(&field("Cci", &c.bcc));
    let revealer = gtk::Revealer::builder().child(&copies).build();
    more.bind_property("active", &revealer, "reveal-child").sync_create().build();
    more.set_active(!c.base.cc.is_empty() || !c.base.bcc.is_empty());
    form.append(&revealer);
    form.append(&field("Objet", &c.subject));
    form.append(&gtk::ScrolledWindow::builder().child(&c.body).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build());
    form.append(&c.files_box);
    let hint = label("**gras**, *italique*, listes et liens en Markdown", &["meta"]);
    hint.set_margin_start(20);
    hint.set_margin_top(6);
    hint.set_margin_bottom(8);
    form.append(&hint);
    c.toasts.set_child(Some(&form));
    let view = adw::ToolbarView::builder().content(&c.toasts).css_classes(["ep-compose"]).build();
    view.add_top_bar(&header);
    c.window.set_content(Some(&view));
    c.show_files();
    for e in [&c.to, &c.cc, &c.bcc] {
        completion(e, &c.store);
    }

    let w = Rc::downgrade(c);
    send.connect_clicked(move |_| {
        if let Some(c) = w.upgrade() {
            c.send();
        }
    });
    let w = Rc::downgrade(c);
    discard.connect_clicked(move |_| {
        if let Some(c) = w.upgrade() {
            c.discard();
        }
    });
    let w = Rc::downgrade(c);
    attach.connect_clicked(move |_| {
        let Some(c) = w.upgrade() else { return };
        let w = Rc::downgrade(&c);
        gtk::FileDialog::builder().title("Joindre des fichiers").build().open_multiple(Some(&c.window), gio::Cancellable::NONE, move |r| {
            if let (Ok(list), Some(c)) = (r, w.upgrade()) {
                c.add_files((0..list.n_items()).filter_map(|i| list.item(i).and_downcast::<gio::File>()));
            }
        });
    });
    let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
    let w = Rc::downgrade(c);
    drop.connect_drop(move |_, value, _, _| match (value.get::<gtk::gdk::FileList>(), w.upgrade()) {
        (Ok(l), Some(c)) => {
            c.add_files(l.files().into_iter());
            true
        }
        _ => false,
    });
    c.window.add_controller(drop);

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let w = Rc::downgrade(c);
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(c) = w.upgrade() else { return glib::Propagation::Proceed };
        let ctrl = state.contains(gtk::gdk::ModifierType::CONTROL_MASK);
        match key {
            gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter if ctrl => c.send(),
            gtk::gdk::Key::w if ctrl => c.window.close(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    c.window.add_controller(keys);

    // La fenêtre garde l'état en vie ; tout se libère à sa fermeture.
    let keep = RefCell::new(Some(c.clone()));
    c.window.connect_close_request(move |_| {
        if let Some(c) = keep.borrow().as_ref()
            && !c.save() {
                return glib::Propagation::Stop;
            }
        keep.take();
        glib::Propagation::Proceed
    });
    let w = Rc::downgrade(c);
    glib::timeout_add_local(Duration::from_secs(30), move || match w.upgrade() {
        Some(c) if !c.done.get() => {
            // Une adresse à moitié tapée n'est pas une erreur à signaler ici.
            if c.draft().is_ok() {
                c.save();
            }
            glib::ControlFlow::Continue
        }
        _ => glib::ControlFlow::Break,
    });
}

impl Compose {
    fn account(&self) -> AccountId {
        self.accounts.get(self.from.selected() as usize).map_or(0, |a| a.id)
    }

    fn draft(&self) -> Result<Draft, String> {
        let list = |e: &gtk::Entry| parse_addresses(&e.text()).map_err(|bad| format!("Adresse à corriger : {bad}"));
        let b = self.body.buffer();
        Ok(Draft {
            to: list(&self.to)?,
            cc: list(&self.cc)?,
            bcc: list(&self.bcc)?,
            subject: self.subject.text().trim().into(),
            body: b.text(&b.start_iter(), &b.end_iter(), false).into(),
            attachments: self.files.borrow().clone(),
            ..self.base.clone()
        })
    }

    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
    }

    fn send(&self) {
        let draft = match self.draft() {
            Ok(d) => d,
            Err(e) => return self.toast(&e),
        };
        if draft.to.is_empty() && draft.cc.is_empty() && draft.bcc.is_empty() {
            return self.toast("Ajoute au moins un destinataire");
        }
        let account = self.account();
        let (_, saved_in, id) = self.saved.borrow().clone();
        // Brouillon enregistré sous un autre compte : il est retiré là-bas.
        let draft_id = if saved_in == account {
            id
        } else {
            self.forget(saved_in, id);
            None
        };
        self.done.set(true);
        self.sender.emit(Msg::Send { account, draft: Box::new(draft), draft_id });
        self.window.close();
    }

    fn forget(&self, account: AccountId, id: Option<String>) {
        if let Some(id) = id {
            if let Err(e) = epistola_sync::discard_draft(&mut self.store.borrow_mut(), account, &id) {
                tracing::error!("brouillon non supprimé : {e}");
            }
            self.sender.emit(Msg::QueueChanged);
        }
    }

    fn discard(&self) {
        self.done.set(true);
        let (_, account, id) = self.saved.borrow().clone();
        self.forget(account, id);
        self.window.close();
    }

    /// `false` : rien n'a pu être enregistré, la fenêtre doit rester ouverte.
    fn save(&self) -> bool {
        if self.done.get() {
            return true;
        }
        let account = self.account();
        let draft = match self.draft() {
            Ok(d) => d,
            Err(e) => {
                self.toast(&e);
                return false;
            }
        };
        let (last, saved_in, id) = self.saved.borrow().clone();
        if last == draft && saved_in == account {
            return true;
        }
        let previous = if saved_in == account {
            id
        } else {
            self.forget(saved_in, id);
            None
        };
        let result = epistola_sync::save_draft(&mut self.store.borrow_mut(), &self.outbox, account, &draft, previous);
        match result {
            Ok(id) => {
                *self.saved.borrow_mut() = (draft, account, Some(id));
                self.sender.emit(Msg::QueueChanged);
                true
            }
            Err(e) => {
                self.toast(&format!("Brouillon non enregistré : {e}"));
                false
            }
        }
    }

    fn add_files(self: &Rc<Self>, files: impl Iterator<Item = gio::File>) {
        self.files.borrow_mut().extend(files.filter_map(|f| f.path()).filter(|p| p.is_file()));
        let total: u64 = self.files.borrow().iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum();
        if total > 20 << 20 {
            self.toast("Plus de 20 Mo de pièces jointes : certains serveurs refuseront ce message");
        }
        self.show_files();
    }

    fn show_files(self: &Rc<Self>) {
        self.files_box.remove_all();
        self.files_box.set_visible(!self.files.borrow().is_empty());
        for (i, path) in self.files.borrow().iter().enumerate() {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.append(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
            row.append(&ellipsis(&path.file_name().unwrap_or_default().to_string_lossy(), &[]));
            let remove = gtk::Button::builder().icon_name("window-close-symbolic").css_classes(["flat", "circular"]).tooltip_text("Retirer").build();
            let w = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                if let Some(c) = w.upgrade() {
                    c.files.borrow_mut().remove(i);
                    c.show_files();
                }
            });
            row.append(&remove);
            self.files_box.append(&row);
        }
    }
}

/// Propose les adresses déjà utilisées pour le dernier nom en cours de frappe.
fn completion(entry: &gtk::Entry, store: &Shared) {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).build();
    let popover = gtk::Popover::builder().child(&list).autohide(false).has_arrow(false).position(gtk::PositionType::Bottom).halign(gtk::Align::Start).build();
    popover.set_parent(entry);
    entry.connect_destroy({
        let popover = popover.clone();
        move |_| popover.unparent()
    });
    let start_of_last = |text: &str| text.rfind([',', ';']).map_or(0, |i| i + 1);
    let accept = {
        let (entry, popover) = (entry.downgrade(), popover.downgrade());
        Rc::new(move |choice: &str| {
            let (Some(entry), Some(popover)) = (entry.upgrade(), popover.upgrade()) else { return };
            let text = entry.text();
            let head = text[..start_of_last(&text)].trim_end();
            entry.set_text(&format!("{head}{}{choice}, ", if head.is_empty() { "" } else { " " }));
            entry.set_position(-1);
            popover.popdown();
        })
    };
    let (l, p, store) = (list.clone(), popover.clone(), store.clone());
    entry.connect_changed(move |e| {
        let text = e.text();
        let last = text[start_of_last(&text)..].trim().to_owned();
        let found = if last.chars().count() < 2 || !e.has_focus() && e.focus_child().is_none() {
            Vec::new()
        } else {
            store.try_borrow().ok().and_then(|s| s.complete_address(&last, 6).ok()).unwrap_or_default()
        };
        l.remove_all();
        for a in &found {
            l.append(&label(&format_addresses(std::slice::from_ref(a)), &[]));
        }
        if found.is_empty() {
            p.popdown();
        } else {
            l.select_row(l.row_at_index(0).as_ref());
            p.popup();
        }
    });
    let text_of = |row: &gtk::ListBoxRow| row.child().and_downcast::<gtk::Label>().map(|l| l.label().to_string());
    let a = accept.clone();
    list.connect_row_activated(move |_, row| {
        if let Some(t) = text_of(row) {
            a(&t);
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, _| {
        use gtk::gdk::Key;
        if !popover.is_visible() {
            return glib::Propagation::Proceed;
        }
        let row = list.selected_row();
        match key {
            Key::Down | Key::Up => {
                let i = row.map_or(0, |r| r.index()) + if key == Key::Down { 1 } else { -1 };
                if let Some(r) = list.row_at_index(i) {
                    list.select_row(Some(&r));
                }
            }
            Key::Tab | Key::Return => {
                if let Some(t) = row.as_ref().and_then(text_of) {
                    accept(&t);
                }
            }
            Key::Escape => popover.popdown(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
}
