//! Fenêtre de lecture indépendante : un message entier, à part de la liste.

use crate::app::{Act, Msg, action_list};
use crate::reader::{Options, Reader};
use crate::widgets::*;
use epistola_core::MessageId;
use epistola_core::compose::ReplyKind;
use relm4::adw::prelude::*;
use relm4::gtk::prelude::{GtkWindowExt, WidgetExt};
use relm4::gtk::{self, gio, glib};
use relm4::{Sender, adw};

pub struct MessageWindow {
    pub id: MessageId,
    pub window: adw::Window,
    pub title: gtk::Label,
    pub menu: gtk::MenuButton,
    pub reader: Reader,
    pub toasts: adw::ToastOverlay,
    pub options: Options,
    pub body_error: Option<String>,
    /// Le message doit être redessiné après ce traitement.
    pub dirty: bool,
    /// Les messages émis par le lecteur reviennent à l'application, étiquetés par cette fenêtre.
    pub sender: Sender<Msg>,
}

impl MessageWindow {
    pub fn new(application: &gtk::Application, key: i64, id: MessageId, subject: &str, tx: &Sender<Msg>, app_sender: &Sender<Msg>) -> Self {
        let window = adw::Window::builder()
            .title(subject)
            .default_width(1040)
            .default_height(880)
            .width_request(560)
            .height_request(420)
            .css_classes(["epistola", "ep-compose-window"])
            .build();
        window.set_application(Some(application));
        let header = adw::HeaderBar::builder().css_classes(["ep-compose-bar"]).build();
        let title = ellipsis(subject, &["ep-sender"]);
        title.set_hexpand(true);
        header.set_title_widget(Some(&title));

        // Les actions du message sont dans la barre rouge, comme les boutons de la rédaction.
        for b in [
            icon_button("mail-reply-sender-symbolic", "Répondre (Ctrl+R)", tx, || Msg::Reply(ReplyKind::Sender)),
            icon_button("mail-reply-all-symbolic", "Répondre à tous (Ctrl+Maj+R)", tx, || Msg::Reply(ReplyKind::All)),
            icon_button("mail-forward-symbolic", "Transférer (Ctrl+L)", tx, || Msg::Reply(ReplyKind::Forward)),
        ] {
            header.pack_start(&b);
        }
        let menu = gtk::MenuButton::builder().icon_name("view-more-symbolic").css_classes(["ep-icon"]).valign(gtk::Align::Center).tooltip_text("Toutes les actions").build();
        let actions = [
            icon_button("epistola-archive-symbolic", "Archiver (E)", tx, || Msg::Act(Act::Archive)),
            icon_button("user-trash-symbolic", "Mettre à la corbeille (Suppr)", tx, || Msg::Act(Act::Trash)),
            icon_button("dialog-warning-symbolic", "Classer en Pourriel", tx, || Msg::Act(Act::Spam)),
            icon_button("epistola-flag-symbolic", "Signaler ou ne plus signaler (F)", tx, || Msg::Act(Act::ToggleFlag)),
            icon_button("epistola-unread-symbolic", "Marquer lu ou non lu (U)", tx, || Msg::Act(Act::ToggleRead)),
            icon_button("alarm-symbolic", "Rappeler plus tard (S)", tx, || Msg::PickReminder),
            icon_button("epistola-move-symbolic", "Déplacer vers un dossier (M)", tx, || Msg::PickFolder),
            icon_button("epistola-tag-symbolic", "Étiqueter (L)", tx, || Msg::PickLabel),
        ];
        // De la gauche vers la droite : archiver, corbeille, …, étiqueter, puis le menu complet.
        header.pack_end(&menu);
        for b in actions.iter().rev() {
            header.pack_end(b);
        }

        let mut reader = Reader::new(tx);
        reader.tools = false;
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&reader.root));
        let view = adw::ToolbarView::builder().content(&toasts).css_classes(["ep-compose"]).build();
        view.add_top_bar(&header);
        window.set_content(Some(&view));

        let s = app_sender.clone();
        window.connect_close_request(move |_| {
            s.emit(Msg::WindowClosed(key));
            glib::Propagation::Proceed
        });
        install_actions(&window, tx);
        install_keys(&window, tx);

        Self { id, window, title, menu, reader, toasts, options: Options::default(), body_error: None, dirty: false, sender: tx.clone() }
    }

    pub fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::new(&glib::markup_escape_text(text)));
    }
}

/// Mêmes actions que la fenêtre principale, pour le menu ⋮ du message et les raccourcis.
fn install_actions(window: &adw::Window, sender: &Sender<Msg>) {
    let group = gio::SimpleActionGroup::new();
    for (name, msg, _) in action_list() {
        let a = gio::SimpleAction::new(name, None);
        let (s, weak) = (sender.clone(), window.downgrade());
        a.connect_activate(move |_, _| {
            // Une fenêtre ouverte depuis un menu rendrait ensuite le clavier à ce menu, déjà fermé.
            let focus = weak.upgrade().and_then(|w| GtkWindowExt::focus(&w));
            if let Some(owner) = focus.and_then(|f| f.ancestor(gtk::Popover::static_type())).and_then(|p| p.parent()) {
                owner.grab_focus();
            }
            s.emit(msg.clone());
        });
        group.add_action(&a);
    }
    window.insert_action_group("win", Some(&group));
}

/// Raccourcis à une touche, muets pendant la saisie dans la réponse rapide.
fn install_keys(window: &adw::Window, sender: &Sender<Msg>) {
    let c = gtk::EventControllerKey::new();
    c.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (s, w) = (sender.clone(), window.downgrade());
    c.connect_key_pressed(move |_, key, _, state| {
        use gtk::gdk::{Key, ModifierType as M};
        let Some(window) = w.upgrade() else { return glib::Propagation::Proceed };
        let mods = state & (M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK | M::SUPER_MASK);
        let typing = GtkWindowExt::focus(&window).is_some_and(|f| f.is::<gtk::Editable>() || f.is::<gtk::TextView>());
        if typing {
            return glib::Propagation::Proceed;
        }
        let msg = if mods.is_empty() {
            match key {
                Key::e => Msg::Act(crate::app::Act::Archive),
                Key::Delete => Msg::Act(crate::app::Act::Trash),
                Key::f => Msg::Act(crate::app::Act::ToggleFlag),
                Key::u => Msg::Act(crate::app::Act::ToggleRead),
                Key::s => Msg::PickReminder,
                Key::m => Msg::PickFolder,
                Key::l => Msg::PickLabel,
                _ => return glib::Propagation::Proceed,
            }
        } else if mods == M::CONTROL_MASK {
            match key {
                Key::r => Msg::Reply(ReplyKind::Sender),
                Key::l => Msg::Reply(ReplyKind::Forward),
                Key::n => Msg::New,
                Key::w => {
                    window.close();
                    return glib::Propagation::Stop;
                }
                Key::q => Msg::Quit,
                _ => return glib::Propagation::Proceed,
            }
        } else if mods == M::SHIFT_MASK {
            match key {
                Key::Delete => Msg::Act(crate::app::Act::DeleteForever),
                _ => return glib::Propagation::Proceed,
            }
        } else if mods == M::CONTROL_MASK | M::SHIFT_MASK {
            match key {
                Key::r => Msg::Reply(ReplyKind::All),
                _ => return glib::Propagation::Proceed,
            }
        } else {
            return glib::Propagation::Proceed;
        };
        s.emit(msg);
        glib::Propagation::Stop
    });
    window.add_controller(c);
}
