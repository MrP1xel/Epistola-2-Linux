//! Fuites de données connues, d'après le catalogue public de Have I Been Pwned.
//!
//! Le catalogue entier est lu sur place : aucun nom d'expéditeur ne sort de la machine.
//! Ses données sont sous licence CC BY 4.0 : la source doit être citée là où elles s'affichent.

use chrono::NaiveDate;
use serde::Deserialize;

pub const CATALOGUE: &str = "https://haveibeenpwned.com/api/v3/breaches";
pub const SOURCE: &str = "Have I Been Pwned";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Breach {
    name: String,
    pub title: String,
    pub domain: String,
    #[serde(rename = "BreachDate")]
    pub date: NaiveDate,
    #[serde(rename = "PwnCount", default)]
    pub accounts: u64,
    #[serde(rename = "DataClasses", default)]
    pub data: Vec<String>,
    #[serde(default)]
    is_verified: bool,
    #[serde(default)]
    is_fabricated: bool,
    #[serde(default)]
    is_retired: bool,
    #[serde(default)]
    is_spam_list: bool,
    #[serde(default)]
    is_malware: bool,
    #[serde(default)]
    is_stealer_log: bool,
}

/// Lit le catalogue. Ne garde que les fuites confirmées, et subies par la société elle-même.
pub fn parse(json: &[u8]) -> Result<Vec<Breach>, serde_json::Error> {
    let entries: Vec<serde_json::Value> = serde_json::from_slice(json)?;
    // Une entrée d'une forme inattendue ne doit pas faire perdre les autres.
    let known = entries.into_iter().filter_map(|e| serde_json::from_value::<Breach>(e).ok());
    Ok(known
        .filter(|b| b.is_verified && !b.is_fabricated && !b.is_retired && !b.is_spam_list && !b.is_malware && !b.is_stealer_log && b.domain.contains('.'))
        .map(|b| Breach { domain: b.domain.to_lowercase(), ..b })
        .collect())
}

/// Fuites de la société qui écrit depuis `domain`, la plus récente d'abord.
pub fn of_sender<'a>(all: &'a [Breach], domain: &str) -> Vec<&'a Breach> {
    let domain = domain.to_lowercase();
    // « news.exemple.fr » appartient à « exemple.fr », mais « mon-exemple.fr » non.
    let owns = |d: &str| domain.strip_suffix(d).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
    let mut found: Vec<_> = all.iter().filter(|b| owns(&b.domain)).collect();
    found.sort_by_key(|b| std::cmp::Reverse(b.date));
    found
}

impl Breach {
    /// Page qui décrit cette fuite.
    pub fn url(&self) -> String {
        format!("https://haveibeenpwned.com/Breach/{}", percent_encoding::utf8_percent_encode(&self.name, percent_encoding::NON_ALPHANUMERIC))
    }

    pub fn month(&self) -> String {
        use chrono::Datelike;
        const MONTHS: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
        format!("{} {}", MONTHS[self.date.month0() as usize], self.date.year())
    }

    /// « 152 millions de comptes », ou rien si le nombre est inconnu.
    pub fn size(&self) -> Option<String> {
        let decimal = |tenths: u64| if tenths.is_multiple_of(10) { (tenths / 10).to_string() } else { format!("{},{}", tenths / 10, tenths % 10) };
        Some(match self.accounts {
            0 => return None,
            1 => "1 compte".into(),
            n @ 2..1_000 => format!("{n} comptes"),
            n @ 1_000..1_000_000 => format!("{} 000 comptes", n / 1_000),
            n @ 1_000_000..10_000_000 => format!("{} million{} de comptes", decimal(n / 100_000), if n < 2_000_000 { "" } else { "s" }),
            n => format!("{} millions de comptes", n / 1_000_000),
        })
    }

    /// Données exposées, en français. Les plus sensibles d'abord, le reste est seulement annoncé.
    pub fn exposed(&self) -> String {
        const NAMES: &[(&str, &str)] = &[
            ("Passwords", "mots de passe"),
            ("Credit cards", "cartes bancaires"),
            ("Partial credit card data", "données partielles de carte bancaire"),
            ("Bank account numbers", "numéros de compte bancaire"),
            ("Social security numbers", "numéros de sécurité sociale"),
            ("Government issued IDs", "pièces d'identité"),
            ("Passport numbers", "numéros de passeport"),
            ("Password hints", "indices de mot de passe"),
            ("Security questions and answers", "questions de sécurité"),
            ("Email addresses", "adresses mail"),
            ("Names", "noms"),
            ("Phone numbers", "numéros de téléphone"),
            ("Physical addresses", "adresses postales"),
            ("Dates of birth", "dates de naissance"),
            ("Purchases", "achats"),
            ("Usernames", "noms d'utilisateur"),
            ("IP addresses", "adresses IP"),
            ("Genders", "genres"),
            ("Geographic locations", "lieux"),
            ("Private messages", "messages privés"),
        ];
        let mut names: Vec<&str> = NAMES.iter().filter(|(en, _)| self.data.iter().any(|d| d == en)).map(|(_, fr)| *fr).collect();
        if names.is_empty() {
            return "non précisées".into();
        }
        if names.len() < self.data.len() {
            names.push("d'autres données");
        }
        let last = names.pop().unwrap_or_default();
        if names.is_empty() { last.to_owned() } else { format!("{} et {last}", names.join(", ")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn entry(title: &str, domain: &str, date: &str) -> Value {
        json!({ "Name": title, "Title": title, "Domain": domain, "BreachDate": date, "PwnCount": 152_445_165, "DataClasses": ["Email addresses", "Password hints", "Passwords", "Usernames"], "IsVerified": true, "IsFabricated": false })
    }

    fn catalogue(entries: &[Value]) -> Vec<Breach> {
        parse(json!(entries).to_string().as_bytes()).unwrap()
    }

    #[test]
    fn a_company_is_found_by_its_domain() {
        let all = catalogue(&[entry("Ancienne", "Exemple.fr", "2013-10-04"), entry("Récente", "exemple.fr", "2024-02-01"), entry("Autre", "autre.fr", "2020-01-01")]);
        let titles = |d: &str| of_sender(&all, d).iter().map(|b| b.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles("news.Exemple.fr"), ["Récente", "Ancienne"]);
        assert_eq!(titles("exemple.fr").len(), 2);
        assert!(titles("mon-exemple.fr").is_empty());
        assert!(titles("exemple.fr.piege.test").is_empty());
        assert!(titles("").is_empty());
    }

    #[test]
    fn doubtful_entries_are_ignored() {
        let mut list = vec![entry("Sûre", "exemple.fr", "2020-01-01"), json!({ "Name": "illisible" }), entry("Liste", "", "2020-01-01")];
        for flag in ["IsFabricated", "IsRetired", "IsSpamList", "IsMalware", "IsStealerLog"] {
            let mut e = entry(flag, "exemple.fr", "2020-01-01");
            e[flag] = true.into();
            list.push(e);
        }
        let mut unverified = entry("Rumeur", "exemple.fr", "2020-01-01");
        unverified["IsVerified"] = false.into();
        list.push(unverified);
        assert_eq!(catalogue(&list).iter().map(|b| b.title.as_str()).collect::<Vec<_>>(), ["Sûre"]);
        assert!(parse(b"<html>").is_err());
    }

    #[test]
    fn a_breach_is_described_in_french() {
        let mut b = catalogue(&[entry("Adobe", "adobe.com", "2013-10-04")]).remove(0);
        assert_eq!(b.month(), "octobre 2013");
        assert_eq!(b.exposed(), "mots de passe, indices de mot de passe, adresses mail et noms d'utilisateur");
        assert_eq!(b.url(), "https://haveibeenpwned.com/Breach/Adobe");
        b.data = vec!["Names".into(), "Astrological signs".into()];
        assert_eq!(b.exposed(), "noms et d'autres données");
        for (n, text) in [(1, "1 compte"), (640, "640 comptes"), (24_800, "24 000 comptes"), (1_250_000, "1,2 million de comptes"), (3_000_000, "3 millions de comptes"), (152_445_165, "152 millions de comptes")] {
            b.accounts = n;
            assert_eq!(b.size().as_deref(), Some(text));
        }
        b.accounts = 0;
        assert_eq!(b.size(), None);
    }
}
