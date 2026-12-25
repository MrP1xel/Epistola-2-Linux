//! Logos des expéditeurs : BIMI, puis icônes du site, demandés au seul domaine de l'expéditeur.

use crate::app::Msg;
use relm4::Sender;
use relm4::gtk::{self, gdk, gdk_pixbuf, gio, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};
use webkit6::soup::{self, prelude::*};

/// Ce qu'une recherche a donné.
enum Found {
    Logo(gdk_pixbuf::Pixbuf),
    /// Le site a répondu, sans logo utilisable.
    Nothing,
    /// Personne n'a répondu, peut-être faute de réseau : rien à retenir.
    Silence,
}

const SIDE: i32 = 96;
/// Place du logo dans sa pastille ronde.
const LOGO: i32 = 62;
const MAX_BYTES: usize = 512 * 1024;
const RETRY: Duration = Duration::from_secs(7 * 86_400);
/// Les fichiers « .none » d'avant alpha.16 ne comptent plus : la recherche trouve davantage.
const NONE: &str = "rien";
const AT_ONCE: usize = 4;

/// Le logo du fournisseur ne dirait rien de la personne qui écrit.
const PERSONAL: &[&str] = &[
    "gmail.com", "googlemail.com", "outlook.com", "outlook.fr", "hotmail.com", "hotmail.fr", "live.com", "live.fr", "msn.com", "yahoo.com", "yahoo.fr",
    "ymail.com", "icloud.com", "me.com", "mac.com", "aol.com", "gmx.com", "gmx.fr", "gmx.de", "gmx.net", "web.de", "free.fr", "orange.fr", "wanadoo.fr",
    "sfr.fr", "neuf.fr", "laposte.net", "bbox.fr", "numericable.fr", "proton.me", "protonmail.com", "pm.me", "tutanota.com", "tuta.io", "yandex.com",
    "yandex.ru", "mail.ru", "zoho.com", "ik.me", "etik.com", "ikmail.com", "skynet.be", "telenet.be", "bluewin.ch", "posteo.de", "mailbox.org", "fastmail.com",
];

/// Adresse d'un fournisseur de mail, et non d'une société.
pub fn is_personal(domain: &str) -> bool {
    let domain = domain.to_lowercase();
    PERSONAL.iter().any(|p| domain.strip_suffix(p).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
}

/// Domaine de la société : « news.exemple.co.uk » donne « exemple.co.uk ».
/// Refuse les adresses IP et les noms de machines du réseau local.
///
/// `soup::tld_get_base_domain` ferait ce travail, mais sa version Rust relit une mémoire déjà libérée :
/// le nom revenait abîmé, et presque aucun logo n'était trouvé.
fn base_domain(domain: &str) -> Option<String> {
    let domain = domain.to_ascii_lowercase();
    let clean = domain.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) && domain.split('.').all(|part| !part.is_empty());
    if !clean || !epistola_core::unsubscribe::public_host(&format!("https://{domain}")) {
        return None;
    }
    let starts = std::iter::once(0).chain(domain.match_indices('.').map(|(i, _)| i + 1));
    let base = starts.map(|i| &domain[i..]).filter(|d| !soup::tld_domain_is_public_suffix(d)).next_back()?;
    Some(base.to_owned())
}

pub struct Logos {
    session: soup::Session,
    dir: PathBuf,
    /// `None` : rien trouvé, ou recherche en cours.
    known: RefCell<HashMap<String, Option<gdk::Texture>>>,
    queue: RefCell<VecDeque<String>>,
    running: Cell<usize>,
    pub enabled: Cell<bool>,
    sender: Sender<Msg>,
}

impl Logos {
    pub fn new(dir: PathBuf, enabled: bool, sender: &Sender<Msg>) -> Rc<Self> {
        let session = soup::Session::builder().timeout(6).user_agent("Mozilla/5.0").build();
        let me = Rc::new(Self { session, dir, known: RefCell::default(), queue: RefCell::default(), running: Cell::new(0), enabled: Cell::new(enabled), sender: sender.clone() });
        // De retour en ligne, les logos manqués sont cherchés de nouveau.
        let weak = Rc::downgrade(&me);
        gio::NetworkMonitor::default().connect_network_changed(move |_, available| {
            if let Some(me) = weak.upgrade().filter(|_| available) {
                me.known.borrow_mut().retain(|_, logo| logo.is_some());
                me.sender.emit(Msg::LogoFound);
            }
        });
        me
    }

    /// Logo déjà connu. Sinon il est cherché, et la liste sera prévenue.
    pub fn get(self: &Rc<Self>, domain: &str) -> Option<gdk::Texture> {
        if !self.enabled.get() {
            return None;
        }
        let domain = base_domain(domain).filter(|d| !is_personal(d))?;
        if let Some(found) = self.known.borrow().get(&domain) {
            return found.clone();
        }
        let saved = gdk::Texture::from_filename(self.dir.join(format!("{domain}.png"))).ok();
        let tried = self.dir.join(format!("{domain}.{NONE}")).metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age < RETRY));
        self.known.borrow_mut().insert(domain.clone(), saved.clone());
        if saved.is_none() && !tried {
            self.queue.borrow_mut().push_back(domain);
            self.next();
        }
        saved
    }

    fn next(self: &Rc<Self>) {
        while self.running.get() < AT_ONCE {
            let Some(domain) = self.queue.borrow_mut().pop_front() else { return };
            self.running.set(self.running.get() + 1);
            let me = self.clone();
            glib::spawn_future_local(async move {
                let found = me.fetch(&domain).await;
                if let Err(e) = me.keep(&domain, &found) {
                    tracing::warn!("logo de {domain} non gardé : {e}");
                }
                if let Found::Logo(p) = found {
                    me.known.borrow_mut().insert(domain, Some(gdk::Texture::for_pixbuf(&p)));
                    me.sender.emit(Msg::LogoFound);
                }
                me.running.set(me.running.get() - 1);
                me.next();
            });
        }
    }

    fn keep(&self, domain: &str, found: &Found) -> Result<(), Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&self.dir)?;
        let path = |ext: &str| -> PathBuf { Path::new(&self.dir).join(format!("{domain}.{ext}")) };
        match found {
            Found::Logo(p) => p.savev(path("png"), "png", &[])?,
            Found::Nothing => std::fs::write(path(NONE), "")?,
            Found::Silence => {}
        }
        Ok(())
    }

    async fn fetch(&self, domain: &str) -> Found {
        let mut urls: Vec<String> = bimi(domain).await.into_iter().collect();
        // Un refus est aussi une réponse : inutile de redemander à chaque lancement.
        let answered = Cell::new(!urls.is_empty());
        // Certains sites ne répondent qu'avec « www. ».
        for home in [format!("https://{domain}/"), format!("https://www.{domain}/")] {
            if let Some((page, base)) = self.download(&home, false, &answered).await {
                urls.extend(page_icons(&String::from_utf8_lossy(&page), &base));
                break;
            }
        }
        urls.extend([format!("https://{domain}/apple-touch-icon.png"), format!("https://www.{domain}/apple-touch-icon.png"), format!("https://{domain}/favicon.ico"), format!("https://www.{domain}/favicon.ico")]);
        for url in urls {
            let Some((data, _)) = self.download(&url, true, &answered).await else { continue };
            if let Some(p) = decode(&data).and_then(|p| round_ready(&p)) {
                return Found::Logo(p);
            }
        }
        if answered.get() { Found::Nothing } else { Found::Silence }
    }

    async fn download(&self, url: &str, image: bool, answered: &Cell<bool>) -> Option<(glib::Bytes, String)> {
        let message = soup::Message::new("GET", url).ok()?;
        let bytes = self.session.send_and_read_future(&message, glib::Priority::LOW).await.ok()?;
        answered.set(true);
        let kind = message.response_headers()?.content_type().map(|(s, _)| s.to_string());
        // Beaucoup de serveurs annoncent mal leurs images. Seule une page d'erreur est écartée ici.
        let wanted = !image || kind.as_deref() != Some("text/html");
        let ok = message.status() == soup::Status::Ok && !bytes.is_empty() && wanted && (!image || bytes.len() <= MAX_BYTES);
        let base = message.uri()?.to_str().to_string();
        ok.then_some((bytes, base))
    }
}

async fn bimi(domain: &str) -> Option<String> {
    let records = gio::Resolver::default().lookup_records_future(&format!("default._bimi.{domain}"), gio::ResolverRecordType::Txt).await.ok()?;
    records.iter().find_map(|r| {
        let text: String = r.child_value(0).iter().filter_map(|v| v.get::<String>()).collect();
        text.to_ascii_lowercase().starts_with("v=bimi1").then(|| text.split(';').filter_map(|t| t.trim().split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case("l")).map(|(_, v)| v.trim().to_owned()))?
    })
    .filter(|u| u.starts_with("https://"))
}

/// Icônes déclarées par la page d'accueil, la plus grande d'abord.
fn page_icons(html: &str, base: &str) -> Vec<String> {
    let attribute = |tag: &str, name: &str| -> Option<String> {
        let at = tag.to_ascii_lowercase().find(&format!("{name}="))? + name.len() + 1;
        let rest = &tag[at..];
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
        Some(match quote {
            Some(q) => rest[1..].split(q).next()?.to_owned(),
            None => rest.split([' ', '>']).next()?.to_owned(),
        })
    };
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(u32, String)> = Vec::new();
    for (start, _) in lower.match_indices("<link") {
        let Some(tag) = html[start..].split_inclusive('>').next() else { continue };
        let rel = attribute(tag, "rel").unwrap_or_default().to_ascii_lowercase();
        let Some(href) = attribute(tag, "href").filter(|_| rel.contains("icon") && !rel.contains("mask")) else { continue };
        let size = attribute(tag, "sizes").and_then(|s| s.split(['x', 'X']).next()?.parse().ok());
        let size = size.unwrap_or(if href.to_ascii_lowercase().ends_with(".svg") { 1024 } else if rel.contains("apple") { 180 } else { 32 });
        if let Ok(url) = glib::Uri::resolve_relative(Some(base), &href.replace("&amp;", "&"), glib::UriFlags::NONE)
            && size >= 32 && url.starts_with("https://") {
                found.push((size, url.to_string()));
            }
    }
    found.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    found.into_iter().take(4).map(|(_, u)| u).collect()
}

fn decode(data: &glib::Bytes) -> Option<gdk_pixbuf::Pixbuf> {
    let stream = gio::MemoryInputStream::from_bytes(data);
    let image = gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, SIDE * 2, SIDE * 2, true, gio::Cancellable::NONE).ok();
    // GdkPixbuf ne lit pas toujours le WebP.
    image.or_else(|| {
        let pixels = image::load_from_memory(data).ok()?.thumbnail(SIDE as u32 * 2, SIDE as u32 * 2).into_rgba8();
        let (w, h) = (pixels.width() as i32, pixels.height() as i32);
        Some(gdk_pixbuf::Pixbuf::from_bytes(&glib::Bytes::from_owned(pixels.into_raw()), gdk_pixbuf::Colorspace::Rgb, true, 8, w, h, w * 4))
    })
}

/// Logo centré sur un carré blanc, que la pastille arrondit.
fn round_ready(p: &gdk_pixbuf::Pixbuf) -> Option<gdk_pixbuf::Pixbuf> {
    let scale = f64::from(LOGO) / f64::from(p.width().max(p.height()));
    let (w, h) = (((f64::from(p.width()) * scale) as i32).max(1), ((f64::from(p.height()) * scale) as i32).max(1));
    let small = p.scale_simple(w, h, gdk_pixbuf::InterpType::Bilinear)?;
    let out = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, true, 8, SIDE, SIDE)?;
    out.fill(0xffff_ffff);
    let (x, y) = ((SIDE - w) / 2, (SIDE - h) / 2);
    small.composite(&out, x, y, w, h, x.into(), y.into(), 1.0, 1.0, gdk_pixbuf::InterpType::Bilinear, 255);
    Some(out)
}

/// Pastille d'un expéditeur : son logo, sinon ses initiales, ou une silhouette, sur une couleur qui lui est propre.
pub fn sender_avatar(name: &str, address: &str, logo: Option<&gdk::Texture>, size: i32) -> gtk::CenterBox {
    use crate::widgets::{initials, tint};
    let content: gtk::Widget = match logo {
        Some(t) => gtk::Image::builder().paintable(t).pixel_size(size).build().upcast(),
        None if initials(name).is_empty() => gtk::Image::builder().icon_name("avatar-default-symbolic").pixel_size(size / 2).build().upcast(),
        None => gtk::Label::new(Some(&initials(name))).upcast(),
    };
    let w = gtk::CenterBox::builder().css_classes(["ep-avatar", "sender"]).center_widget(&content).overflow(gtk::Overflow::Hidden).valign(gtk::Align::Center).build();
    w.set_size_request(size, size);
    if logo.is_some() {
        w.add_css_class("logo");
    } else {
        let hash = address.to_lowercase().bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
        tint(&w, crate::avatar::COLORS[hash as usize % crate::avatar::COLORS.len()]);
    }
    w
}

#[cfg(test)]
mod tests {
    use super::{base_domain, decode, is_personal, page_icons};
    use relm4::gtk::glib;

    #[test]
    fn largest_declared_icon_comes_first() {
        let html = "<LINK rel=\"icon\" href=\"/petit.png\" sizes=\"16x16\"><link href='/a.png?x=1&amp;y=2' rel='apple-touch-icon'><link rel=icon sizes=512x512 href=//cdn.test/b.png><link rel=stylesheet href=x.css>";
        assert_eq!(page_icons(html, "https://www.x.test/fr/"), ["https://cdn.test/b.png", "https://www.x.test/a.png?x=1&y=2"]);
    }

    #[test]
    fn an_icon_without_a_size_is_still_tried() {
        assert_eq!(page_icons("<link rel=\"shortcut icon\" href=\"/logo.png\">", "https://x.test/"), ["https://x.test/logo.png"]);
    }

    #[test]
    fn webp_logos_are_read() {
        let mut data = Vec::new();
        image::RgbaImage::from_pixel(300, 150, image::Rgba([200, 30, 30, 255])).write_to(&mut std::io::Cursor::new(&mut data), image::ImageFormat::WebP).unwrap();
        let p = decode(&glib::Bytes::from_owned(data)).unwrap();
        assert_eq!((p.width(), p.height()), (192, 96));
        assert!(decode(&glib::Bytes::from_static(b"<html>")).is_none());
    }

    #[test]
    fn the_company_domain_is_kept_intact() {
        for (sender, base) in [
            ("github.com", "github.com"),
            ("News.Exemple.CO.UK", "exemple.co.uk"),
            ("e.mail.fnac.com", "fnac.com"),
            ("un-nom-de-domaine-vraiment-tres-long.boutique.fr", "boutique.fr"),
        ] {
            assert_eq!(base_domain(sender).as_deref(), Some(base));
        }
        for refused in ["", "com", "co.uk", "192.168.1.1", "imprimante.local", "localhost", "a..fr", "é.fr", "x/y.fr"] {
            assert_eq!(base_domain(refused), None, "{refused}");
        }
    }

    #[test]
    fn mail_providers_are_not_companies() {
        assert!(is_personal("Gmail.com") && is_personal("mail.orange.fr"));
        assert!(!is_personal("notgmail.com") && !is_personal("exemple.test"));
    }
}
