//! Nombre de non lus sur l'icône d'Epistola, dans le dock ou la barre des tâches.
//!
//! Protocole de lanceur d'Unity, repris par les barres d'Ubuntu, de Zorin OS et de KDE.

use crate::APP_ID;
use relm4::gtk::glib::{self, prelude::*};
use relm4::gtk::gio::prelude::*;

/// Répété sans risque : une barre relancée entre-temps retrouve ainsi le compte.
pub fn show(unread: i64) {
    let Some(bus) = relm4::main_application().dbus_connection() else { return };
    let properties = glib::VariantDict::new(None);
    properties.insert("count", unread);
    properties.insert("count-visible", unread > 0);
    let update = (format!("application://{APP_ID}.desktop"), properties.end()).to_variant();
    if let Err(e) = bus.emit_signal(None, "/io/github/mrp1xel/Epistola2/Launcher", "com.canonical.Unity.LauncherEntry", "Update", Some(&update)) {
        tracing::debug!("badge de l'icône : {e}");
    }
}
