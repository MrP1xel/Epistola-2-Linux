//! Pièces jointes : vignettes, aperçu dans le panneau de lecture, enregistrement groupé.

use epistola_core::Attachment;
use relm4::gtk::{self, gdk, gio, glib, prelude::*};
use std::path::{Path, PathBuf};
use webkit6::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Pdf,
    Text,
}

const MAX_IMAGE: i64 = 20 << 20;
const MAX_TEXT: usize = 200_000;

/// Ce qu'Epistola sait montrer sans autre application.
pub fn kind(a: &Attachment) -> Option<Kind> {
    let ext = a.filename.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match (a.mime_type.as_str(), ext.as_str()) {
        ("image/png" | "image/jpeg" | "image/jpg" | "image/pjpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/tiff", _) | (_, "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "bmp" | "tif" | "tiff") => (a.size <= MAX_IMAGE).then_some(Kind::Image),
        ("application/pdf", _) | (_, "pdf") => Some(Kind::Pdf),
        ("text/html", _) | (_, "html" | "htm" | "svg") => None,
        (t, _) if t.starts_with("text/") => Some(Kind::Text),
        (_, "txt" | "csv" | "log" | "md" | "json" | "xml") => Some(Kind::Text),
        _ => None,
    }
}

/// Image prête à afficher, redressée comme le téléphone l'a prise et réduite à `side` pixels.
fn texture(data: &[u8], side: u32) -> Option<gdk::Texture> {
    use image::{DynamicImage, ImageDecoder, ImageReader};
    let read = || {
        let mut decoder = ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?.into_decoder().ok()?;
        let turn = decoder.orientation().ok()?;
        let mut image = DynamicImage::from_decoder(decoder).ok()?;
        if image.width().max(image.height()) > side {
            image = image.thumbnail(side, side);
        }
        image.apply_orientation(turn);
        let pixels = image.into_rgba8();
        let (w, h) = pixels.dimensions();
        let bytes = glib::Bytes::from_owned(pixels.into_raw());
        Some(gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, w as usize * 4).upcast())
    };
    read().or_else(|| gdk::Texture::from_bytes(&glib::Bytes::from(data)).ok())
}

fn picture(data: &[u8], height: i32) -> Option<gtk::Picture> {
    let texture = texture(data, height as u32 * 3)?;
    let height = height.min(texture.height());
    Some(gtk::Picture::builder().paintable(&texture).content_fit(gtk::ContentFit::ScaleDown).can_shrink(true).height_request(height).halign(gtk::Align::Start).build())
}

/// Capture d'écran de l'aide : prise à l'échelle 2, montrée à sa taille réelle si la place le permet.
pub fn illustration(data: &[u8]) -> Option<gtk::Picture> {
    let texture = texture(data, 4000)?;
    let p = gtk::Picture::builder().paintable(&texture).content_fit(gtk::ContentFit::ScaleDown).can_shrink(true).halign(gtk::Align::Start).css_classes(["ep-shot"]).build();
    let (w, h) = (texture.width() / 2, texture.height() / 2);
    let shown = w.min(708);
    p.set_size_request(shown, h * shown / w);
    Some(p)
}

pub fn thumbnail(data: &[u8]) -> Option<gtk::Picture> {
    picture(data, 150)
}

pub fn preview(kind: Kind, data: &[u8]) -> gtk::Widget {
    match kind {
        Kind::Image => picture(data, 560).map_or_else(|| sorry().upcast(), |p| p.upcast()),
        Kind::Pdf => pdf(data).upcast(),
        Kind::Text => {
            let text = String::from_utf8_lossy(&data[..data.len().min(MAX_TEXT)]).replace('\0', "\u{fffd}");
            let view = gtk::TextView::builder().editable(false).cursor_visible(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).left_margin(14).right_margin(14).top_margin(10).bottom_margin(10).build();
            view.buffer().set_text(&text);
            gtk::ScrolledWindow::builder().child(&view).height_request(360).build().upcast()
        }
    }
}

fn sorry() -> gtk::Label {
    gtk::Label::builder().label("Aperçu impossible. Ouvre ou enregistre le fichier.").xalign(0.0).css_classes(["meta"]).build()
}

/// Le lecteur PDF de WebKit, sans réseau. Lui seul a droit aux scripts, pas le message.
fn pdf(data: &[u8]) -> webkit6::WebView {
    let session = webkit6::NetworkSession::new_ephemeral();
    session.set_proxy_settings(webkit6::NetworkProxyMode::Custom, Some(&webkit6::NetworkProxySettings::new(Some("http://127.0.0.1:9"), &[])));
    let settings = webkit6::Settings::builder().enable_html5_database(false).enable_html5_local_storage(false).enable_webgl(false).enable_media(false).enable_dns_prefetching(false).build();
    let view = webkit6::WebView::builder().network_session(&session).settings(&settings).height_request(620).build();
    view.connect_decide_policy(|_, decision, kind| {
        let web = decision
            .downcast_ref::<webkit6::NavigationPolicyDecision>()
            .and_then(|d| d.navigation_action())
            .and_then(|mut a| a.request())
            .and_then(|r| r.uri())
            .is_some_and(|u| u.starts_with("http") || u.starts_with("file"));
        if kind == webkit6::PolicyDecisionType::NewWindowAction || web {
            decision.ignore();
            return true;
        }
        false
    });
    view.connect_context_menu(|_, _, _| true);
    view.load_bytes(&glib::Bytes::from(data), Some("application/pdf"), None, None);
    view
}

/// Nom libre dans `dir` : « photo.jpg », puis « photo (2).jpg ».
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    (1..).map(|n| dir.join(if n == 1 { name.to_owned() } else { format!("{stem} ({n}){ext}") })).find(|p| !p.exists()).expect("suite infinie")
}

/// Écrit tous les fichiers sans jamais remplacer ceux du dossier.
pub fn save_all(parent: &impl IsA<gtk::Window>, files: Vec<(String, Vec<u8>)>, done: impl Fn(String) + 'static) {
    gtk::FileDialog::builder().title("Enregistrer toutes les pièces jointes dans…").accept_label("Enregistrer ici").build().select_folder(Some(parent), gio::Cancellable::NONE, move |r| {
        let Some(dir) = r.ok().and_then(|f| f.path()) else { return };
        let written = files.iter().try_for_each(|(name, data)| std::fs::write(free_name(&dir, name), data));
        done(match written {
            Ok(()) => format!("{} pièces jointes enregistrées", files.len()),
            Err(e) => format!("Enregistrement impossible : {e}"),
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_files_never_replace_others() {
        let dir = std::env::temp_dir().join(format!("epistola-noms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pdf"), "x").unwrap();
        assert_eq!(free_name(&dir, "a.pdf"), dir.join("a (2).pdf"));
        assert_eq!(free_name(&dir, "b"), dir.join("b"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_harmless_kinds_are_previewed() {
        let a = |name: &str, mime: &str| kind(&Attachment { filename: name.into(), mime_type: mime.into(), size: 10, ..Default::default() });
        assert_eq!(a("x.pdf", "application/octet-stream"), Some(Kind::Pdf));
        assert_eq!(a("x.html", "text/html"), None);
        assert_eq!(a("notes.txt", "text/plain"), Some(Kind::Text));
        assert_eq!(a("x.docx", "application/zip"), None);
    }
}
