//! Lecteur YouTube et carte Google Maps sous un message.
//!
//! Chaque lecteur a sa propre vue web, séparée de celle du message et sans
//! cookies conservés : JavaScript n'est permis qu'ici.

use crate::app::Msg;
use crate::widgets::*;
use epistola_core::html::escape;
use epistola_core::media::{Embed, Media, classify};
use relm4::gtk::{self, gdk, gio, glib, prelude::*};
use relm4::{Sender, adw};
use webkit6::prelude::*;

/// YouTube refuse un lecteur intégré sans référent.
const REFERER: &str = "https://localhost/";
const VIDEO_WIDTH: i32 = 720;
const MAP_HEIGHT: i32 = 340;

pub fn card(m: &Media, load_now: bool, sender: &Sender<Msg>) -> gtk::Box {
    let video = matches!(m.embed, Embed::Video(_));
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).css_classes(["ep-card", "ep-media"]).build();
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.append(&gtk::Image::from_icon_name(if video { "video-x-generic-symbolic" } else { "mark-location-symbolic" }));
    let title = label(if video { "Vidéo YouTube" } else { "Carte Google Maps" }, &["meta"]);
    title.set_hexpand(true);
    head.append(&title);
    let link = m.link.clone();
    let browser = link_button("Ouvrir dans le navigateur", sender, move || Msg::OpenLink(link.clone()));
    head.append(&browser);
    card.append(&head);

    if load_now {
        load(&card, m, sender);
    } else {
        let show = gtk::Button::builder().label(if video { "Afficher la vidéo" } else { "Afficher la carte" }).halign(gtk::Align::Start).build();
        show.set_tooltip_text(Some(if video { "Contacte YouTube" } else { "Contacte Google" }));
        let (m, sender, target) = (m.clone(), sender.clone(), card.downgrade());
        show.connect_clicked(move |b| {
            if let Some(card) = target.upgrade() {
                release_focus(b);
                card.remove(b);
                load(&card, &m, &sender);
            }
        });
        card.append(&show);
    }
    card
}

fn load(card: &gtk::Box, m: &Media, sender: &Sender<Msg>) {
    let view = view(sender, m.embed == Embed::ShortMap);
    match &m.embed {
        Embed::Video(url) => {
            let request = webkit6::URIRequest::new(url);
            if let Some(h) = request.http_headers() {
                h.append("Referer", REFERER);
            }
            view.set_background_color(&gdk::RGBA::BLACK);
            view.load_request(&request);
            let frame = gtk::AspectFrame::builder().ratio(16.0 / 9.0).obey_child(false).child(&view).build();
            // Largeur disponible jusqu'à VIDEO_WIDTH, hauteur en proportion.
            view.set_height_request(VIDEO_WIDTH * 9 / 16);
            let clamp = adw::Clamp::builder().maximum_size(VIDEO_WIDTH).tightening_threshold(VIDEO_WIDTH).child(&frame).build();
            let v = view.downgrade();
            clamp.add_tick_callback(move |c, _| {
                let Some(v) = v.upgrade() else { return glib::ControlFlow::Break };
                let height = c.width().min(VIDEO_WIDTH) * 9 / 16;
                if c.width() > 160 && (height - v.height_request()).abs() > 2 {
                    v.set_height_request(height);
                }
                glib::ControlFlow::Continue
            });
            card.append(&clamp);
        }
        Embed::Map(url) => {
            show_map(&view, url);
            card.append(&view);
        }
        Embed::ShortMap => {
            // Suit la redirection sans jamais afficher la page intermédiaire.
            view.connect_decide_policy(|view, decision, _| {
                let target = decision
                    .downcast_ref::<webkit6::NavigationPolicyDecision>()
                    .and_then(|d| d.navigation_action())
                    .and_then(|mut a| a.request())
                    .and_then(|r| r.uri());
                match target.and_then(|u| classify(&u)).map(|m| m.embed) {
                    Some(Embed::Map(url)) if view.uri().is_none_or(|u| u != REFERER) => {
                        decision.ignore();
                        // Hors du rappel : la vue refuse un chargement pendant sa décision.
                        let view = view.clone();
                        glib::idle_add_local_once(move || show_map(&view, &url));
                        true
                    }
                    _ => false,
                }
            });
            view.load_uri(&m.link);
            card.append(&view);
        }
    }
}

fn show_map(view: &webkit6::WebView, url: &str) {
    let html = format!(
        "<!DOCTYPE html><meta name=referrer content=strict-origin-when-cross-origin><style>html,body{{margin:0;height:100%;overflow:hidden}}\
         iframe{{border:0;width:100%;height:100%;display:block}}</style><iframe src=\"{}\" allowfullscreen></iframe>",
        escape(url)
    );
    view.load_html(&html, Some(REFERER));
}

/// `redirected` : la vue interrompt elle-même son premier chargement.
fn view(sender: &Sender<Msg>, redirected: bool) -> webkit6::WebView {
    let settings = webkit6::Settings::builder()
        .enable_javascript(true)
        .enable_fullscreen(true)
        .enable_html5_database(false)
        .enable_html5_local_storage(false)
        .javascript_can_open_windows_automatically(false)
        .media_playback_requires_user_gesture(true)
        .build();
    let session = webkit6::NetworkSession::new_ephemeral();
    let view = webkit6::WebView::builder().network_session(&session).settings(&settings).hexpand(true).height_request(MAP_HEIGHT).build();
    view.connect_context_menu(|_, _, _| true);
    let s = sender.clone();
    view.connect_decide_policy(move |_, decision, kind| {
        use webkit6::{NavigationType, PolicyDecisionType};
        let Some(mut action) = decision.downcast_ref::<webkit6::NavigationPolicyDecision>().and_then(|d| d.navigation_action()) else { return false };
        // Un clic qui quitterait le lecteur s'ouvre dans le navigateur.
        let leaves = kind == PolicyDecisionType::NewWindowAction || (action.navigation_type() == NavigationType::LinkClicked && action.frame_name().is_none_or(|f| f.is_empty()));
        if leaves {
            if let Some(uri) = action.request().and_then(|r| r.uri()).filter(|_| action.is_user_gesture()) {
                s.emit(Msg::OpenLink(uri.into()));
            }
            decision.ignore();
        }
        leaves
    });
    // Sans réseau, un carré noir n'expliquerait rien.
    view.connect_load_failed(move |view, _, _, error| {
        if error.matches(webkit6::NetworkError::Cancelled) || (redirected && error.matches(webkit6::PolicyError::FrameLoadInterruptedByPolicyChange)) || error.matches(gio::IOErrorEnum::Cancelled) {
            return true;
        }
        if let Some(parent) = view.parent() {
            let text = label("Chargement impossible. Le bouton ci-dessus ouvre le lien dans le navigateur.", &["meta"]);
            if let Some(card) = view.ancestor(gtk::Box::static_type()).and_downcast::<gtk::Box>() {
                card.append(&text);
            }
            parent.set_visible(parent.is::<gtk::Box>());
            view.set_visible(false);
        }
        true
    });
    // La molette fait défiler le message ; Ctrl + molette reste à la carte.
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let v = view.downgrade();
    wheel.connect_scroll(move |c, _, dy| {
        let scroll = v.upgrade().and_then(|v| v.ancestor(gtk::ScrolledWindow::static_type())).and_downcast::<gtk::ScrolledWindow>();
        match scroll {
            Some(sw) if !c.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) => {
                let a = sw.vadjustment();
                let step = if c.unit() == gdk::ScrollUnit::Surface { 1.0 } else { a.page_size().powf(2.0 / 3.0) };
                a.set_value(a.value() + dy * step);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    view.add_controller(wheel);
    view
}
