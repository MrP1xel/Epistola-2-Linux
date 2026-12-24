use serde::{Deserialize, Serialize};

pub type AccountId = i64;
pub type FolderId = i64;
/// Identifiant local d'un message (celui de l'interface, pas l'UID IMAP).
pub type MessageId = i64;

macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn as_str(self) -> &'static str { match self { $($name::$variant => $text),+ } }
            pub fn parse(s: &str) -> Option<Self> { match s { $($text => Some($name::$variant),)+ _ => None } }
        }
    };
}

text_enum!(Category {
    Primary => "primary", Transactions => "transactions",
    Updates => "updates", Promotions => "promotions",
});
text_enum!(
    /// Boîte intelligente alimentée par le classement.
    SmartMailbox { Parcels => "colis", Invoices => "factures" }
);
text_enum!(FolderRole {
    Inbox => "inbox", Sent => "sent", Drafts => "drafts", Trash => "trash",
    Spam => "spam", Archive => "archive", All => "all",
});
text_enum!(AuthKind { Password => "password", OAuth2 => "oauth2" });
text_enum!(
    /// `Plain` n'est accepté que vers la machine locale (serveur de test).
    Security { Tls => "tls", StartTls => "starttls", Plain => "plain" }
);

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Primary => "Principale",
            Category::Transactions => "Transactions",
            Category::Updates => "Mises à jour",
            Category::Promotions => "Promotions",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Address {
    pub name: Option<String>,
    pub addr: String,
}

impl Address {
    pub fn new(name: Option<&str>, addr: &str) -> Self {
        Self { name: name.filter(|n| !n.trim().is_empty()).map(str::to_owned), addr: addr.to_owned() }
    }
    /// Nom à afficher, à défaut l'adresse.
    pub fn display(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.addr)
    }
    pub fn domain(&self) -> &str {
        self.addr.rsplit_once('@').map_or("", |(_, d)| d)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: AccountId,
    pub address: String,
    pub display_name: Option<String>,
    pub short_label: String,
    pub color: String,
    /// « icon:… », « image:… » ou « file:… » ; `None` : l'initiale du nom.
    pub avatar: Option<String>,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: Security,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: Security,
    pub login: String,
    pub auth_kind: AuthKind,
    pub secret_ref: String,
    pub is_gmail: bool,
    pub enabled: bool,
}

impl Account {
    /// Début de `secret_ref` quand les Comptes en ligne du bureau gardent le secret.
    pub const SYSTEM: &str = "goa:";

    pub fn from_system(&self) -> bool {
        self.secret_ref.starts_with(Self::SYSTEM)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: FolderId,
    pub account_id: AccountId,
    pub imap_path: String,
    pub display_name: String,
    pub role: Option<FolderRole>,
    pub uidvalidity: Option<u32>,
    pub uidnext: Option<u32>,
    pub highest_modseq: Option<u64>,
    pub unread_count: i64,
    pub total_count: i64,
    /// Nombre de messages sur le serveur à la dernière relève.
    pub server_count: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Attachment {
    pub id: i64,
    pub filename: String,
    pub mime_type: String,
    pub size: i64,
    /// Position de la partie dans le message analysé.
    pub part: usize,
    pub content_id: Option<String>,
    pub is_inline: bool,
}

/// État de connexion d'un compte, remonté à l'interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountState {
    Connecting,
    Syncing,
    Connected,
    Offline(String),
    AuthError(String),
}

/// Vue affichée dans la liste.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum View {
    Inbox,
    Vip,
    Flagged,
    Sent,
    Drafts,
    Archive,
    /// Tout sauf la Corbeille, le Pourriel et les brouillons.
    All,
    Trash,
    Spam,
    Reminders,
    Today,
    Unread,
    Parcels,
    Invoices,
    ToKeep,
    /// Pièces jointes infectées, où que soit le message.
    Threats,
    Label(String),
}

/// Étiquette de conservation demandée par les règles de classement.
pub const LABEL_KEEP: &str = "A CONSERVER";

impl View {
    /// Dossiers et vues fixes, dans l'ordre de la colonne de gauche.
    pub const FOLDERS: [View; 10] = [
        View::Inbox, View::Vip, View::Flagged, View::Sent, View::Drafts, View::Trash, View::Archive, View::Spam, View::Reminders, View::All,
    ];
    pub const SMART: [View; 6] = [View::Today, View::Unread, View::Parcels, View::Invoices, View::ToKeep, View::Threats];

    /// Nom stable, pour les réglages.
    pub fn key(&self) -> String {
        match self {
            View::Inbox => "inbox",
            View::Vip => "vip",
            View::Flagged => "flagged",
            View::Sent => "sent",
            View::Drafts => "drafts",
            View::Archive => "archive",
            View::All => "all",
            View::Trash => "trash",
            View::Spam => "spam",
            View::Reminders => "reminders",
            View::Today => "today",
            View::Unread => "unread",
            View::Parcels => "parcels",
            View::Invoices => "invoices",
            View::ToKeep => "to-keep",
            View::Threats => "threats",
            View::Label(name) => return format!("label:{name}"),
        }
        .to_owned()
    }

    pub fn title(&self) -> String {
        match self {
            View::Inbox => "Boîte de réception",
            View::Vip => "VIP",
            View::Flagged => "Signalés",
            View::Sent => "Envoyés",
            View::Drafts => "Brouillons",
            View::Archive => "Archives",
            View::All => "Tous les messages",
            View::Trash => "Corbeille",
            View::Spam => "Pourriel",
            View::Reminders => "Rappels",
            View::Today => "Aujourd'hui",
            View::Unread => "Non lus",
            View::Parcels => "Colis",
            View::Invoices => "Factures",
            View::ToKeep => LABEL_KEEP,
            View::Threats => "Menaces",
            View::Label(name) => return name.clone(),
        }
        .to_owned()
    }
}
