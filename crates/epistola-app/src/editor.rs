//! Zone de texte mis en forme : une vue web verrouillée et sa barre d'outils.

use crate::widgets::*;
use base64::Engine;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gdk, gdk_pixbuf, gio, glib};
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use webkit6::prelude::*;

/// Monde JavaScript de l'éditeur, séparé de celui de la page.
const WORLD: Option<&str> = Some("epistola");
const FONTS: &[&str] = &["Police", "Arial", "Verdana", "Trebuchet MS", "Georgia", "Times New Roman", "Courier New", "Comic Sans MS"];
const SIZES: &[(&str, u32)] = &[("Petit", 12), ("Normal", 15), ("Moyen", 18), ("Grand", 24), ("Très grand", 32)];
/// Lisibles sur fond clair comme sur fond sombre.
const COLORS: &[&str] = &["#C0392B", "#D35400", "#B7791F", "#2E8B57", "#148F9B", "#2F6FDE", "#7D4CDB", "#C2378A", "#7F7F7F", "#000000", "#FFFFFF"];
const HIGHLIGHTS: &[&str] = &["#FFE58A", "#FFCFA3", "#FFB8B8", "#BDE8C5", "#B9DDFB", "#E1CCF7"];

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct State {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    bullets: bool,
    numbers: bool,
    center: bool,
    right: bool,
    quote: bool,
    font: String,
    size: u32,
    image: bool,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    dirty: bool,
    state: Option<State>,
}

/// Dit si un bouton est enfoncé là où se trouve le curseur.
type Lit = fn(&State) -> bool;

pub struct Editor {
    pub view: webkit6::WebView,
    pub toolbar: gtk::Box,
    image_bar: gtk::Revealer,
    toggles: Vec<(Lit, gtk::ToggleButton)>,
    font: gtk::DropDown,
    size: gtk::DropDown,
    /// La barre suit le curseur : ces changements ne sont pas des ordres.
    quiet: Cell<bool>,
    /// Dernier contenu connu, et s'il a changé depuis.
    html: RefCell<String>,
    dirty: Cell<bool>,
    ready: Cell<bool>,
    waiting: RefCell<Vec<String>>,
}

fn js(text: &str) -> String {
    serde_json::to_string(text).expect("une chaîne se sérialise")
}

fn page(html: &str) -> String {
    let (paper, ink, link, scheme) = if adw::StyleManager::default().is_dark() { ("#2E2822", "#EFE3CB", "#EF8A76", "dark") } else { ("#FFFDF7", "#3A2C1E", "#B3312A", "light") };
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:\">\
         <style>:root{{color-scheme:{scheme}}}html{{background:{paper};color:{ink};font:15px/1.5 Inter,Cantarell,sans-serif}}body{{margin:0}}a{{color:{link}}}\
         #ed{{min-height:calc(100vh - 32px);padding:16px 20px;outline:none;overflow-wrap:anywhere}}p{{margin:0 0 1em}}img{{max-width:100%}}img.picked{{outline:2px solid {link}}}</style>\
         </head><body><div id=\"ed\" contenteditable=\"true\">{html}</div></body></html>"
    )
}

impl Editor {
    /// `attach` ouvre le choix de fichiers à joindre.
    pub fn new(html: &str, attach: impl Fn() + 'static, warn: impl Fn(String) + 'static) -> Rc<Self> {
        let settings = webkit6::Settings::builder()
            .enable_javascript(true)
            // Aucun script venu du message : seul celui d'Epistola tourne ici.
            .enable_javascript_markup(false)
            .enable_html5_database(false)
            .enable_html5_local_storage(false)
            .enable_page_cache(false)
            .enable_webgl(false)
            .enable_media(false)
            .enable_dns_prefetching(false)
            .build();
        let session = webkit6::NetworkSession::new_ephemeral();
        let dead = webkit6::NetworkProxySettings::new(Some("http://127.0.0.1:9"), &[]);
        session.set_proxy_settings(webkit6::NetworkProxyMode::Custom, Some(&dead));
        let scripts = webkit6::UserContentManager::new();
        scripts.register_script_message_handler("editor", WORLD);
        let view = webkit6::WebView::builder().network_session(&session).settings(&settings).user_content_manager(&scripts).vexpand(true).hexpand(true).build();
        view.update_property(&[gtk::accessible::Property::Label("Texte du message")]);
        view.set_background_color(&gdk::RGBA::parse(if adw::StyleManager::default().is_dark() { "#2E2822" } else { "#FFFDF7" }).expect("couleur constante"));

        let toolbar = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["ep-format"]).build();
        let row = gtk::Box::builder().spacing(1).build();
        toolbar.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&row).build());
        let font = gtk::DropDown::from_strings(FONTS);
        font.set_tooltip_text(Some("Police"));
        font.set_factory(Some(&font_names()));
        let size = gtk::DropDown::from_strings(&SIZES.iter().map(|s| s.0).collect::<Vec<_>>());
        size.set_tooltip_text(Some("Taille"));
        size.set_selected(1);
        row.append(&font);
        row.append(&size);

        type Toggle = (&'static str, &'static str, &'static str, fn(&State) -> bool);
        const STYLE: [Toggle; 4] = [
            ("bold", "Gras (Ctrl+B)", "bold", |s| s.bold),
            ("italic", "Italique (Ctrl+I)", "italic", |s| s.italic),
            ("underline", "Souligné (Ctrl+U)", "underline", |s| s.underline),
            ("strike", "Barré", "strikeThrough", |s| s.strike),
        ];
        const BLOCKS: [Toggle; 5] = [
            ("bullets", "Liste à puces", "insertUnorderedList", |s| s.bullets),
            ("numbers", "Liste numérotée", "insertOrderedList", |s| s.numbers),
            ("center", "Centrer", "justifyCenter", |s| s.center),
            ("right", "Aligner à droite", "justifyRight", |s| s.right),
            ("quote", "Citation", "", |s| s.quote),
        ];
        let button = |icon: &str, tip: &str| {
            let b = gtk::Button::builder().icon_name(format!("epistola-{icon}-symbolic")).tooltip_text(tip).css_classes(["ep-icon"]).valign(gtk::Align::Center).build();
            b.update_property(&[gtk::accessible::Property::Label(tip)]);
            b
        };
        let line = || gtk::Separator::new(gtk::Orientation::Vertical);
        let mut toggles = Vec::new();
        let mut commands = Vec::new();
        let mut add = |row: &gtk::Box, list: &[Toggle]| {
            for (icon, tip, command, active) in list {
                let b = gtk::ToggleButton::builder().icon_name(format!("epistola-{icon}-symbolic")).tooltip_text(*tip).css_classes(["ep-icon"]).valign(gtk::Align::Center).build();
                b.update_property(&[gtk::accessible::Property::Label(tip)]);
                row.append(&b);
                toggles.push((*active, b.clone()));
                commands.push((b, *command));
            }
        };
        row.append(&line());
        add(&row, &STYLE);
        let color = gtk::MenuButton::builder().icon_name("epistola-color-symbolic").tooltip_text("Couleur du texte").css_classes(["ep-icon"]).valign(gtk::Align::Center).build();
        let highlight = gtk::MenuButton::builder().icon_name("epistola-highlight-symbolic").tooltip_text("Surligner").css_classes(["ep-icon"]).valign(gtk::Align::Center).build();
        row.append(&color);
        row.append(&highlight);
        row.append(&line());
        add(&row, &BLOCKS);
        row.append(&line());
        let link = gtk::MenuButton::builder().icon_name("epistola-link-symbolic").tooltip_text("Lien (Ctrl+K)").css_classes(["ep-icon"]).valign(gtk::Align::Center).build();
        let emoji = gtk::MenuButton::builder().icon_name("epistola-emoji-symbolic").tooltip_text("Émoji").css_classes(["ep-icon"]).valign(gtk::Align::Center).build();
        let picture = button("insert-image", "Insérer une image dans le texte");
        let file = button("attach", "Joindre des fichiers");
        let clear = button("clear", "Effacer la mise en forme");
        for w in [link.upcast_ref::<gtk::Widget>(), emoji.upcast_ref(), picture.upcast_ref(), file.upcast_ref(), clear.upcast_ref()] {
            row.append(w);
        }
        let sizes = gtk::Box::builder().spacing(4).css_classes(["ep-image-bar"]).build();
        sizes.append(&label("Image :", &["meta"]));
        let image_bar = gtk::Revealer::builder().child(&sizes).build();
        toolbar.append(&image_bar);

        let e = Rc::new(Self {
            view, toolbar, image_bar, toggles, font, size,
            quiet: Cell::new(false),
            html: RefCell::new(html.to_owned()),
            dirty: Cell::new(false),
            ready: Cell::new(false),
            waiting: RefCell::default(),
        });

        for (b, command) in commands {
            let w = Rc::downgrade(&e);
            b.connect_clicked(move |_| {
                if let Some(e) = w.upgrade() {
                    if command.is_empty() { e.call("epistola.quote()") } else { e.run(command, "") }
                }
            });
        }
        let w = Rc::downgrade(&e);
        e.font.connect_selected_notify(move |d| {
            if let Some(e) = w.upgrade().filter(|e| !e.quiet.get()) {
                match d.selected() {
                    0 => e.run("fontName", "Inter, Cantarell, sans-serif"),
                    n => {
                        let name = FONTS[n as usize];
                        // Une police de secours, pour qui n'a pas celle-ci.
                        let family = match name {
                            "Georgia" | "Times New Roman" => "serif",
                            "Courier New" => "monospace",
                            _ => "sans-serif",
                        };
                        e.run("fontName", &format!("{name}, {family}"));
                    }
                }
            }
        });
        let w = Rc::downgrade(&e);
        e.size.connect_selected_notify(move |d| {
            if let (Some(e), Some((_, px))) = (w.upgrade().filter(|e| !e.quiet.get()), SIZES.get(d.selected() as usize)) {
                e.call(&format!("epistola.size({px})"));
            }
        });
        color.set_popover(Some(&e.palette(COLORS, "foreColor", "Couleur normale")));
        highlight.set_popover(Some(&e.palette(HIGHLIGHTS, "hiliteColor", "Sans surlignage")));
        link.set_popover(Some(&e.link_popover()));
        let chooser = gtk::EmojiChooser::new();
        let w = Rc::downgrade(&e);
        chooser.connect_emoji_picked(move |_, text| {
            if let Some(e) = w.upgrade() {
                e.run("insertText", text);
            }
        });
        emoji.set_popover(Some(&chooser));
        for (name, px) in [("Petite", 200), ("Moyenne", 400), ("Grande", 700), ("Taille d'origine", 0), ("Retirer", -1)] {
            let b = gtk::Button::builder().label(name).css_classes(["ep-link"]).build();
            let w = Rc::downgrade(&e);
            b.connect_clicked(move |_| {
                if let Some(e) = w.upgrade() {
                    e.call(&format!("epistola.imageWidth({px})"));
                }
            });
            sizes.append(&b);
        }
        let w = Rc::downgrade(&e);
        clear.connect_clicked(move |_| {
            if let Some(e) = w.upgrade() {
                e.run("removeFormat", "");
            }
        });
        file.connect_clicked(move |_| attach());
        let warn = Rc::new(warn);
        let w = Rc::downgrade(&e);
        picture.connect_clicked(move |b| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Images"));
            filter.add_pixbuf_formats();
            let (w, warn) = (w.clone(), warn.clone());
            let window = b.root().and_downcast::<gtk::Window>();
            gtk::FileDialog::builder().title("Insérer des images").default_filter(&filter).build().open_multiple(window.as_ref(), gio::Cancellable::NONE, move |r| {
                let (Ok(list), Some(e)) = (r, w.upgrade()) else { return };
                for path in (0..list.n_items()).filter_map(|i| list.item(i).and_downcast::<gio::File>()?.path()) {
                    if let Err(why) = e.insert_image(&path) {
                        warn(format!("Image illisible : {why}"));
                    }
                }
            });
        });

        let w = Rc::downgrade(&e);
        scripts.connect_script_message_received(Some("editor"), move |_, value| {
            let (Some(e), Ok(m)) = (w.upgrade(), serde_json::from_str::<Message>(&value.to_str())) else { return };
            if m.dirty {
                e.dirty.set(true);
            }
            if let Some(s) = m.state {
                e.show_state(&s);
            }
        });
        let w = Rc::downgrade(&e);
        e.view.connect_load_changed(move |v, event| {
            if event == webkit6::LoadEvent::Finished
                && let Some(e) = w.upgrade() {
                    v.evaluate_javascript(include_str!("../../../data/editor.js"), WORLD, None, gio::Cancellable::NONE, |r| {
                        if let Err(e) = r {
                            tracing::error!("éditeur : {e}");
                        }
                    });
                    e.ready.set(true);
                    for script in e.waiting.take() {
                        e.call(&script);
                    }
                }
        });
        // Si la vue web s'arrête, le dernier texte connu revient.
        let w = Rc::downgrade(&e);
        e.view.connect_web_process_terminated(move |v, _| {
            if let Some(e) = w.upgrade() {
                e.ready.set(false);
                v.load_html(&page(&e.html.borrow()), None);
            }
        });
        e.view.connect_decide_policy(|_, decision, kind| {
            // Un clic sur un lien, ou un fichier lâché, ne doit pas remplacer le message.
            let ours = kind != webkit6::PolicyDecisionType::NewWindowAction
                && decision.downcast_ref::<webkit6::NavigationPolicyDecision>().and_then(|d| d.navigation_action()).is_none_or(|mut a| a.request().and_then(|r| r.uri()).is_none_or(|u| u == "about:blank"));
            if !ours {
                decision.ignore();
            }
            !ours
        });
        e.view.connect_context_menu(|_, menu, _| {
            use webkit6::ContextMenuAction as A;
            for item in menu.items() {
                if !matches!(item.stock_action(), A::Copy | A::Cut | A::Paste | A::PasteAsPlainText | A::Delete | A::SelectAll | A::SpellingGuess | A::NoGuessesFound | A::IgnoreSpelling | A::LearnSpelling) {
                    menu.remove(&item);
                }
            }
            menu.n_items() == 0
        });
        if let Some(context) = e.view.context() {
            let languages: Vec<glib::GString> = glib::language_names().into_iter().filter(|l| l.len() == 5 && l.contains('_')).collect();
            let languages: Vec<&str> = languages.iter().map(|l| l.as_str()).collect();
            context.set_spell_checking_languages(&languages);
            context.set_spell_checking_enabled(!languages.is_empty());
        }
        // Une image copiée ailleurs n'arrive pas toujours comme du texte collable.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (w, open_link) = (Rc::downgrade(&e), link.clone());
        keys.connect_key_pressed(move |c, key, _, state| {
            let Some(e) = w.upgrade() else { return glib::Propagation::Proceed };
            if !state.contains(gdk::ModifierType::CONTROL_MASK) || state.contains(gdk::ModifierType::SHIFT_MASK) {
                return glib::Propagation::Proceed;
            }
            match key {
                gdk::Key::b => e.run("bold", ""),
                gdk::Key::i => e.run("italic", ""),
                gdk::Key::u => e.run("underline", ""),
                gdk::Key::k => open_link.popup(),
                gdk::Key::v => {
                    let clipboard = c.widget().expect("contrôleur attaché").clipboard();
                    let formats = clipboard.formats();
                    if !formats.contains_type(gdk::Texture::static_type()) || formats.contain_mime_type("text/html") || formats.contain_mime_type("text/plain") {
                        return glib::Propagation::Proceed;
                    }
                    clipboard.read_texture_async(gio::Cancellable::NONE, move |r| {
                        if let Ok(Some(t)) = r {
                            e.insert_uri(&fit(&t.save_to_png_bytes()).unwrap_or_default());
                        }
                    });
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        e.view.add_controller(keys);
        e.view.load_html(&page(html), None);
        e
    }

    fn call(&self, script: &str) {
        if !self.ready.get() {
            return self.waiting.borrow_mut().push(script.to_owned());
        }
        self.view.evaluate_javascript(script, WORLD, None, gio::Cancellable::NONE, |r| {
            if let Err(e) = r {
                tracing::error!("éditeur : {e}");
            }
        });
    }

    fn run(&self, command: &str, value: &str) {
        self.call(&format!("epistola.run({}, {})", js(command), js(value)));
        self.view.grab_focus();
    }

    pub fn focus(&self) {
        self.view.grab_focus();
        self.call("epistola.focus()");
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }

    /// Met la signature à la place de l'actuelle ; `auto` respecte celle retouchée à la main.
    pub fn sign(&self, signature: Option<&epistola_core::Signature>, auto: bool) {
        use epistola_core::rich;
        let (class, html) = signature.map(|s| (rich::signature_class(s.id), rich::signature_html(&s.body))).unwrap_or_default();
        self.call(&format!("epistola.sign({}, {}, {auto})", js(&class), js(&html)));
    }

    /// Contenu actuel. Sans changement depuis le début, c'est exactement celui d'origine.
    pub async fn read(&self) -> String {
        if self.dirty.get() && self.ready.get() {
            match self.view.evaluate_javascript_future("epistola.html()", WORLD, None).await {
                Ok(v) => *self.html.borrow_mut() = epistola_core::rich::clean(&v.to_str()),
                Err(e) => tracing::error!("éditeur : {e}"),
            }
        }
        self.html.borrow().clone()
    }

    pub fn insert_image(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        self.insert_uri(&fit(&glib::Bytes::from_owned(std::fs::read(path)?))?);
        Ok(())
    }

    fn insert_uri(&self, uri: &str) {
        if !uri.is_empty() {
            self.call(&format!("epistola.insertImage({})", js(uri)));
            self.view.grab_focus();
        }
    }

    fn show_state(&self, s: &State) {
        self.quiet.set(true);
        for (active, b) in &self.toggles {
            b.set_active(active(s));
        }
        self.font.set_selected(FONTS.iter().position(|f| f.eq_ignore_ascii_case(&s.font)).unwrap_or(0) as u32);
        let nearest = SIZES.iter().enumerate().min_by_key(|(_, (_, px))| px.abs_diff(if s.size == 0 { 15 } else { s.size }));
        self.size.set_selected(nearest.map_or(1, |(i, _)| i as u32));
        self.image_bar.set_reveal_child(s.image);
        self.quiet.set(false);
    }

    fn palette(self: &Rc<Self>, colors: &[&'static str], command: &'static str, none: &str) -> gtk::Popover {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let popover = gtk::Popover::builder().child(&content).build();
        let grid = gtk::Grid::builder().row_spacing(2).column_spacing(2).build();
        let choose = |value: &'static str| {
            let (w, p) = (Rc::downgrade(self), popover.downgrade());
            move |_: &gtk::Button| {
                if let (Some(e), Some(p)) = (w.upgrade(), p.upgrade()) {
                    p.popdown();
                    e.run(command, value);
                }
            }
        };
        for (i, c) in colors.iter().enumerate() {
            let dot = gtk::Box::builder().css_classes(["ep-color", "outlined"]).build();
            tint(&dot, c);
            let b = gtk::Button::builder().child(&dot).css_classes(["ep-pick"]).tooltip_text(*c).build();
            b.connect_clicked(choose(c));
            grid.attach(&b, i as i32 % 6, i as i32 / 6, 1, 1);
        }
        content.append(&grid);
        let reset = gtk::Button::builder().label(none).css_classes(["ep-link"]).build();
        // `inherit` reprend l'encre du message, quel que soit le thème de qui le lit.
        reset.connect_clicked(choose(if command == "foreColor" { "inherit" } else { "transparent" }));
        content.append(&reset);
        popover
    }

    fn link_popover(self: &Rc<Self>) -> gtk::Popover {
        let entry = gtk::Entry::builder().placeholder_text("https://… ou une adresse mail").width_chars(34).input_purpose(gtk::InputPurpose::Url).build();
        let ok = gtk::Button::builder().label("Insérer").css_classes(["ep-send"]).build();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.append(&entry);
        content.append(&ok);
        let popover = gtk::Popover::builder().child(&content).build();
        popover.connect_show({
            let entry = entry.clone();
            move |_| {
                entry.set_text("");
                entry.grab_focus();
            }
        });
        let (w, p, field) = (Rc::downgrade(self), popover.downgrade(), entry.downgrade());
        let apply = Rc::new(move || {
            let (Some(e), Some(p), Some(field)) = (w.upgrade(), p.upgrade(), field.upgrade()) else { return };
            if let Some(url) = link_target(&field.text()) {
                p.popdown();
                e.call(&format!("epistola.link({})", js(&url)));
                e.view.grab_focus();
            }
        });
        let a = apply.clone();
        entry.connect_activate(move |_| a());
        ok.connect_clicked(move |_| apply());
        popover
    }
}

/// Chaque nom de police s'affiche dans sa police.
fn font_names() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let Some(name) = item.item().and_downcast::<gtk::StringObject>().map(|s| s.string()) else { return };
        let l = gtk::Label::builder().xalign(0.0).build();
        if name == FONTS[0] {
            l.set_label("Police normale");
        } else {
            l.set_markup(&format!("<span font_family=\"{0}\">{0}</span>", glib::markup_escape_text(&name)));
        }
        item.set_child(Some(&l));
    });
    factory
}

fn link_target(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() || s.contains(char::is_whitespace) {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    Some(if ["http://", "https://", "mailto:", "tel:"].iter().any(|p| lower.starts_with(p)) {
        s.to_owned()
    } else if s.contains('@') && !s.contains('/') {
        format!("mailto:{s}")
    } else {
        format!("https://{s}")
    })
}

/// Image prête à être placée dans le texte, réduite si elle vient d'un appareil photo.
fn fit(bytes: &glib::Bytes) -> Result<String, glib::Error> {
    const SIDE: i32 = 1600;
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader.write_bytes(bytes)?;
    loader.close()?;
    let format = loader.format().and_then(|f| f.mime_types().first().cloned()).unwrap_or_default();
    let raw = |mime: &str, data: &[u8]| format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(data));
    let unreadable = || glib::Error::new(gdk_pixbuf::PixbufError::CorruptImage, "format inconnu");
    let image = loader.pixbuf().ok_or_else(unreadable)?;
    let (w, h) = (image.width(), image.height());
    let mails = matches!(format.as_str(), "image/png" | "image/jpeg" | "image/gif");
    // Une image animée ou déjà légère part telle quelle.
    if mails && (format == "image/gif" || (w.max(h) <= SIDE && bytes.len() < 1_500_000)) {
        return Ok(raw(&format, bytes));
    }
    let image = image.apply_embedded_orientation().unwrap_or(image);
    let (w, h) = (image.width(), image.height());
    let ratio = f64::from(SIDE) / f64::from(w.max(h));
    let image = if ratio < 1.0 {
        let scaled = |n: i32| ((f64::from(n) * ratio).round() as i32).max(1);
        image.scale_simple(scaled(w), scaled(h), gdk_pixbuf::InterpType::Bilinear).ok_or_else(unreadable)?
    } else {
        image
    };
    Ok(if image.has_alpha() {
        raw("image/png", &image.save_to_bufferv("png", &[])?)
    } else {
        raw("image/jpeg", &image.save_to_bufferv("jpeg", &[("quality", "86")])?)
    })
}

pub fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["png", "jpg", "jpeg", "gif", "webp"].contains(&e.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::link_target;

    #[test]
    fn links_get_a_scheme() {
        assert_eq!(link_target(" exemple.test/a ").as_deref(), Some("https://exemple.test/a"));
        assert_eq!(link_target("a@b.test").as_deref(), Some("mailto:a@b.test"));
        assert_eq!(link_target("HTTP://x.test").as_deref(), Some("HTTP://x.test"));
        assert_eq!(link_target("deux mots"), None);
    }
}
