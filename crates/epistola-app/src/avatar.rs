//! Pastille d'un compte : initiale, icône ou image, et ce qu'on propose de choisir.

use crate::widgets::*;
use epistola_core::Account;
use relm4::gtk::{self, gdk, gdk_pixbuf, prelude::*};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const ICONS: &[(&str, &str)] = &[
    ("home", "Maison"), ("work", "Travail"), ("family", "Famille"), ("heart", "Cœur"), ("star", "Étoile"), ("mail", "Courrier"),
    ("bank", "Banque"), ("shop", "Achats"), ("school", "École"), ("book", "Livre"), ("code", "Code"), ("tools", "Outils"),
    ("rocket", "Fusée"), ("travel", "Voyage"), ("world", "Monde"), ("nature", "Nature"), ("pet", "Animal"), ("sport", "Sport"),
    ("health", "Santé"), ("game", "Jeux"), ("music", "Musique"), ("photo", "Photo"), ("coffee", "Café"), ("key", "Clé"),
];

pub const IMAGES: &[(&str, &str)] = &[
    ("cachet", "Cachet d'Epistola"), ("montagne", "Montagne"), ("mer", "Mer"), ("foret", "Forêt"), ("desert", "Désert"), ("nuit", "Nuit"), ("ville", "Ville"),
    ("ballon", "Montgolfière"), ("fleur", "Fleur"), ("cafe", "Tasse de café"), ("chat", "Chat"), ("chien", "Chien"), ("renard", "Renard"),
];

pub const COLORS: &[&str] = &["#2563EB", "#0E7490", "#0D9488", "#15803D", "#A16207", "#C2410C", "#B3312A", "#BE185D", "#7C3AED", "#475569"];

/// Pastille ronde de `size` pixels.
pub fn avatar(a: &Account, size: i32) -> gtk::CenterBox {
    let (kind, name) = a.avatar.as_deref().and_then(|s| s.split_once(':')).unwrap_or_default();
    let texture = match kind {
        "image" => texture(name, |n| gdk::Texture::from_resource(&format!("/io/github/mrp1xel/Epistola2/avatars/{n}.png")).into(), IMAGES.iter().any(|(k, _)| *k == name)),
        "file" => texture(name, |n| gdk::Texture::from_filename(n).ok(), true),
        _ => None,
    };
    let content: gtk::Widget = if let Some(t) = &texture {
        gtk::Image::builder().paintable(t).pixel_size(size).build().upcast()
    } else if kind == "icon" && ICONS.iter().any(|(k, _)| *k == name) {
        gtk::Image::builder().icon_name(format!("epistola-avatar-{name}-symbolic")).pixel_size(size * 11 / 20).build().upcast()
    } else {
        gtk::Label::new(Some(&initials(&a.short_label).chars().take(1).collect::<String>())).upcast()
    };
    let size_class = match size {
        ..30 => "small",
        30..60 => "medium",
        _ => "large",
    };
    let w = gtk::CenterBox::builder().css_classes(["ep-avatar", size_class]).center_widget(&content).overflow(gtk::Overflow::Hidden).valign(gtk::Align::Center).build();
    // La pastille moyenne garde 3 px de marge, comptés dans la taille demandée.
    let outer = if size_class == "medium" { size + 6 } else { size };
    w.set_size_request(outer, outer);
    if texture.is_none() {
        tint(&w, &a.color);
    }
    w
}

/// Une image sert dans chaque ligne de la liste : elle n'est décodée qu'une fois.
fn texture(name: &str, load: impl Fn(&str) -> Option<gdk::Texture>, known: bool) -> Option<gdk::Texture> {
    thread_local!(static CACHE: RefCell<HashMap<String, Option<gdk::Texture>>> = RefCell::default());
    if !known {
        return None;
    }
    CACHE.with_borrow_mut(|c| c.entry(name.to_owned()).or_insert_with(|| load(name)).clone())
}

/// Copie carrée et réduite, gardée avec les données d'Epistola : l'original peut disparaître.
pub fn import(source: &Path, dir: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    const SIDE: i32 = 256;
    let image = gdk_pixbuf::Pixbuf::from_file(source)?;
    let image = image.apply_embedded_orientation().unwrap_or(image);
    let side = image.width().min(image.height());
    let square = image.new_subpixbuf((image.width() - side) / 2, (image.height() - side) / 2, side, side);
    let small = square.scale_simple(SIDE, SIDE, gdk_pixbuf::InterpType::Bilinear).ok_or("image trop grande")?;
    std::fs::create_dir_all(dir)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis();
    let path = dir.join(format!("{stamp}.png"));
    small.savev(&path, "png", &[])?;
    Ok(path)
}

/// Efface la copie d'une image qui ne sert plus.
pub fn forget(avatar: Option<&str>, dir: &Path) {
    if let Some(path) = avatar.and_then(|a| a.strip_prefix("file:")).map(Path::new)
        && path.parent() == Some(dir)
        && let Err(e) = std::fs::remove_file(path)
    {
        tracing::warn!("image de compte non effacée : {e}");
    }
}
