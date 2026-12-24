use crate::secrets::{Login, Secret};
use crate::{Error, Result, is_local};
use epistola_core::{Account, Security};
use lettre::address::Envelope;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use std::time::Duration;

type Transport = AsyncSmtpTransport<Tokio1Executor>;

/// Résultat d'un envoi, du point de vue de ce qu'on a le droit de refaire.
pub enum Outcome {
    Sent,
    /// Rien n'est parti : on peut réessayer sans risque de doublon.
    TryLater(String),
    Rejected(String),
    /// La liaison a coupé pendant l'envoi : le message est peut-être parti.
    Unsure(String),
}

fn transport(a: &Account, login: Option<&Login>) -> Result<Transport> {
    let host = a.smtp_host.as_str();
    let params = || TlsParameters::new(host.to_owned()).map_err(|e| Error::Network(e.to_string()));
    let tls = match a.smtp_security {
        Security::Tls => Tls::Wrapper(params()?),
        Security::StartTls => Tls::Required(params()?),
        Security::Plain if is_local(host) => Tls::None,
        Security::Plain => return Err(Error::Refused("Connexion SMTP non chiffrée refusée".into())),
    };
    let builder = Transport::builder_dangerous(host)
        .port(a.smtp_port)
        .tls(tls)
        .timeout(Some(Duration::from_secs(60)));
    let Some(login) = login else { return Ok(builder.build()) };
    let (secret, mechanisms) = match &login.secret {
        Secret::Password(p) => (p, vec![Mechanism::Plain, Mechanism::Login]),
        Secret::Token(t) => (t, vec![Mechanism::Xoauth2]),
    };
    Ok(builder.credentials(Credentials::new(login.user.clone(), secret.clone())).authentication(mechanisms).build())
}

pub async fn check(a: &Account, login: Option<&Login>) -> Result<()> {
    match transport(a, login)?.test_connection().await {
        Ok(_) => Ok(()),
        Err(e) if e.is_permanent() => Err(Error::Auth(format!("Envoi (SMTP) : {e}"))),
        Err(e) => Err(Error::Network(format!("Envoi (SMTP) : {e}"))),
    }
}

pub async fn send(a: &Account, login: Option<&Login>, from: &str, to: &[String], eml: &[u8]) -> Outcome {
    let envelope = || -> std::result::Result<Envelope, String> {
        let parse = |s: &str| s.parse().map_err(|e| format!("adresse « {s} » : {e}"));
        Envelope::new(Some(parse(from)?), to.iter().map(|t| parse(t)).collect::<std::result::Result<_, _>>()?).map_err(|e| e.to_string())
    };
    let (envelope, transport) = match (envelope(), transport(a, login)) {
        (Ok(e), Ok(t)) => (e, t),
        (Err(e), _) => return Outcome::Rejected(e),
        (_, Err(e)) => return Outcome::Rejected(e.to_string()),
    };
    // Connexion et identification d'abord : un échec ici ne laisse aucun doute.
    if let Err(e) = check(a, login).await {
        return match e {
            Error::Auth(e) => Outcome::Rejected(e),
            e => Outcome::TryLater(e.to_string()),
        };
    }
    match transport.send_raw(&envelope, eml).await {
        Ok(_) => Outcome::Sent,
        Err(e) if e.is_permanent() || e.is_client() => Outcome::Rejected(e.to_string()),
        Err(e) if e.is_transient() => Outcome::TryLater(e.to_string()),
        Err(e) => Outcome::Unsure(e.to_string()),
    }
}
