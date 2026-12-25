//! Aide illustrée et page « À propos », tirées de `docs/aide.md` et de `CHANGELOG.md`.

use crate::app::Msg;
use crate::widgets::{clear, label};
use crate::{APP_ID, files, update};
use relm4::Sender;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

const GUIDE: &str = include_str!("../../../docs/aide.md");
const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");
const SOURCE: &str = "https://github.com/MrP1xel/Epistola-2-Linux";
const TWITTER: &str = "https://twitter.com/mr_p1xel";

#[derive(Debug, PartialEq, Eq)]
enum Block<'a> {
    Title(&'a str),
    Text(String),
    Item(String),
    Image { path: &'a str, caption: &'a str },
    Row(&'a str, &'a str),
}

struct Topic<'a> {
    title: &'a str,
    blocks: Vec<Block<'a>>,
    /// Texte entier, sans accents ni majuscules, pour la recherche.
    folded: String,
}

/// Le peu de Markdown utilisé par ces deux fichiers. Chaque `## ` ouvre un sujet.
fn topics(source: &str) -> Vec<Topic<'_>> {
    let mut out: Vec<Topic> = Vec::new();
    for part in source.split("\n## ").skip(1) {
        let (title, body) = part.split_once('\n').unwrap_or((part, ""));
        let mut blocks = Vec::new();
        let mut open = false;
        for line in body.lines() {
            let line = line.trim_end();
            if line.is_empty() {
                open = false;
                continue;
            }
            if let Some(t) = line.strip_prefix("### ") {
                blocks.push(Block::Title(t));
            } else if let Some(t) = line.strip_prefix("- ") {
                blocks.push(Block::Item(t.to_owned()));
            } else if let Some((caption, path)) = line.strip_prefix("![").and_then(|l| l.strip_suffix(')')).and_then(|l| l.split_once("](")) {
                blocks.push(Block::Image { path, caption });
            } else if let Some((a, b)) = line.strip_prefix("| ").and_then(|l| l.strip_suffix(" |")).and_then(|l| l.split_once(" | ")) {
                if a != "Touche" && !a.starts_with("---") {
                    blocks.push(Block::Row(a, b));
                }
            } else if let (true, Some(Block::Text(t) | Block::Item(t))) = (open, blocks.last_mut()) {
                t.push(' ');
                t.push_str(line.trim_start());
            } else {
                blocks.push(Block::Text(line.to_owned()));
            }
            open = true;
        }
        out.push(Topic { title, blocks, folded: epistola_core::text::fold(part) });
    }
    out
}

/// `**gras**`, `` `code` `` et `[lien](adresse)`, traduits pour Pango.
fn markup(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(['*', '`', '[']) {
        out += &glib::markup_escape_text(&rest[..i]);
        rest = &rest[i..];
        let span = |open: &str, close: &str| rest.strip_prefix(open).and_then(|r| r.split_once(close));
        if let Some((inner, after)) = span("**", "**") {
            out += &format!("<b>{}</b>", glib::markup_escape_text(inner));
            rest = after;
        } else if let Some((inner, after)) = span("`", "`") {
            out += &format!("<tt>{}</tt>", glib::markup_escape_text(inner));
            rest = after;
        } else if let Some((inner, (url, after))) = span("[", "](").and_then(|(t, r)| Some((t, r.split_once(')')?))) {
            out += &format!("<a href=\"{}\">{}</a>", glib::markup_escape_text(url), glib::markup_escape_text(inner));
            rest = after;
        } else {
            out += &rest[..1];
            rest = &rest[1..];
        }
    }
    out + &glib::markup_escape_text(rest)
}

fn paragraph(text: &str, sender: &Sender<Msg>) -> gtk::Label {
    let l = gtk::Label::builder().xalign(0.0).yalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).hexpand(true).selectable(true).focusable(false).css_classes(["ep-help-text"]).build();
    l.set_markup(&markup(text));
    let s = sender.clone();
    l.connect_activate_link(move |_, uri| {
        s.emit(Msg::OpenLink(uri.to_owned()));
        glib::Propagation::Stop
    });
    l
}

fn show(into: &gtk::Box, blocks: &[Block], sender: &Sender<Msg>) {
    let mut table: Option<gtk::ListBox> = None;
    for block in blocks {
        if !matches!(block, Block::Row(..)) {
            table = None;
        }
        match block {
            Block::Title(t) => {
                let l = label(t, &["ep-help-title"]);
                l.set_wrap(true);
                l.set_accessible_role(gtk::AccessibleRole::Heading);
                into.append(&l);
            }
            Block::Text(t) => into.append(&paragraph(t, sender)),
            Block::Item(t) => {
                let line = gtk::Box::builder().spacing(10).margin_start(8).build();
                line.append(&gtk::Label::builder().label("•").valign(gtk::Align::Start).css_classes(["ep-help-text"]).build());
                line.append(&paragraph(t, sender));
                into.append(&line);
            }
            Block::Image { path, caption } => {
                let data = gio::resources_lookup_data(&format!("/io/github/mrp1xel/Epistola2/{path}"), gio::ResourceLookupFlags::NONE);
                if let Some(p) = data.ok().and_then(|d| files::illustration(&d)) {
                    p.set_alternative_text(Some(caption));
                    into.append(&p);
                    let l = label(caption, &["meta", "ep-help-caption"]);
                    l.set_wrap(true);
                    into.append(&l);
                }
            }
            Block::Row(keys, what) => {
                let list = table.get_or_insert_with(|| {
                    let l = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).margin_top(6).build();
                    into.append(&l);
                    l
                });
                let row = adw::ActionRow::builder().title(markup(what)).build();
                let keys = gtk::Label::builder().label(markup(keys)).use_markup(true).css_classes(["meta"]).build();
                row.add_suffix(&keys);
                list.append(&row);
            }
        }
    }
}

/// Fenêtre à part, pour lire l'aide à côté de la boîte de réception.
pub fn open(app: &gtk::Application, sender: &Sender<Msg>) {
    const NAME: &str = "epistola-help";
    if let Some(w) = app.windows().into_iter().find(|w| w.widget_name() == NAME) {
        return w.present();
    }
    let window = adw::Window::builder().title("Aide d'Epistola").name(NAME).application(app).default_width(1080).default_height(800).width_request(700).height_request(420).css_classes(["epistola"]).build();
    let topics = Rc::new(topics(GUIDE));

    let search = gtk::SearchEntry::builder().placeholder_text("Chercher dans l'aide").margin_top(14).margin_start(14).margin_end(14).margin_bottom(8).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["navigation-sidebar"]).build();
    for t in topics.iter() {
        let l = label(t.title, &[]);
        l.set_wrap(true);
        list.append(&l);
    }
    list.set_placeholder(Some(&gtk::Label::builder().label("Rien sur ce sujet").margin_top(20).css_classes(["meta"]).build()));
    let side = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["ep-sidebar"]).width_request(270).build();
    side.append(&search);
    side.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build());

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(26).margin_bottom(40).margin_start(36).margin_end(36).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).hexpand(true).css_classes(["ep-reader"]).child(&adw::Clamp::builder().maximum_size(780).child(&content).build()).build();
    let (t, s, sc) = (topics.clone(), sender.clone(), scroll.clone());
    list.connect_row_selected(move |_, row| {
        let Some(topic) = row.and_then(|r| t.get(r.index() as usize)) else { return };
        clear(&content);
        let title = label(topic.title, &["serif", "ep-list-title"]);
        title.set_wrap(true);
        content.append(&title);
        show(&content, &topic.blocks, &s);
        sc.vadjustment().set_value(0.0);
    });
    let (t, e) = (topics, search.clone());
    list.set_filter_func(move |row| {
        let wanted = epistola_core::text::fold(&e.text());
        t.get(row.index() as usize).is_some_and(|t| wanted.split_whitespace().all(|w| t.folded.contains(w)))
    });
    let l = list.clone();
    search.connect_search_changed(move |_| {
        l.invalidate_filter();
        // Le premier sujet trouvé s'ouvre, sauf si celui à l'écran convient.
        if !l.selected_row().is_some_and(|r| r.is_child_visible()) {
            let mut i = 0;
            while let Some(r) = l.row_at_index(i) {
                if r.is_child_visible() {
                    l.select_row(Some(&r));
                    break;
                }
                i += 1;
            }
        }
    });
    let w = window.downgrade();
    search.connect_stop_search(move |e| {
        if e.text().is_empty() {
            w.upgrade().iter().for_each(|w| w.close());
        } else {
            e.set_text("");
        }
    });
    list.select_row(list.row_at_index(0).as_ref());

    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.append(&side);
    body.append(&scroll);
    let view = adw::ToolbarView::builder().content(&body).build();
    view.add_top_bar(&adw::HeaderBar::new());
    window.set_content(Some(&view));
    let keys = gtk::EventControllerKey::new();
    let w = window.downgrade();
    keys.connect_key_pressed(move |_, key, _, state| {
        let ctrl = state.contains(gtk::gdk::ModifierType::CONTROL_MASK);
        if key == gtk::gdk::Key::Escape || ctrl && key == gtk::gdk::Key::w {
            w.upgrade().iter().for_each(|w| w.close());
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    window.present();
    if let Some(r) = list.selected_row() {
        r.grab_focus();
    }
}

/// Ligne « Mises à jour » : cherche une release plus récente sur GitHub, puis l'installe.
fn update_row() -> gtk::ListBox {
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).margin_top(10).build();
    let row = adw::ActionRow::builder().title("Mises à jour").subtitle(format!("Version installée : {}", update::CURRENT)).build();
    let button = gtk::Button::builder().label("Vérifier").valign(gtk::Align::Center).build();
    row.add_suffix(&button);
    list.append(&row);
    let found: Rc<RefCell<Option<update::Release>>> = Rc::default();
    let say = |row: &adw::ActionRow, text: &str| row.set_subtitle(&glib::markup_escape_text(text));
    button.connect_clicked({
        let row = row.clone();
        move |button| {
            button.set_sensitive(false);
            let pending = found.borrow_mut().take();
            let (row, button, found) = (row.clone(), button.clone(), found.clone());
            glib::spawn_future_local(async move {
                match pending {
                    None => {
                        say(&row, "Recherche d'une nouvelle version…");
                        match gio::spawn_blocking(update::check).await.unwrap_or_else(|_| Err("recherche interrompue".into())) {
                            Ok(Some(release)) => {
                                say(&row, &format!("La version {} est disponible (installée : {})", release.version, update::CURRENT));
                                button.set_label("Mettre à jour");
                                *found.borrow_mut() = Some(release);
                            }
                            Ok(None) => {
                                say(&row, &format!("Epistola est à jour (version {})", update::CURRENT));
                                button.set_label("Vérifier à nouveau");
                            }
                            Err(e) => {
                                say(&row, &format!("Recherche impossible : {e}"));
                                button.set_label("Réessayer");
                            }
                        }
                    }
                    Some(release) => {
                        say(&row, &format!("Téléchargement de la version {}, puis installation (un mot de passe sera demandé)…", release.version));
                        let kept = release.clone();
                        match gio::spawn_blocking(move || update::install(&release)).await.unwrap_or_else(|_| Err("installation interrompue".into())) {
                            Ok(()) => {
                                say(&row, &format!("Version {} installée : ferme Epistola puis relance-le pour l'utiliser.", kept.version));
                                button.set_label("Installée");
                                return;
                            }
                            Err(e) => {
                                say(&row, &format!("{e}. Nouvelle tentative possible."));
                                button.set_label("Mettre à jour");
                                *found.borrow_mut() = Some(kept);
                            }
                        }
                    }
                }
                button.set_sensitive(true);
            });
        }
    });
    list
}

pub fn about(parent: &impl IsA<gtk::Widget>, sender: &Sender<Msg>) {
    let dialog = adw::Dialog::builder().title("À propos").content_width(560).content_height(700).build();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).margin_top(6).margin_start(28).margin_end(28).margin_bottom(28).build();
    content.append(&gtk::Image::builder().icon_name(APP_ID).pixel_size(128).build());
    let centered = |text: &str, classes: &[&str]| {
        let l = gtk::Label::builder().label(text).wrap(true).justify(gtk::Justification::Center).css_classes(classes.to_vec()).build();
        content.append(&l);
        l
    };
    centered("Epistola", &["serif", "ep-list-title"]);
    centered(&format!("Version {}", update::CURRENT), &["meta"]);
    centered("Un client mail pour Linux, écrit en Rust en partant de zéro.", &["ep-help-text"]);
    let links = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).margin_top(10).build();
    let issues = format!("{SOURCE}/issues");
    for (icon, title, detail, url) in [
        ("epistola-github-symbolic", "Code source", "github.com/MrP1xel/Epistola-2-Linux", SOURCE),
        ("epistola-twitter-symbolic", "Twitter", "@mr_p1xel", TWITTER),
        ("dialog-warning-symbolic", "Signaler un problème", "Sur la page GitHub du projet", issues.as_str()),
    ] {
        let row = adw::ActionRow::builder().title(title).subtitle(detail).activatable(true).build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
        let (s, url) = (sender.clone(), url.to_owned());
        row.connect_activated(move |_| s.emit(Msg::OpenLink(url.clone())));
        links.append(&row);
    }
    content.append(&links);
    content.append(&update_row());
    let news = label("Nouveautés", &["serif", "ep-help-heading"]);
    news.set_margin_top(18);
    content.append(&news);
    for t in topics(CHANGELOG) {
        let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).css_classes(["ep-card"]).build();
        card.append(&label(t.title, &["ep-sender"]));
        show(&card, &t.blocks, sender);
        content.append(&card);
    }
    centered("Logiciel libre, sous licence GPL-3.0 ou ultérieure.", &["meta"]).set_margin_top(8);
    let view = adw::ToolbarView::builder().content(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&content).build()).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_becomes_markup() {
        assert_eq!(markup("**A & B** puis `x<y`, 2 * 3"), "<b>A &amp; B</b> puis <tt>x&lt;y</tt>, 2 * 3");
        assert_eq!(markup("voir [ici](https://a.test/?a&b)"), "voir <a href=\"https://a.test/?a&amp;b\">ici</a>");
        let t = topics("# T\n\n## Un\n\nligne\nsuite\n\n- a\n  b\n\n![x](aide/x.webp)\n");
        assert_eq!(t[0].blocks, [Block::Text("ligne suite".into()), Block::Item("a b".into()), Block::Image { path: "aide/x.webp", caption: "x" }]);
    }

    #[test]
    fn the_guide_is_complete() {
        let guide = topics(GUIDE);
        let resources = include_str!("../../../data/epistola.gresource.xml");
        let mut shown = 0;
        for t in &guide {
            assert!(!t.blocks.is_empty(), "{}", t.title);
            for b in &t.blocks {
                if let Block::Image { path, caption } = b {
                    assert!(resources.contains(&format!("<file>{path}</file>")), "{path} n'est pas embarquée");
                    assert!(!caption.is_empty());
                    shown += 1;
                }
            }
        }
        assert_eq!(shown, resources.matches("<file>aide/").count(), "une capture embarquée ne sert pas");
        let rows: Vec<_> = guide.iter().flat_map(|t| &t.blocks).filter_map(|b| if let Block::Row(k, w) = b { Some((*k, *w)) } else { None }).collect();
        assert_eq!(rows, crate::app::SHORTCUTS, "les raccourcis de l'aide ne sont plus ceux de l'application");
    }

    #[test]
    fn the_changelog_starts_with_this_version() {
        let title = topics(CHANGELOG)[0].title.to_owned();
        assert!(title.starts_with(env!("CARGO_PKG_VERSION")), "{title}");
    }
}
