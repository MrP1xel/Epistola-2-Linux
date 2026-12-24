//! Fenêtre de rédaction : texte mis en forme, brouillon enregistré tout seul.

use crate::app::{Msg, Shared};
use crate::editor::{Editor, is_image};
use crate::widgets::*;
use epistola_core::compose::{Draft, format_addresses, parse_addresses};
use epistola_core::{Account, AccountId, Signature, rich};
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
    editor: Rc<Editor>,
    /// Texte repris au dernier passage par l'éditeur.
    html: RefCell<Option<String>>,
    files_box: gtk::FlowBox,
    files: RefCell<Vec<PathBuf>>,
    /// Suite d'un fil, conservée telle quelle.
    base: Draft,
    /// Dernière version enregistrée, et compte où elle l'est.
    saved: RefCell<(Draft, AccountId, Option<String>)>,
    done: Cell<bool>,
    signatures: Vec<Signature>,
    signature: gtk::DropDown,
    quiet: Cell<bool>,
    outbox: PathBuf,
    store: Shared,
    sender: Sender<Msg>,
}

pub struct Start {
    pub account: AccountId,
    pub draft: Draft,
    /// Identifiant du brouillon repris.
    pub draft_id: Option<String>,
    /// Contient du texte qu'aucun brouillon ne garde encore.
    pub unsaved: bool,
}

pub fn open(parent: &impl IsA<gtk::Window>, store: &Shared, outbox: PathBuf, sender: &Sender<Msg>, start: Start) {
    let accounts = store.borrow().accounts().unwrap_or_default();
    let names: Vec<&str> = accounts.iter().map(|a| a.address.as_str()).collect();
    let from = gtk::DropDown::from_strings(&names);
    from.set_selected(accounts.iter().position(|a| a.id == start.account).unwrap_or(0) as u32);
    let entry = || gtk::Entry::builder().hexpand(true).build();
    let d = &start.draft;
    let window = adw::Window::builder().title("Nouveau message").default_width(840).default_height(740).css_classes(["epistola", "ep-compose-window"]).build();
    // Une vraie fenêtre à part : elle se déplace, se réduit et a sa place dans la barre des tâches.
    window.set_application(parent.application().as_ref());
    let signatures = store.borrow().signatures().unwrap_or_default();
    let mut signature_names = vec!["Sans signature"];
    signature_names.extend(signatures.iter().map(|s| s.name.as_str()));
    let signature = gtk::DropDown::from_strings(&signature_names);
    let html = match &d.html {
        Some(h) => rich::clean(h),
        None => rich::from_text(&d.body, &signatures),
    };
    let present = signatures.iter().position(|s| html.contains(&format!("class=\"{}\"", rich::signature_class(s.id))));
    signature.set_selected(present.map_or(0, |i| i as u32 + 1));
    let c = Rc::new_cyclic(|me: &std::rc::Weak<Compose>| Compose {
        window,
        toasts: adw::ToastOverlay::new(),
        accounts,
        from,
        to: entry(),
        cc: entry(),
        bcc: entry(),
        subject: entry(),
        editor: Editor::new(
            &html,
            {
                let me = me.clone();
                move || me.upgrade().iter().for_each(Compose::pick_files)
            },
            {
                let me = me.clone();
                move |text| me.upgrade().iter().for_each(|c| c.toast(&text))
            },
        ),
        html: RefCell::new(Some(html)),
        files_box: gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).margin_start(14).margin_end(14).max_children_per_line(4).build(),
        files: RefCell::new(d.attachments.clone()),
        base: d.clone(),
        saved: RefCell::new((if start.unsaved { Draft::default() } else { d.clone() }, start.account, start.draft_id)),
        done: Cell::new(false),
        signatures,
        signature,
        quiet: Cell::new(false),
        outbox,
        store: store.clone(),
        sender: sender.clone(),
    });
    c.to.set_text(&format_addresses(&d.to));
    c.cc.set_text(&format_addresses(&d.cc));
    c.bcc.set_text(&format_addresses(&d.bcc));
    c.subject.set_text(&d.subject);
    if !start.unsaved && let Ok(d) = c.draft() {
        // Ce que contient la fenêtre avant qu'on y touche.
        c.saved.borrow_mut().0 = d;
    }
    build(&c);
    c.window.present();
    if d.to.is_empty() {
        c.to.grab_focus();
    } else {
        c.editor.focus();
    }
}

fn field(name: &str, w: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::builder().css_classes(["ep-field"]).spacing(8).build();
    row.append(&gtk::Label::builder().label(name).xalign(0.0).mnemonic_widget(w).build());
    row.append(w);
    row
}

fn build(c: &Rc<Compose>) {
    let header = adw::HeaderBar::builder().css_classes(["ep-compose-bar"]).build();
    let title = if c.base.in_reply_to.is_some() { "Réponse" } else if c.base.subject.starts_with("Tr: ") { "Transfert" } else { "Nouveau message" };
    c.window.set_title(Some(title));
    let send = gtk::Button::builder().label("Envoyer").css_classes(["ep-send"]).tooltip_text("Ctrl+Entrée").build();
    let attach = gtk::Button::builder().icon_name("mail-attachment-symbolic").tooltip_text("Joindre des fichiers").build();
    let discard = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Supprimer ce brouillon").build();
    let later = gtk::Button::builder().icon_name("epistola-scheduled-symbolic").tooltip_text("Programmer l'envoi").build();
    later.update_property(&[gtk::accessible::Property::Label("Programmer l'envoi")]);
    header.pack_end(&send);
    header.pack_end(&later);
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
    form.append(&c.editor.toolbar);
    form.append(&c.editor.view);
    form.append(&c.files_box);
    let foot = gtk::Box::builder().css_classes(["ep-compose-foot"]).spacing(8).build();
    let hint = ellipsis("Glisse une image dans le texte, ou un fichier pour le joindre", &["meta"]);
    hint.set_hexpand(true);
    foot.append(&hint);
    foot.append(&gtk::Label::builder().label("Signature").css_classes(["meta"]).mnemonic_widget(&c.signature).build());
    foot.append(&c.signature);
    let manage = gtk::Button::builder().icon_name("document-edit-symbolic").tooltip_text("Gérer les signatures").css_classes(["flat"]).build();
    on_click(&manage, &c.sender, || Msg::Signatures);
    foot.append(&manage);
    form.append(&foot);
    c.toasts.set_child(Some(&form));
    let view = adw::ToolbarView::builder().content(&c.toasts).css_classes(["ep-compose"]).build();
    view.add_top_bar(&header);
    c.window.set_content(Some(&view));
    c.show_files();
    for e in [&c.to, &c.cc, &c.bcc] {
        completion(e, &c.store);
    }

    let w = Rc::downgrade(c);
    c.signature.connect_selected_notify(move |d| {
        if let Some(c) = w.upgrade().filter(|c| !c.quiet.get()) {
            c.editor.sign((d.selected() as usize).checked_sub(1).and_then(|i| c.signatures.get(i)), false);
        }
    });
    let w = Rc::downgrade(c);
    let before = Cell::new(c.account());
    c.from.connect_selected_notify(move |_| {
        let Some(c) = w.upgrade() else { return };
        let default = |a: AccountId| {
            let s = c.store.borrow().default_signature(a).ok().flatten();
            s.and_then(|s| c.signatures.iter().position(|k| k.id == s.id)).map_or(0, |i| i as u32 + 1)
        };
        let (old, new) = (default(before.replace(c.account())), default(c.account()));
        // Une signature choisie exprès reste en place.
        if old != new && old == c.signature.selected() {
            c.quiet.set(true);
            c.signature.set_selected(new);
            c.quiet.set(false);
            c.editor.sign((new as usize).checked_sub(1).and_then(|i| c.signatures.get(i)), true);
        }
    });
    let w = Rc::downgrade(c);
    send.connect_clicked(move |_| {
        if let Some(c) = w.upgrade() {
            c.with_text(|c| c.send(None));
        }
    });
    let w = Rc::downgrade(c);
    later.connect_clicked(move |_| {
        let Some(c) = w.upgrade() else { return };
        let w = w.clone();
        crate::dialogs::pick_time(&c.window, "Programmer l'envoi", "Envoyer à cette date", crate::later::moments(), move |t| {
            if let Some(c) = w.upgrade() {
                c.with_text(move |c| c.send(Some(t)));
            }
        });
    });
    let w = Rc::downgrade(c);
    discard.connect_clicked(move |_| {
        if let Some(c) = w.upgrade() {
            c.discard();
        }
    });
    let w = Rc::downgrade(c);
    attach.connect_clicked(move |_| {
        if let Some(c) = w.upgrade() {
            c.pick_files();
        }
    });
    let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
    // Avant la vue web, qui ouvrirait le fichier à la place du message.
    drop.set_propagation_phase(gtk::PropagationPhase::Capture);
    let w = Rc::downgrade(c);
    drop.connect_drop(move |_, value, x, y| match (value.get::<gtk::gdk::FileList>(), w.upgrade()) {
        (Ok(l), Some(c)) => {
            let in_text = c.window.compute_point(&c.editor.view, &gtk::graphene::Point::new(x as f32, y as f32)).is_some_and(|p| c.editor.view.contains(p.x().into(), p.y().into()));
            let (images, others): (Vec<_>, Vec<_>) = l.files().into_iter().partition(|f| in_text && f.path().is_some_and(|p| is_image(&p)));
            for path in images.iter().filter_map(|f| f.path()) {
                if let Err(e) = c.editor.insert_image(&path) {
                    c.toast(&format!("Image illisible : {e}"));
                }
            }
            c.add_files(others.into_iter());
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
            gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter if ctrl => c.with_text(|c| c.send(None)),
            gtk::gdk::Key::w if ctrl => c.window.close(),
            gtk::gdk::Key::F1 => c.sender.emit(Msg::Help),
            // L'éditeur garderait ce raccourci pour lui.
            gtk::gdk::Key::q if ctrl => c.sender.emit(Msg::Quit),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    c.window.add_controller(keys);

    // La fenêtre garde l'état en vie ; tout se libère à sa fermeture.
    let keep = RefCell::new(Some(c.clone()));
    let sender = c.sender.clone();
    c.window.connect_close_request(move |_| {
        if let Some(c) = keep.borrow().as_ref()
            && !c.done.get() {
                // Le texte se lit d'abord dans l'éditeur ; la fenêtre se referme ensuite.
                c.with_text(|c| {
                    if c.save() {
                        c.done.set(true);
                        c.window.close();
                    } else {
                        c.sender.emit(Msg::ComposeStays);
                    }
                });
                return glib::Propagation::Stop;
            }
        keep.take();
        sender.emit(Msg::ComposeClosed);
        glib::Propagation::Proceed
    });
    let w = Rc::downgrade(c);
    let turns = Cell::new(0);
    glib::timeout_add_local(Duration::from_secs(5), move || match w.upgrade() {
        Some(c) if !c.done.get() => {
            turns.set((turns.get() + 1) % 6);
            let save = turns.get() == 0;
            if save || c.editor.is_dirty() {
                c.with_text(move |c| {
                    // Une adresse à moitié tapée n'est pas une erreur à signaler ici.
                    if save && !c.done.get() && c.draft().is_ok() {
                        c.save();
                    }
                });
            }
            glib::ControlFlow::Continue
        }
        _ => glib::ControlFlow::Break,
    });
}

impl Compose {
    /// Relit l'éditeur, puis continue avec un `draft` à jour.
    fn with_text(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>) + 'static) {
        let c = self.clone();
        glib::spawn_future_local(async move {
            let html = c.editor.read().await;
            *c.html.borrow_mut() = Some(html);
            then(&c);
        });
    }

    fn pick_files(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        gtk::FileDialog::builder().title("Joindre des fichiers").build().open_multiple(Some(&self.window), gio::Cancellable::NONE, move |r| {
            if let (Ok(list), Some(c)) = (r, w.upgrade()) {
                c.add_files((0..list.n_items()).filter_map(|i| list.item(i).and_downcast::<gio::File>()));
            }
        });
    }

    fn account(&self) -> AccountId {
        self.accounts.get(self.from.selected() as usize).map_or(0, |a| a.id)
    }

    fn draft(&self) -> Result<Draft, String> {
        let list = |e: &gtk::Entry| parse_addresses(&e.text()).map_err(|bad| format!("Adresse à corriger : {bad}"));
        Ok(Draft {
            to: list(&self.to)?,
            cc: list(&self.cc)?,
            bcc: list(&self.bcc)?,
            subject: self.subject.text().trim().into(),
            body: rich::to_text(self.html.borrow().as_deref().unwrap_or_default()),
            html: self.html.borrow().clone(),
            attachments: self.files.borrow().clone(),
            ..self.base.clone()
        })
    }

    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
    }

    /// `at` : heure d'un envoi programmé.
    fn send(self: &Rc<Self>, at: Option<i64>) {
        if self.done.get() {
            return;
        }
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
        self.sender.emit(Msg::Send { account, draft: Box::new(draft), draft_id, at });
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
        let inside = self.html.borrow().as_ref().map_or(0, |h| h.len() as u64 * 3 / 4);
        let total: u64 = inside + self.files.borrow().iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum::<u64>();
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
    let left = popover.downgrade();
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
    // Sans quoi la suggestion resterait devant l'objet.
    let focus = gtk::EventControllerFocus::new();
    focus.connect_leave(move |_| {
        left.upgrade().iter().for_each(|p| p.popdown());
    });
    entry.add_controller(focus);
}
