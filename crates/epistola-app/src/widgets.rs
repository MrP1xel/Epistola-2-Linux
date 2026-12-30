//! Petits constructeurs partagés par les panneaux.

use crate::app::Msg;
use relm4::Sender;
use relm4::gtk::{self, prelude::*};

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(classes.to_vec()).build()
}

pub fn ellipsis(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

/// Bouton à icône seule, avec infobulle et nom accessible.
pub fn icon_button(icon: &str, tooltip: &str, sender: &Sender<Msg>, msg: impl Fn() -> Msg + 'static) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["ep-icon"]).valign(gtk::Align::Center).build();
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    on_click(&b, sender, msg);
    b
}

pub fn link_button(text: &str, sender: &Sender<Msg>, msg: impl Fn() -> Msg + 'static) -> gtk::Button {
    let b = gtk::Button::builder().label(text).css_classes(["ep-link"]).valign(gtk::Align::Center).build();
    on_click(&b, sender, msg);
    b
}

pub fn on_click(b: &gtk::Button, sender: &Sender<Msg>, msg: impl Fn() -> Msg + 'static) {
    let sender = sender.clone();
    b.connect_clicked(move |_| sender.emit(msg()));
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// À appeler avant de retirer des widgets d'une zone qui défile : si l'un d'eux a le
/// focus (un bouton qu'on vient de cliquer), GTK le donnerait au suivant, souvent le
/// corps du message, et ferait défiler jusqu'à lui.
pub fn release_focus(area: &impl IsA<gtk::Widget>) {
    if let Some(root) = area.root()
        && root.focus().is_some_and(|f| f.is_ancestor(area) || &f == area.upcast_ref::<gtk::Widget>()) {
            root.set_focus(None::<&gtk::Widget>);
        }
}

pub fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}

pub fn initials(name: &str) -> String {
    let mut words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let first = words.next().and_then(|w| w.chars().next());
    let last = words.next_back().and_then(|w| w.chars().next());
    first.into_iter().chain(last).flat_map(char::to_uppercase).collect()
}

/// Applique une couleur venue de la base à un seul widget.
pub fn tint(w: &impl IsA<gtk::Widget>, color: &str) {
    // La couleur sert aussi de nom de classe : on n'accepte que #RRGGBB.
    let hex = color.trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return;
    }
    let class = format!("ep-tint-{}", hex.to_lowercase());
    for old in w.css_classes().iter().filter(|c| c.starts_with("ep-tint-")) {
        w.remove_css_class(old);
    }
    w.add_css_class(&class);
    thread_local!(static KNOWN: std::cell::RefCell<std::collections::HashSet<String>> = Default::default());
    KNOWN.with_borrow_mut(|known| {
        if known.insert(class.clone()) {
            let css = gtk::CssProvider::new();
            css.load_from_string(&format!(".{class} {{ background: #{hex}; }}"));
            gtk::style_context_add_provider_for_display(&w.display(), &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
        }
    });
}
