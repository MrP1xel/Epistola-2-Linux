//! Comptes en ligne du bureau (GNOME Online Accounts, aussi utilisé par Zorin OS et Ubuntu).
//!
//! Rien n'est recopié : mots de passe et jetons sont redemandés au bureau à chaque connexion.

use crate::secrets::{Access, Login, Secret};
use crate::{Error, Result, is_local};
use epistola_core::{Account, AuthKind, Security};
use epistola_store::NewAccount;
use std::collections::HashMap;
use std::time::Duration;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, Proxy};

const BUS: &str = "org.gnome.OnlineAccounts";
const ROOT: &str = "/org/gnome/OnlineAccounts";

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

/// Compte trouvé dans les réglages du bureau.
#[derive(Debug, Clone)]
pub struct SystemAccount {
    pub address: String,
    pub provider: String,
    /// Ce qu'il faut pour l'ajouter, ou pourquoi c'est impossible.
    pub account: std::result::Result<NewAccount, String>,
}

/// Identifiant du compte du bureau derrière `secret_ref`, s'il y en a un.
pub(crate) fn id_of(secret_ref: &str) -> Option<&str> {
    secret_ref.strip_prefix(Account::SYSTEM)
}

/// Comptes de messagerie configurés dans le bureau. `None` : ce bureau n'en propose pas.
pub async fn system_accounts() -> Result<Option<Vec<SystemAccount>>> {
    let Ok(bus) = Connection::session().await else { return Ok(None) };
    list(&bus).await
}

/// Variante bloquante, pour l'assistant d'ajout de compte.
pub fn system_accounts_blocking() -> Result<Option<Vec<SystemAccount>>> {
    crate::runtime()?.block_on(system_accounts())
}

pub(crate) async fn access(id: &str) -> Result<Access> {
    let bus = Connection::session().await.map_err(|e| Error::Auth(format!("Comptes en ligne du système indisponibles : {e}")))?;
    access_on(&bus, id).await
}

async fn list(bus: &Connection) -> Result<Option<Vec<SystemAccount>>> {
    let manager = proxy(bus, ROOT, "org.freedesktop.DBus.ObjectManager").await?;
    let objects: Objects = match call(20, manager.call("GetManagedObjects", &())).await {
        Ok(o) => o,
        Err(e) if missing(&e) => return Ok(None),
        Err(e) => return Err(Error::Network(format!("Comptes en ligne du système : {e}"))),
    };
    let mut found: Vec<_> = objects.values().filter_map(read).collect();
    found.sort_by(|a, b| a.address.cmp(&b.address));
    Ok(Some(found))
}

fn read(interfaces: &HashMap<String, Properties>) -> Option<SystemAccount> {
    let of = |name: &str| interfaces.get(&format!("{BUS}.{name}"));
    let account = of("Account")?;
    let provider = text(account, "ProviderName");
    let Some(mail) = of("Mail") else {
        // Un compte sans courrier (nuage, Kerberos…) n'a rien à faire ici.
        return flag(account, "MailDisabled").then(|| SystemAccount {
            address: text(account, "PresentationIdentity"),
            provider,
            account: Err("Le courrier est désactivé pour ce compte dans les réglages du système".into()),
        });
    };
    let address = Some(text(mail, "EmailAddress")).filter(|a| !a.is_empty()).unwrap_or_else(|| text(account, "PresentationIdentity"));
    let oauth = interfaces.contains_key(&format!("{BUS}.OAuth2Based"));
    let google = text(account, "ProviderType") == "google";
    Some(SystemAccount { account: usable(account, mail, &address, oauth, google), address, provider })
}

fn usable(account: &Properties, mail: &Properties, address: &str, oauth: bool, google: bool) -> std::result::Result<NewAccount, String> {
    if !flag(mail, "ImapSupported") || !flag(mail, "SmtpSupported") {
        return Err("Ce type de compte n'a pas d'accès IMAP et SMTP : ajoute-le avec ses serveurs, plus bas".into());
    }
    let address = address.trim().to_lowercase();
    let Some((_, domain)) = address.split_once('@') else { return Err("Adresse mail absente des réglages du système".into()) };
    let server = |kind: &str, tls: u16, starttls: u16| {
        let (security, usual) = if flag(mail, &format!("{kind}UseSsl")) {
            (Security::Tls, tls)
        } else if flag(mail, &format!("{kind}UseTls")) {
            (Security::StartTls, starttls)
        } else {
            (Security::Plain, starttls)
        };
        let (host, port) = host_port(&text(mail, &format!("{kind}Host")), usual);
        if host.is_empty() {
            return Err("Serveur absent des réglages du système".to_owned());
        }
        if security == Security::Plain && !is_local(&host) {
            return Err(format!("La connexion à {host} n'est pas chiffrée"));
        }
        Ok((host, port, security))
    };
    Ok(NewAccount {
        display_name: Some(text(mail, "Name")).filter(|n| !n.is_empty()),
        short_label: domain.split('.').next().unwrap_or(domain).to_owned(),
        imap: server("Imap", 993, 143)?,
        smtp: server("Smtp", 465, 587)?,
        login: Some(text(mail, "ImapUserName")).filter(|l| !l.is_empty()).unwrap_or_else(|| address.clone()),
        auth_kind: if oauth { AuthKind::OAuth2 } else { AuthKind::Password },
        is_gmail: google,
        secret_ref: Some(format!("{}{}", Account::SYSTEM, text(account, "Id"))),
        address,
    })
}

async fn access_on(bus: &Connection, id: &str) -> Result<Access> {
    let path = format!("{ROOT}/Accounts/{id}");
    let properties = proxy(bus, &path, "org.freedesktop.DBus.Properties").await?;
    let mail: Properties = call(20, properties.call("GetAll", &(format!("{BUS}.Mail"),))).await.map_err(|e| {
        if missing(&e) {
            Error::Auth("Ce compte n'est plus dans les Comptes en ligne du système, ou son courrier y est désactivé".into())
        } else {
            Error::Network(format!("Comptes en ligne du système : {e}"))
        }
    })?;
    let smtp_user = flag(&mail, "SmtpUseAuth").then(|| text(&mail, "SmtpUserName"));
    let login = |user: String, secret: Secret| Login { user, secret };

    let oauth = proxy(bus, &path, &format!("{BUS}.OAuth2Based")).await?;
    let has_token = call::<Properties>(20, properties.call("GetAll", &(format!("{BUS}.OAuth2Based"),))).await.is_ok();
    if has_token {
        let account = proxy(bus, &path, &format!("{BUS}.Account")).await?;
        // Renouvelle le jeton s'il a expiré ; le bureau doit parfois joindre le fournisseur.
        call::<i32>(60, account.call("EnsureCredentials", &())).await.map_err(refused)?;
        let (token, _): (String, i32) = call(60, oauth.call("GetAccessToken", &())).await.map_err(refused)?;
        return Ok(Access {
            imap: login(text(&mail, "ImapUserName"), Secret::Token(token.clone())),
            smtp: smtp_user.map(|u| login(u, Secret::Token(token))),
        });
    }
    let passwords = proxy(bus, &path, &format!("{BUS}.PasswordBased")).await?;
    let password = async |id: &str| -> Result<Secret> {
        let secret: String = call(60, passwords.call("GetPassword", &(id,))).await.map_err(|_| reconnect())?;
        Ok(Secret::Password(secret))
    };
    Ok(Access {
        imap: login(text(&mail, "ImapUserName"), password("imap-password").await?),
        smtp: match smtp_user {
            Some(u) => Some(login(u, password("smtp-password").await?)),
            None => None,
        },
    })
}

fn reconnect() -> Error {
    Error::Auth("Reconnecte ce compte dans les Comptes en ligne du système, puis réessaie".into())
}

/// Une panne passagère ne doit pas passer pour un refus : seul le refus arrête les essais.
fn refused(e: zbus::Error) -> Error {
    match &e {
        zbus::Error::MethodError(name, _, _) if name.ends_with(".NotAuthorized") => reconnect(),
        _ => Error::Network(format!("Comptes en ligne du système : {e}")),
    }
}

fn missing(e: &zbus::Error) -> bool {
    const NAMES: [&str; 5] = ["ServiceUnknown", "UnknownMethod", "UnknownObject", "UnknownInterface", "InvalidArgs"];
    matches!(e, zbus::Error::MethodError(name, _, _) if NAMES.iter().any(|n| name.ends_with(n)))
}

async fn proxy<'a>(bus: &Connection, path: &str, interface: &str) -> Result<Proxy<'a>> {
    Proxy::new_owned(bus.clone(), BUS.to_owned(), path.to_owned(), interface.to_owned())
        .await
        .map_err(|e| Error::Auth(format!("Comptes en ligne du système indisponibles : {e}")))
}

async fn call<T>(secs: u64, f: impl Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    tokio::time::timeout(Duration::from_secs(secs), f).await.unwrap_or_else(|_| Err(zbus::Error::Failure("pas de réponse".into())))
}

fn text(p: &Properties, key: &str) -> String {
    p.get(key).and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default()
}

fn flag(p: &Properties, key: &str) -> bool {
    p.get(key).is_some_and(|v| v.downcast_ref::<bool>().unwrap_or(false))
}

/// « hôte », « hôte:port » ou « [ipv6]:port ».
fn host_port(s: &str, usual: u16) -> (String, u16) {
    let s = s.trim();
    if let Some((host, rest)) = s.strip_prefix('[').and_then(|s| s.split_once(']')) {
        return (host.to_owned(), rest.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(usual));
    }
    match s.split_once(':') {
        Some((host, port)) if !port.contains(':') => (host.to_owned(), port.parse().unwrap_or(usual)),
        _ => (s.to_owned(), usual),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn properties(items: &[(&str, Value<'_>)]) -> Properties {
        items.iter().map(|(k, v)| ((*k).to_owned(), v.try_to_owned().unwrap())).collect()
    }

    fn object(provider: &str, mail: Option<&[(&str, Value<'_>)]>, oauth: bool) -> HashMap<String, Properties> {
        let account = [("Id", "account_1".into()), ("ProviderType", provider.into()), ("ProviderName", provider.into()), ("PresentationIdentity", "Moi@Exemple.test".into())];
        let mut o = HashMap::from([(format!("{BUS}.Account"), properties(&account))]);
        if let Some(m) = mail {
            o.insert(format!("{BUS}.Mail"), properties(m));
        }
        if oauth {
            o.insert(format!("{BUS}.OAuth2Based"), Properties::new());
        }
        o
    }

    #[test]
    fn servers_are_read_from_the_desktop() {
        let mail: &[(&str, Value<'_>)] = &[
            ("EmailAddress", "Moi@Exemple.test".into()), ("Name", "Moi".into()), ("ImapSupported", true.into()), ("SmtpSupported", true.into()),
            ("ImapHost", "imap.exemple.test".into()), ("ImapUseSsl", true.into()), ("ImapUserName", "moi".into()),
            ("SmtpHost", "smtp.exemple.test:2525".into()), ("SmtpUseTls", true.into()),
        ];
        let a = read(&object("google", Some(mail), true)).unwrap().account.unwrap();
        assert_eq!((a.address.as_str(), a.login.as_str(), a.short_label.as_str()), ("moi@exemple.test", "moi", "exemple"));
        assert_eq!(a.imap, ("imap.exemple.test".into(), 993, Security::Tls));
        assert_eq!(a.smtp, ("smtp.exemple.test".into(), 2525, Security::StartTls));
        assert_eq!((a.auth_kind, a.is_gmail, a.secret_ref.as_deref()), (AuthKind::OAuth2, true, Some("goa:account_1")));
    }

    #[test]
    fn unusable_accounts_say_why() {
        assert!(read(&object("owncloud", None, false)).is_none());
        let exchange = read(&object("exchange", Some(&[("EmailAddress", "a@b.test".into())]), false)).unwrap();
        assert!(exchange.account.unwrap_err().contains("IMAP"));
        let mail: &[(&str, Value<'_>)] = &[("ImapSupported", true.into()), ("SmtpSupported", true.into()), ("ImapHost", "imap.exemple.test".into())];
        assert!(read(&object("imap_smtp", Some(mail), false)).unwrap().account.unwrap_err().contains("chiffrée"));
    }

    #[test]
    fn host_and_port() {
        assert_eq!(host_port("a.test", 1), ("a.test".into(), 1));
        assert_eq!(host_port("a.test:993", 1), ("a.test".into(), 993));
        assert_eq!(host_port("[::1]:993", 1), ("::1".into(), 993));
        assert_eq!(host_port("::1", 1), ("::1".into(), 1));
    }

    #[test]
    fn only_a_refusal_stops_retries() {
        let error = |name: &'static str| {
            let m = zbus::message::Message::method_call("/", "X").unwrap().build(&()).unwrap();
            zbus::Error::MethodError(zbus::names::ErrorName::try_from(name).unwrap().into(), None, m)
        };
        assert!(matches!(refused(error("org.gnome.OnlineAccounts.Error.NotAuthorized")), Error::Auth(_)));
        assert!(matches!(refused(error("org.gnome.OnlineAccounts.Error.Failed")), Error::Network(_)));
    }
}
