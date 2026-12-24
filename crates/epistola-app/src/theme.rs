//! Jetons de couleur des maquettes validées.

use relm4::adw;
use relm4::gtk::{self, gdk};

const LIGHT: &[(&str, &str)] = &[
    ("bar", "#F7EDD8"), ("bar_end", "#F0E4C8"), ("side", "#F5EAD3"), ("side_end", "#EEE0C3"),
    ("list", "#FFFDF6"), ("reader", "#FFFDF6"), ("reader_end", "#FBF3E0"),
    ("card", "#F8EEDC"), ("file", "#FFFDF6"), ("tab", "#FFFDF6"), ("field", "#EADDC0"),
    ("line", "#DFCDA5"), ("line_soft", "#EADFC6"),
    ("text", "#3A2C1E"), ("muted", "#7A6546"),
    ("wax", "#B3312A"), ("on_wax", "#FFF7E8"), ("link", "#B3312A"),
    ("hover", "rgba(122,90,40,.12)"), ("hover_soft", "rgba(122,90,40,.05)"),
    ("warn", "#FBF0D3"), ("warn_text", "#6E470D"), ("safe", "#2F7138"),
];

const DARK: &[(&str, &str)] = &[
    ("bar", "#2A2018"), ("bar_end", "#201811"), ("side", "#2A2119"), ("side_end", "#221A13"),
    ("list", "#211A14"), ("reader", "#1C1611"), ("reader_end", "#17120D"),
    ("card", "#33291E"), ("file", "#33291E"), ("tab", "#4A3A28"), ("field", "#33291E"),
    ("line", "#4D3D2A"), ("line_soft", "#3B2F21"),
    ("text", "#EFE3CB"), ("muted", "#B8A888"),
    ("wax", "#C8402F"), ("on_wax", "#FFF7E8"), ("link", "#EF8A76"),
    ("hover", "rgba(239,227,203,.09)"), ("hover_soft", "rgba(239,227,203,.04)"),
    ("warn", "#4A3516"), ("warn_text", "#F2C879"), ("safe", "#8CC98F"),
];

fn palette(dark: bool) -> String {
    let mut css = String::new();
    for (name, value) in if dark { DARK } else { LIGHT } {
        css += &format!("@define-color ep_{name} {value};\n");
    }
    // Les dialogues Libadwaita suivent la même identité.
    css + "@define-color accent_bg_color @ep_wax;\n@define-color accent_fg_color @ep_on_wax;\n@define-color accent_color @ep_link;\n\
           @define-color window_bg_color @ep_list;\n@define-color window_fg_color @ep_text;\n\
           @define-color view_bg_color @ep_list;\n@define-color view_fg_color @ep_text;\n\
           @define-color dialog_bg_color @ep_reader;\n@define-color dialog_fg_color @ep_text;\n\
           @define-color popover_bg_color @ep_file;\n@define-color popover_fg_color @ep_text;\n\
           @define-color headerbar_bg_color @ep_bar;\n@define-color headerbar_fg_color @ep_text;\n\
           @define-color card_bg_color @ep_card;\n@define-color card_fg_color @ep_text;\n"
}

pub fn install() {
    let display = gdk::Display::default().expect("un affichage graphique");
    let colors = gtk::CssProvider::new();
    let style = gtk::CssProvider::new();
    style.load_from_resource("/io/github/mrp1xel/Epistola2/style.css");
    gtk::style_context_add_provider_for_display(&display, &colors, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    gtk::style_context_add_provider_for_display(&display, &style, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
    gtk::IconTheme::for_display(&display).add_resource_path("/io/github/mrp1xel/Epistola2/icons");

    let manager = adw::StyleManager::default();
    colors.load_from_string(&palette(manager.is_dark()));
    manager.connect_dark_notify(move |m| colors.load_from_string(&palette(m.is_dark())));
}

/// `system`, `light` ou `dark`.
pub fn apply(choice: &str) {
    adw::StyleManager::default().set_color_scheme(match choice {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    });
}
