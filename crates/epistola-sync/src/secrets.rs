//! Mots de passe : uniquement dans le trousseau du bureau (Secret Service).

use crate::{Error, Result};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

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
