//! Mots de passe : uniquement dans le trousseau du bureau (Secret Service) ou ses Comptes en ligne.

use crate::{Error, Result, goa};
use epistola_core::{Account, AuthKind};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub enum Secret {
    Password(String),
    /// Jeton OAuth2, à redemander à chaque connexion : il expire en une heure environ.
    Token(String),
}

#[derive(Clone)]
pub struct Login {
    pub user: String,
    pub secret: Secret,
}

/// De quoi ouvrir une session. `smtp` vide : le serveur d'envoi ne demande rien.
#[derive(Clone)]
pub struct Access {
    pub imap: Login,
    pub smtp: Option<Login>,
}

impl Access {
    /// Même mot de passe en réception et en envoi.
    pub fn password(user: &str, password: &str) -> Self {
        let login = Login { user: user.to_owned(), secret: Secret::Password(password.to_owned()) };
        Self { imap: login.clone(), smtp: Some(login) }
    }
}

#[derive(Clone)]
pub enum Secrets {
    Keyring,
    /// Pour les tests et la démonstration : rien n'est écrit.
    Memory(Arc<Mutex<HashMap<String, String>>>),
}

fn unavailable(e: oo7::Error) -> Error {
    Error::Auth(format!("Trousseau indisponible : {e}"))
}

impl Secrets {
    /// À appeler à chaque connexion, sans garder le résultat.
    pub async fn access(&self, account: &Account) -> Result<Access> {
        if let Some(id) = goa::id_of(&account.secret_ref) {
            return goa::access(id).await;
        }
        let secret = self.get(&account.secret_ref).await?.ok_or_else(|| Error::Auth("Mot de passe absent du trousseau".into()))?;
        Ok(match account.auth_kind {
            AuthKind::Password => Access::password(&account.login, &secret),
            AuthKind::OAuth2 => {
                let login = Login { user: account.login.clone(), secret: Secret::Token(secret) };
                Access { imap: login.clone(), smtp: Some(login) }
            }
        })
    }

    pub async fn get(&self, key: &str) -> Result<Option<String>> {
        match self {
            Secrets::Memory(m) => Ok(m.lock().expect("verrou sain").get(key).cloned()),
            Secrets::Keyring => {
                let ring = open().await?;
                let items = ring.search_items(&attributes(key)).await.map_err(unavailable)?;
                let Some(item) = items.first() else { return Ok(None) };
                let secret = item.secret().await.map_err(unavailable)?;
                Ok(Some(String::from_utf8_lossy(secret.as_bytes()).into_owned()))
            }
        }
    }

    pub async fn set(&self, key: &str, secret: &str) -> Result<()> {
        match self {
            Secrets::Memory(m) => {
                m.lock().expect("verrou sain").insert(key.to_owned(), secret.to_owned());
                Ok(())
            }
            Secrets::Keyring => open()
                .await?
                .create_item(&format!("Epistola : {key}"), &attributes(key), secret, true)
                .await
                .map_err(unavailable),
        }
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        // Le compte appartient au bureau : il y reste configuré.
        if goa::id_of(key).is_some() {
            return Ok(());
        }
        match self {
            Secrets::Memory(m) => {
                m.lock().expect("verrou sain").remove(key);
                Ok(())
            }
            Secrets::Keyring => open().await?.delete(&attributes(key)).await.map_err(unavailable),
        }
    }
}

async fn open() -> Result<oo7::Keyring> {
    let ring = oo7::Keyring::new().await.map_err(unavailable)?;
    ring.unlock().await.map_err(unavailable)?;
    Ok(ring)
}

fn attributes(key: &str) -> HashMap<&'static str, String> {
    HashMap::from([("application", "io.github.mrp1xel.Epistola2".to_owned()), ("key", key.to_owned())])
}
