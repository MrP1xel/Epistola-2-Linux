//! Panneau de lecture. Le HTML passe par une vue web verrouillée.

use crate::app::{Act, Msg};
use crate::files;
use crate::widgets::*;
use epistola_core::breach::{self, Breach};
use epistola_core::compose::{ReplyKind, format_addresses};
use epistola_core::html::{RenderOptions, render};
use epistola_core::media::{self, Media};
use epistola_core::{FolderRole, ics, mime, text, unsubscribe};
use epistola_store::{Safety, Verdict, MessageDetail, ThreadItem};
use epistola_sync::Antivirus;
use relm4::gtk::{self, gdk, gio, glib, prelude::*};
use relm4::{Sender, adw};
use std::collections::HashMap;
use webkit6::prelude::*;

/// Ce qui dépend des gestes de lecture, remis à zéro à chaque message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub images: bool,
    pub original: bool,
    pub force_text: bool,
    pub thread_open: bool,
    pub details: bool,
    pub breach_details: bool,
    pub hide_invitation: bool,
    /// Pièce jointe ouverte sous le message.
    pub preview: Option<usize>,
    /// Date de la désinscription déjà demandée à cet expéditeur.
    pub unsubscribed: Option<i64>,
}

pub struct Reader {
    pub root: gtk::Stack,
    many: gtk::Label,
    pub reply: gtk::Entry,
    reply_bar: gtk::Box,
    head: gtk::Box,
    middle: gtk::Box,
    media: gtk::Box,
    scroll: gtk::ScrolledWindow,
    /// Message affiché : un autre s'ouvre à son début, le même garde sa position.
    shown: Option<i64>,
    /// Lecteurs affichés, gardés tels quels tant que le message ne change pas.
    playing: Option<(i64, bool, Vec<Media>)>,
    tail: gtk::Box,
    web: Option<(webkit6::WebView, webkit6::NetworkSession)>,
    /// Verdicts du message affiché, et état de l'antivirus.
    pub safety: Vec<Safety>,
    pub antivirus: Antivirus,
    /// Fuites de données connues de la société qui écrit, la plus récente d'abord.
    pub breaches: Vec<Breach>,
    /// Le message affiché montre le logo de la société.
    pub has_logo: bool,
    /// Affiche les boutons d'action dans l'en-tête du message (panneau de droite) ;
    /// la fenêtre indépendante les place dans sa barre rouge.
    pub tools: bool,
    sender: Sender<Msg>,
}

impl Reader {
    pub fn new(sender: &Sender<Msg>) -> Self {
        let root = gtk::Stack::builder().css_classes(["ep-reader"]).width_request(420).hexpand(true).visible(false).build();
        let many = gtk::Label::builder().css_classes(["serif", "ep-list-title"]).build();
        root.add_named(&many, Some("many"));

        let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(22).margin_start(40).margin_bottom(26).build();
        let head = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let middle = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(20).build();
        let media = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(14).margin_top(16).visible(false).build();
        let tail = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(16).build();
        let reply_bar = gtk::Box::builder().css_classes(["ep-quickreply"]).spacing(8).valign(gtk::Align::End).vexpand(false).margin_top(18).margin_end(40).build();
        let reply = gtk::Entry::builder().hexpand(true).build();
        let send = gtk::Button::builder().label("Envoyer").css_classes(["ep-send"]).build();
        let (s, r) = (sender.clone(), reply.clone());
        let submit = move || {
            if !r.text().trim().is_empty() {
                s.emit(Msg::QuickReply(r.text().into()));
            }
        };
        let on_enter = submit.clone();
        reply.connect_activate(move |_| on_enter());
        send.connect_clicked(move |_| submit());
        reply_bar.append(&reply);
        reply_bar.append(&icon_button("view-more-horizontal-symbolic", "Continuer dans la fenêtre de rédaction", sender, || Msg::ExpandReply));
        reply_bar.append(&send);
        // Tout défile ensemble ; seule la réponse rapide reste en place.
        // La barre de défilement occupe la marge : elle ne recouvre aucun bouton.
        let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_end(40).build();
        for w in [&head, &middle, &tail, &media] {
            page.append(w);
        }
        let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&page).build();
        content.append(&scroll);
        content.append(&reply_bar);
        root.add_named(&content, Some("message"));
        Self { root, many, reply, reply_bar, head, middle, media, scroll, shown: None, playing: None, tail, web: None, safety: Vec::new(), antivirus: Antivirus::Unknown, breaches: Vec::new(), has_logo: false, tools: true, sender: sender.clone() }
    }

    /// Retire les lecteurs : le son s'arrête avec eux.
    fn stop_media(&mut self) {
        release_focus(&self.media);
        clear(&self.media);
        self.media.set_visible(false);
        self.playing = None;
    }

    fn show_media(&mut self, id: i64, found: Vec<Media>, load_now: bool) {
        let wanted = Some((id, load_now, found));
        if self.playing == wanted {
            return;
        }
        self.stop_media();
        if let Some((_, _, found)) = &wanted {
            for m in found {
                self.media.append(&crate::media::card(m, load_now, &self.sender));
            }
            self.media.set_visible(!found.is_empty());
        }
        self.playing = wanted;
    }

    /// Sans message ouvert, la liste prend toute la place.
    pub fn show_none(&mut self) {
        self.stop_media();
        self.shown = None;
        self.root.set_visible(false);
    }

    pub fn show_many(&mut self, count: usize) {
        self.stop_media();
        self.shown = None;
        self.many.set_label(&match count {
            0 => "Coche les messages à traiter".to_owned(),
            1 => "1 message sélectionné".to_owned(),
            n => format!("{n} messages sélectionnés"),
        });
        self.root.set_visible_child_name("many");
        self.root.set_visible(true);
    }

    /// `players` : charger les lecteurs tout de suite, sur demande, ou jamais.
    pub fn show(&mut self, m: &MessageDetail, thread: &[ThreadItem], o: Options, players: Option<bool>, logo: Option<&gdk::Texture>, error: Option<&str>) {
        let now = epistola_store::now();
        self.has_logo = logo.is_some();
        if self.shown.replace(m.row.id) != Some(m.row.id) {
            self.scroll.vadjustment().set_value(0.0);
        }
        for b in [&self.head, &self.middle, &self.tail] {
            release_focus(b);
            clear(b);
        }
        self.root.set_visible_child_name("message");
        self.root.set_visible(true);
        let s = &self.sender.clone();
        let spam = m.folder.role == Some(FolderRole::Spam);

        // --- En-tête
        let subject = label(if m.row.subject.is_empty() { "(sans objet)" } else { &m.row.subject }, &["serif", "ep-subject"]);
        subject.set_wrap(true);
        subject.set_lines(3);
        subject.set_ellipsize(gtk::pango::EllipsizeMode::End);
        subject.set_selectable(true);
        subject.set_focusable(false);
        self.head.append(&subject);
        let line = gtk::Box::builder().spacing(15).margin_top(10).margin_bottom(16).build();
        line.append(&crate::logos::sender_avatar(m.row.from.display(), &m.row.from.addr, logo, 50));
        let who = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).valign(gtk::Align::Center).hexpand(true).build();
        let names = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        names.append(&ellipsis(m.row.from.display(), &["ep-sender"]));
        if m.row.from.name.is_some() {
            names.append(&ellipsis(&m.row.from.addr, &["meta"]));
        }
        who.append(&names);
        let to = m.row.to.iter().map(|a| a.addr.as_str()).collect::<Vec<_>>().join(", ");
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        meta.append(&ellipsis(&format!("À : {} · {}", if to.is_empty() { "—" } else { &to }, text::full_time(m.row.date, now)), &["meta"]));
        let details = link_button(if o.details { "Masquer" } else { "Détails" }, s, || Msg::Reading(|o| o.details ^= true));
        meta.append(&details);
        who.append(&meta);
        line.append(&who);
        if self.tools {
            let tools = gtk::Box::builder().spacing(4).build();
            tools.append(&icon_button("mail-reply-sender-symbolic", "Répondre (Ctrl+R)", s, || Msg::Reply(ReplyKind::Sender)));
            tools.append(&icon_button("mail-forward-symbolic", "Transférer (Ctrl+L)", s, || Msg::Reply(ReplyKind::Forward)));
            tools.append(&icon_button("epistola-flag-symbolic", if m.row.is_flagged { "Ne plus signaler (F)" } else { "Signaler (F)" }, s, || Msg::Act(Act::ToggleFlag)));
            tools.append(&icon_button("mail-unread-symbolic", "Marquer non lu (U)", s, || Msg::Act(Act::ToggleRead)));
            tools.append(&self.menu(m, o));
            line.append(&tools);
        }
        self.head.append(&line);
        if o.details {
            let mut lines = vec![format!("De : {}", format_addresses(std::slice::from_ref(&m.row.from))), format!("À : {}", format_addresses(&m.row.to))];
            if !m.cc.is_empty() {
                lines.push(format!("Cc : {}", format_addresses(&m.cc)));
            }
            lines.push(format!("Dossier : {}", m.folder.display_name));
            if !m.labels.is_empty() {
                lines.push(format!("Étiquettes : {}", m.labels.join(", ")));
            }
            if let (Some(c), Some(r)) = (m.row.category, &m.row.reason) {
                lines.push(format!("Classement : {} ({r})", c.label()));
            }
            if let Some(id) = &m.message_id {
                lines.push(format!("Message-ID : {id}"));
            }
            let l = label(&lines.join("\n"), &["meta"]);
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l.set_selectable(true);
            l.set_margin_bottom(14);
            self.head.append(&l);
        }
        self.head.append(&gtk::Box::builder().css_classes(["ep-rule"]).build());
        self.show_breaches(o);

        let received = !matches!(m.folder.role, Some(FolderRole::Sent | FolderRole::Drafts | FolderRole::Spam | FolderRole::Trash));
        let way = unsubscribe_way(m).filter(|_| received);
        if let Some(c) = m.row.category.filter(|_| received) {
            let line = gtk::Box::builder().css_classes(["ep-why"]).spacing(4).build();
            let why = m.row.reason.as_deref().map_or(String::new(), |r| format!(" · {r}"));
            line.append(&ellipsis(&format!("Classé dans {}{why}", c.label()), &["meta"]));
            line.append(&link_button("Changer", s, || Msg::PickCategory));
            line.append(&gtk::Box::builder().hexpand(true).build());
            if let Some(t) = o.unsubscribed {
                line.append(&label(&format!("Désinscription demandée {}", text::full_time(t, now)), &["meta"]));
            } else if way.is_some() {
                let b = gtk::Button::builder().css_classes(["ep-pill"]).valign(gtk::Align::Center).build();
                b.set_child(Some(&adw::ButtonContent::builder().icon_name("epistola-unsubscribe-symbolic").label("Se désinscrire").build()));
                on_click(&b, s, || Msg::Unsubscribe);
                line.append(&b);
            }
            self.head.append(&line);
        }

        if spam {
            let reason = "Ce message est dans le Pourriel. Les images distantes sont bloquées, méfie-toi de ses liens.";
            self.head.append(&banner(reason, &[
                link_button("Pas un pourriel", s, || Msg::Act(Act::NotSpam)),
                link_button("Supprimer définitivement", s, || Msg::Act(Act::DeleteForever)),
            ]));
        }

        // --- Fil
        if let Some(last) = thread.last() {
            let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).css_classes(["ep-card"]).margin_top(20).build();
            if o.thread_open {
                for t in thread {
                    let part = gtk::Box::new(gtk::Orientation::Vertical, 3);
                    part.append(&label(&format!("{} · {}", t.from.display(), text::full_time(t.date, now)), &["ep-day-line", "meta"]));
                    let body = label(t.text.as_deref().unwrap_or(&t.snippet).trim(), &[]);
                    body.set_wrap(true);
                    body.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                    body.set_selectable(true);
                    part.append(&body);
                    card.append(&part);
                }
                card.append(&link_button("Replier le fil", s, || Msg::Reading(|o| o.thread_open = false)));
                self.head.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(280).child(&card).build());
            } else {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                let mut when = text::full_time(last.date, now);
                if let Some(c) = when.get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
                let l = ellipsis(&format!("{when} · {} — {}", last.from.display(), last.snippet), &["meta"]);
                l.set_wrap(true);
                l.set_lines(2);
                l.set_hexpand(true);
                row.append(&l);
                row.append(&link_button("Afficher le fil", s, || Msg::Reading(|o| o.thread_open = true)));
                card.append(&row);
                self.head.append(&card);
            }
        }

        // --- Corps
        let html = m.html.as_deref().filter(|_| !o.force_text);
        self.middle.set_vexpand(html.is_some());
        if let Some(e) = error {
            self.middle.append(&banner(e, &[link_button("Réessayer", s, || Msg::RetryBody)]));
        } else if m.body_state != "cached" {
            let wait = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            wait.append(&gtk::Spinner::builder().spinning(true).build());
            wait.append(&label("Téléchargement du message…", &["meta"]));
            self.middle.append(&wait);
        } else if let Some(raw) = html {
            let inline = m.eml_path.as_ref().filter(|_| raw.contains("cid:")).and_then(|p| std::fs::read(p).ok()).map(|r| mime::inline_images(&r)).unwrap_or_default();
            self.show_html(raw, &inline, o);
        } else {
            self.show_text(m.text.as_deref().unwrap_or_default());
        }

        // Jamais de contact automatique depuis le Pourriel.
        let found = match players {
            Some(_) if !spam && m.body_state == "cached" => media::find(m.html.as_deref().or(m.text.as_deref()).unwrap_or_default(), 3),
            _ => Vec::new(),
        };
        self.show_media(m.row.id, found, players == Some(true));

        self.show_files(m, o);
        let can_reply = !spam && !matches!(m.folder.role, Some(FolderRole::Drafts | FolderRole::Trash));
        self.reply_bar.set_visible(can_reply);
        let target = if m.folder.role == Some(FolderRole::Sent) { m.row.to.first().unwrap_or(&m.row.from) } else { &m.row.from };
        self.reply.set_placeholder_text(Some(&format!("Répondre à {}…", target.display())));
    }

    /// Bandeau si la société qui écrit a subi une fuite de données.
    fn show_breaches(&self, o: Options) {
        const LISTED: usize = 5;
        let (Some(last), s) = (self.breaches.first(), &self.sender) else { return };
        let more = match self.breaches.len() {
            1 => String::new(),
            n => format!(" ({n} fuites connues)"),
        };
        let toggle = link_button(if o.breach_details { "Masquer" } else { "Détails" }, s, || Msg::Reading(|o| o.breach_details ^= true));
        toggle.set_valign(gtk::Align::Start);
        let b = banner("", &[toggle]);
        if let Some(l) = b.first_child() {
            b.remove(&l);
        }
        let icon = gtk::Image::builder().icon_name("epistola-threat-symbolic").pixel_size(16).valign(gtk::Align::Start).margin_top(3).margin_end(8).build();
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).hexpand(true).valign(gtk::Align::Center).build();
        let line = |text: &str, classes: &[&str]| {
            let l = label(text, classes);
            l.set_wrap(true);
            texts.append(&l);
        };
        line(&format!("Société victime d'une fuite de données en {} : {}{more}", last.month(), last.title), &[]);
        if o.breach_details {
            for b in self.breaches.iter().take(LISTED) {
                let size = b.size().map_or(String::new(), |n| format!(" · {n}"));
                line(&format!("{}{size}\nDonnées exposées : {}", b.month(), b.exposed()), &["meta"]);
            }
            if self.breaches.len() > LISTED {
                line(&format!("Et {} plus anciennes", self.breaches.len() - LISTED), &["meta"]);
            }
            line("Ton adresse n'y figure pas forcément. Dans le doute, change le mot de passe utilisé sur ce site.", &[]);
        }
        let url = last.url();
        let source = link_button(&format!("Source : {}", breach::SOURCE), s, move || Msg::OpenLink(url.clone()));
        source.set_halign(gtk::Align::Start);
        source.add_css_class("ep-source");
        texts.append(&source);
        b.prepend(&texts);
        b.prepend(&icon);
        self.head.append(&b);
    }

    /// Pièces jointes et invitation, rafraîchies seules quand l'antivirus a fini.
    pub fn show_files(&self, m: &MessageDetail, o: Options) {
        release_focus(&self.tail);
        clear(&self.tail);
        let (now, s) = (epistola_store::now(), &self.sender);
        let spam = m.folder.role == Some(FolderRole::Spam);
        // --- Pièces jointes et invitation
        let infected = |part| self.safety.iter().any(|x| x.part == part && x.threat().is_some());
        // Une image du texte devient visible ici si elle est infectée.
        let files: Vec<_> = m.attachments.iter().filter(|a| (!a.is_inline && a.mime_type != "text/calendar") || infected(a.part)).collect();
        if !files.is_empty() {
            let raw = m.eml_path.as_ref().and_then(|p| std::fs::read(p).ok());
            let bytes = |part| raw.as_ref().and_then(|r| mime::attachment_bytes(r, part));
            if files.len() > 1 && raw.is_some() {
                let line = gtk::Box::builder().spacing(8).build();
                let count = label(&format!("{} pièces jointes", files.len()), &["meta"]);
                count.set_hexpand(true);
                line.append(&count);
                let id = m.row.id;
                line.append(&link_button("Tout enregistrer", s, move || Msg::SaveAll(id)));
                self.tail.append(&line);
            }
            let flow = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(16).row_spacing(10).homogeneous(true).min_children_per_line(1).max_children_per_line(2).build();
            for a in &files {
                flow.append(&self.file(a, m.row.id, raw.is_some() && !infected(a.part), o.preview == Some(a.part), spam));
            }
            self.tail.append(&flow);
            // Les photos se voient tout de suite, sauf dans le Pourriel.
            let photos: Vec<_> = files.iter().filter(|a| files::kind(a) == Some(files::Kind::Image) && !spam && !infected(a.part)).take(6).collect();
            if !photos.is_empty() && o.preview.is_none() {
                let row = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(10).row_spacing(10).max_children_per_line(6).min_children_per_line(photos.len().min(3) as u32).halign(gtk::Align::Start).build();
                for a in photos {
                    if let Some(p) = bytes(a.part).and_then(|b| files::thumbnail(&b)) {
                        let part = a.part;
                        let b = gtk::Button::builder().child(&p).css_classes(["ep-thumb"]).tooltip_text(&a.filename).build();
                        on_click(&b, s, move || Msg::Preview(part));
                        row.append(&b);
                    }
                }
                self.tail.append(&row);
            }
            if let Some(a) = files.iter().find(|a| o.preview == Some(a.part) && !infected(a.part))
                && let (Some(k), Some(data)) = (files::kind(a), bytes(a.part)) {
                    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).css_classes(["ep-card"]).build();
                    let line = gtk::Box::builder().spacing(8).build();
                    let name = ellipsis(&a.filename, &["ep-sender"]);
                    name.set_hexpand(true);
                    line.append(&name);
                    let part = a.part;
                    line.append(&link_button("Fermer l'aperçu", s, move || Msg::Preview(part)));
                    card.append(&line);
                    card.append(&files::preview(k, &data));
                    self.tail.append(&card);
                }
        }
        if let Some(event) = m.attachments.iter().find(|a| matches!(a.mime_type.as_str(), "text/calendar" | "application/ics")).filter(|_| !o.hide_invitation) {
            let bytes = m.eml_path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|raw| mime::attachment_bytes(&raw, event.part));
            if let Some(i) = bytes.and_then(|b| ics::parse(&String::from_utf8_lossy(&b))) {
                let (id, part) = (m.row.id, event.part);
                self.tail.append(&banner(&format!("Invitation détectée : {}", i.describe(now)), &[
                    link_button("Ajouter au calendrier", s, move || Msg::OpenAttachment(id, part)),
                    link_button("Masquer", s, || Msg::Reading(|o| o.hide_invitation = true)),
                ]));
            }
        }
    }

    fn menu(&self, m: &MessageDetail, o: Options) -> gtk::MenuButton {
        let menu = header_menu(m, o);
        gtk::MenuButton::builder().icon_name("view-more-symbolic").menu_model(&menu).css_classes(["ep-icon"]).valign(gtk::Align::Center).tooltip_text("Autres actions").build()
    }

    fn file(&self, a: &epistola_core::Attachment, id: i64, here: bool, open: bool, spam: bool) -> gtk::Box {
        let kind = match a.mime_type.as_str() {
            "application/pdf" => "PDF",
            t if t.starts_with("image/") => "Image",
            t if t.contains("spreadsheet") || t.contains("excel") => "Tableur",
            t if t.contains("wordprocessing") || t.contains("msword") => "Document",
            t if t.starts_with("text/") => "Texte",
            "message/rfc822" => "Message",
            _ => "Fichier",
        };
        let row = gtk::Box::builder().spacing(14).build();
        row.append(&gtk::CenterBox::builder().css_classes(["icon"]).center_widget(&gtk::Image::from_icon_name("x-office-document-symbolic")).build());
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).valign(gtk::Align::Center).hexpand(true).build();
        let name = gtk::Label::builder().label(&a.filename).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["name"]).tooltip_text(&a.filename).build();
        texts.append(&name);
        texts.append(&label(&format!("{kind} · {}", text::human_size(a.size)), &["meta"]));
        row.append(&texts);
        let part = a.part;
        if here && files::kind(a).is_some() {
            row.append(&icon_button("epistola-eye-symbolic", if open { "Fermer l'aperçu" } else { "Aperçu" }, &self.sender, move || Msg::Preview(part)));
        }
        let safety = self.safety.iter().find(|x| x.part == part);
        let threat = safety.and_then(Safety::threat);
        if threat.is_none() {
            row.append(&icon_button("document-open-symbolic", "Ouvrir", &self.sender, move || Msg::OpenAttachment(id, part)));
            row.append(&icon_button("document-save-symbolic", "Enregistrer sous…", &self.sender, move || Msg::SaveAttachment(id, part)));
        }
        let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["ep-file"]).spacing(9).valign(gtk::Align::Start).build();
        card.append(&row);
        card.append(&self.badge(safety));
        for w in safety.iter().flat_map(|x| &x.warnings) {
            let l = label(w, &["ep-warning"]);
            l.set_wrap(true);
            card.append(&l);
        }
        if threat.is_some() {
            card.add_css_class("threat");
            let actions = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
            if spam {
                let l = label("En quarantaine dans le Pourriel. Le fichier reste bloqué.", &["meta"]);
                l.set_wrap(true);
                actions.append(&l);
            } else {
                actions.append(&link_button("Mettre en quarantaine", &self.sender, || Msg::Act(Act::Quarantine)));
            }
            actions.append(&link_button("Supprimer le message", &self.sender, || Msg::Act(Act::Trash)));
            let anyway = link_button("Ouvrir quand même…", &self.sender, move || Msg::OpenAttachment(id, part));
            anyway.add_css_class("quiet");
            actions.append(&anyway);
            let mut child = actions.first_child();
            while let Some(c) = child {
                c.set_halign(gtk::Align::Start);
                child = c.next_sibling();
            }
            card.append(&actions);
        }
        card
    }

    /// Pastille d'état. « Aucun virus connu » n'est jamais présenté comme une garantie.
    fn badge(&self, safety: Option<&Safety>) -> gtk::Widget {
        let day = |t: i64| chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).format("%d/%m/%Y").to_string()).unwrap_or_default();
        let scan = safety.and_then(|x| x.scan.as_ref());
        let (class, icon, text, tip) = match (scan.map(|x| &x.verdict), self.antivirus) {
            (Some(Verdict::Infected(name)), _) => ("threat", "epistola-threat-symbolic", format!("Menace détectée : {name}"), "Ouverture et enregistrement bloqués".to_owned()),
            (Some(Verdict::Clean), _) => {
                let tip = format!("Analysé par ClamAV le {}. Un virus très récent peut lui échapper.", day(scan.map_or(0, |x| x.at)));
                ("safe", "epistola-safe-symbolic", "Analysé, aucun virus connu".to_owned(), tip)
            }
            (Some(Verdict::Skipped(why)), _) => ("unknown", "epistola-unscanned-symbolic", format!("Non analysé : {why}"), String::new()),
            (None, Antivirus::Ready(_) | Antivirus::Starting | Antivirus::Unknown) => ("unknown", "epistola-unscanned-symbolic", "Analyse en cours…".to_owned(), String::new()),
            (None, _) => ("unknown", "epistola-unscanned-symbolic", "Non analysé".to_owned(), "Voir les réglages de l'antivirus".to_owned()),
        };
        let line = gtk::Box::builder().spacing(5).build();
        line.append(&gtk::Image::builder().icon_name(icon).pixel_size(13).build());
        line.append(&ellipsis(&text, &[]));
        // Sans antivirus, la pastille mène au réglage qui explique comment l'installer.
        let pill: gtk::Widget = if scan.is_none() && !matches!(self.antivirus, Antivirus::Ready(_) | Antivirus::Starting | Antivirus::Unknown) {
            let b = gtk::Button::builder().child(&line).build();
            on_click(&b, &self.sender, || Msg::Security);
            b.upcast()
        } else {
            line.upcast()
        };
        pill.set_css_classes(&["ep-safety", class]);
        pill.set_halign(gtk::Align::Start);
        pill.set_tooltip_text(Some(&tip).filter(|t| !t.is_empty()).map(|t| t.as_str()));
        pill
    }

    fn show_text(&self, body: &str) {
        let l = gtk::Label::builder().xalign(0.0).yalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).selectable(true).css_classes(["ep-body"]).build();
        l.set_markup(&linkify(body.trim_end()));
        let attributes = gtk::pango::AttrList::new();
        attributes.insert(gtk::pango::AttrFloat::new_line_height(1.35));
        l.set_attributes(Some(&attributes));
        l.set_focusable(false);
        let s = self.sender.clone();
        l.connect_activate_link(move |_, uri| {
            s.emit(Msg::OpenLink(uri.to_owned()));
            glib::Propagation::Stop
        });
        let clamp = adw::Clamp::builder().maximum_size(760).tightening_threshold(760).halign(gtk::Align::Fill).child(&l).build();
        self.middle.append(&left(&clamp));
    }

    fn show_html(&mut self, raw: &str, inline: &HashMap<String, String>, o: Options) {
        let dark = adw::StyleManager::default().is_dark() && !o.original;
        let page = render(raw, inline, RenderOptions { remote_images: o.images, dark });
        if page.blocked_images {
            self.middle.append(&banner("Images distantes bloquées", &[
                link_button("Afficher", &self.sender, || Msg::Reading(|o| o.images = true)),
                link_button("Toujours pour cet expéditeur", &self.sender, || Msg::AlwaysImages),
            ]));
        }
        if self.web.is_none() {
            self.web = Some(web_view(&self.sender));
        }
        let (view, session) = self.web.as_ref().expect("créée ci-dessus");
        // Deuxième barrière : sans accord, tout le trafic part vers un port fermé.
        if o.images {
            session.set_proxy_settings(webkit6::NetworkProxyMode::Default, None);
        } else {
            let dead = webkit6::NetworkProxySettings::new(Some("http://127.0.0.1:9"), &[]);
            session.set_proxy_settings(webkit6::NetworkProxyMode::Custom, Some(&dead));
        }
        let background = if adw::StyleManager::default().is_dark() && !o.original { "#1C1611" } else { "#FFFDF6" };
        view.set_background_color(&gdk::RGBA::parse(background).expect("couleur constante"));
        view.load_html(&page.html, None);
        if let Some(parent) = view.parent().and_downcast::<gtk::Box>() {
            parent.remove(view);
        }
        self.middle.append(view);
    }

    pub fn clear_reply(&self) {
        self.reply.set_text("");
    }
}

/// Moyen de quitter la liste. Rien pour un expéditeur que le serveur dit usurpé.
pub fn unsubscribe_way(m: &MessageDetail) -> Option<unsubscribe::Way> {
    let header = m.list_unsubscribe.as_deref().filter(|_| m.row.authenticated != Some(false))?;
    let one_click = m.eml_path.as_ref().and_then(|p| std::fs::read(p).ok()).is_some_and(|raw| unsubscribe::announces_one_click(&raw));
    unsubscribe::parse(header, one_click)
}

/// Menu complet d'un message : lecture (texte, original, source) puis toutes les actions.
pub fn header_menu(m: &MessageDetail, o: Options) -> gio::Menu {
    let menu = gio::Menu::new();
    let reading = gio::Menu::new();
    if m.html.is_some() {
        reading.append(Some(if o.force_text { "Afficher la version HTML" } else { "Afficher la version texte" }), Some("win.toggle-text"));
        reading.append(Some(if o.original { "Adapter au thème sombre" } else { "Voir l'original" }), Some("win.toggle-original"));
    }
    if m.eml_path.is_some() {
        reading.append(Some("Afficher la source"), Some("win.show-source"));
    }
    menu.append_section(None, &reading);
    menu.append_section(None, &message_menu(m.folder.role));
    menu
}

/// Actions communes au menu ⋮ et au clic droit.
pub fn message_menu(role: Option<FolderRole>) -> gio::Menu {
    let menu = gio::Menu::new();
    let section = |items: &[(&str, &str)]| {
        let s = gio::Menu::new();
        for (text, action) in items {
            s.append(Some(text), Some(action));
        }
        menu.append_section(None, &s);
    };
    section(&[("Répondre", "win.reply"), ("Répondre à tous", "win.reply-all"), ("Transférer", "win.forward")]);
    if matches!(role, Some(FolderRole::Spam)) {
        section(&[("Pas un pourriel", "win.not-spam"), ("Supprimer définitivement…", "win.delete-forever")]);
    } else if matches!(role, Some(FolderRole::Trash)) {
        section(&[("Remettre en réception", "win.not-spam"), ("Supprimer définitivement…", "win.delete-forever")]);
    } else {
        section(&[("Archiver", "win.archive"), ("Corbeille", "win.trash"), ("Indésirable", "win.spam")]);
    }
    section(&[("Signaler / ne plus signaler", "win.flag"), ("Lu / non lu", "win.read"), ("Rappeler…", "win.snooze-pick")]);
    section(&[("Déplacer vers…", "win.move"), ("Étiqueter…", "win.label"), ("Classer en…", "win.classify"), ("Ajouter ou retirer des VIP", "win.vip")]);
    menu
}

fn left(child: &adw::Clamp) -> gtk::Box {
    // Colonne de lecture limitée à 760 px, alignée à gauche comme sur la maquette.
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    child.set_hexpand(true);
    child.set_halign(gtk::Align::Start);
    b.append(child);
    b
}

fn banner(text: &str, buttons: &[gtk::Button]) -> gtk::Box {
    let b = gtk::Box::builder().css_classes(["ep-warn"]).spacing(4).build();
    b.set_margin_bottom(12);
    b.set_margin_top(12);
    let l = label(text, &[]);
    l.set_wrap(true);
    l.set_hexpand(true);
    b.append(&l);
    for x in buttons {
        b.append(x);
    }
    b
}

fn web_view(sender: &Sender<Msg>) -> (webkit6::WebView, webkit6::NetworkSession) {
    let session = webkit6::NetworkSession::new_ephemeral();
    let settings = webkit6::Settings::builder()
        // Aucun script du message ne tourne : seul le nôtre mesure la hauteur de la page.
        .enable_javascript(true)
        .enable_javascript_markup(false)
        .enable_html5_database(false)
        .enable_html5_local_storage(false)
        .enable_page_cache(false)
        .enable_webgl(false)
        .enable_media(false)
        .enable_dns_prefetching(false)
        .allow_file_access_from_file_urls(false)
        .allow_universal_access_from_file_urls(false)
        .build();
    let view = webkit6::WebView::builder().network_session(&session).settings(&settings).vexpand(true).height_request(340).build();
    let s = sender.clone();
    view.connect_decide_policy(move |_, decision, kind| {
        use webkit6::{NavigationType, PolicyDecisionType};
        if kind == PolicyDecisionType::Response {
            return false;
        }
        let Some(action) = decision.downcast_ref::<webkit6::NavigationPolicyDecision>().and_then(|d| d.navigation_action()) else {
            decision.ignore();
            return true;
        };
        // Seul notre propre chargement reste dans la vue ; un clic part au navigateur.
        if kind == PolicyDecisionType::NavigationAction && action.clone().navigation_type() == NavigationType::Other {
            return false;
        }
        let mut action = action;
        if let Some(uri) = action.request().and_then(|r| r.uri())
            && action.is_user_gesture() {
                s.emit(Msg::OpenLink(uri.into()));
            }
        decision.ignore();
        true
    });
    // La vraie adresse d'un lien, visible avant de cliquer.
    let s = sender.clone();
    view.connect_mouse_target_changed(move |_, hit, _| s.emit(Msg::HoverLink(hit.link_uri().map(Into::into))));
    view.connect_context_menu(|_, menu, _| {
        use webkit6::ContextMenuAction as A;
        for item in menu.items() {
            if !matches!(item.stock_action(), A::Copy | A::SelectAll | A::CopyLinkToClipboard) {
                menu.remove(&item);
            }
        }
        menu.n_items() == 0
    });
    view.connect_load_changed(|v, e| {
        if e == webkit6::LoadEvent::Finished {
            fit(v);
        }
    });
    // La hauteur dépend de la largeur : on mesure de nouveau quand elle change.
    let width = std::cell::Cell::new(0);
    view.add_tick_callback(move |v, _| {
        if v.width() != width.replace(v.width()) && !v.is_loading() {
            fit(v);
        }
        glib::ControlFlow::Continue
    });
    (view, session)
}

const MIN_HEIGHT: i32 = 120;
/// Au-delà, le message défile dans sa propre zone.
const MAX_HEIGHT: i32 = 12_000;

/// Donne à la vue la hauteur du message, pour que la suite vienne juste après.
fn fit(view: &webkit6::WebView) {
    let v = view.clone();
    glib::spawn_future_local(async move {
        let script = "Math.ceil(document.documentElement.getBoundingClientRect().height)";
        if let Ok(h) = v.evaluate_javascript_future(script, Some("epistola"), None).await {
            v.set_height_request((h.to_double() as i32 + 12).clamp(MIN_HEIGHT, MAX_HEIGHT));
        }
    });
}

/// Échappe le texte et rend les adresses web cliquables.
pub fn linkify(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(i) = ["https://", "http://"].iter().filter_map(|p| rest.find(p)).min() {
        out += &glib::markup_escape_text(&rest[..i]);
        let tail = &rest[i..];
        let end = tail.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '«' | '»')).unwrap_or(tail.len());
        // La ponctuation finale appartient à la phrase, pas au lien.
        let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
        let safe = glib::markup_escape_text(url);
        out += &format!("<a href=\"{safe}\">{safe}</a>");
        rest = &tail[url.len()..];
    }
    out + &glib::markup_escape_text(rest)
}

#[cfg(test)]
mod tests {
    use super::linkify;

    #[test]
    fn links_are_escaped_and_trimmed() {
        assert_eq!(linkify("a < b, voir https://x.test/?a=1&b=2."), "a &lt; b, voir <a href=\"https://x.test/?a=1&amp;b=2\">https://x.test/?a=1&amp;b=2</a>.");
        assert!(linkify("<b>gras</b>").starts_with("&lt;b&gt;"));
    }
}
