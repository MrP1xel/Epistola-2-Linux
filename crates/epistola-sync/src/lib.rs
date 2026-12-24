//! Synchronisation IMAP, envoi SMTP et trousseau.

mod antivirus;
mod engine;
#[cfg(feature = "desktop")]
mod goa;
mod imap;
mod mutf7;
mod outbox;
mod secrets;
mod smtp;

pub use antivirus::{Antivirus, Definitions, Scanner, antivirus, can_start_antivirus, scan_files, scan_message, start_antivirus};
pub use engine::{Engine, SyncEvent};
#[cfg(feature = "desktop")]
pub use goa::{SystemAccount, system_accounts, system_accounts_blocking};
pub use outbox::{discard_draft, queue_send, read_draft, reopen_scheduled, save_draft};
pub use secrets::{Access, Login, Secret, Secrets, Vault};

use epistola_core::Account;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Coupure ou serveur injoignable : à réessayer.
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Auth(String),
    /// Le serveur a compris et refuse.
    #[error("{0}")]
    Refused(String),
    /// Réponse illisible, souvent un BODYSTRUCTURE mal formé.
    #[error("réponse du serveur illisible : {0}")]
    Protocol(String),
    #[error(transparent)]
    Store(#[from] epistola_store::Error),
    #[error("fichier local : {0}")]
    Io(#[from] std::io::Error),
}
pub type Result<T> = std::result::Result<T, Error>;

/// Vérifie les identifiants en réception puis en envoi, sans rien modifier.
pub async fn check_account(account: &Account, access: &Access) -> Result<()> {
    imap::Connection::open(account, &access.imap).await?.close().await;
    smtp::check(account, access.smtp.as_ref()).await
}

/// Variante bloquante, pour l'assistant d'ajout de compte.
pub fn check_account_blocking(account: &Account, secrets: &Secrets) -> Result<()> {
    runtime()?.block_on(async { check_account(account, &secrets.access(account).await?).await })
}

/// Runtime court pour une opération isolée hors du moteur.
pub fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread().enable_all().build()?)
}

fn is_local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}
