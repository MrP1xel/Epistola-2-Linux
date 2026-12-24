//! Suivi des colis d'après les mails des boutiques et transporteurs, sans les interroger.
//!
//! L'expéditeur et l'objet disent si un mail parle d'un colis et à quelle étape ;
//! le corps donne le numéro et la date. Les mails d'un même colis sont ensuite
//! réunis, pour que chacun montre où il en est aujourd'hui.

use crate::text::local;
use chrono::{Datelike, Days, NaiveDate};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    /// Pas une étape : une nouvelle date de livraison, par exemple.
    Updated,
    Ordered,
    Shipped,
    OutForDelivery,
    ReadyForPickup,
    Delivered,
    Cancelled,
}

impl Status {
    /// Nombre d'étapes franchies, sur `STEPS`.
    fn step(self) -> u8 {
        match self {
            Status::Updated | Status::Cancelled => 0,
            Status::Ordered => 1,
            Status::Shipped => 2,
            Status::OutForDelivery | Status::ReadyForPickup => 3,
            Status::Delivered => 4,
        }
    }

    fn is_final(self) -> bool {
        self >= Status::Delivered
    }
}

pub const STEPS: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    OnItsWay,
    Delivered,
    Late,
    Cancelled,
}

/// Ce qu'affiche la liste : « En livraison · Livraison aujourd'hui », trois étapes sur quatre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    pub text: String,
    pub step: u8,
    pub tone: Tone,
}

/// Nom, puis domaines d'envoi (sous-domaines compris). Amazon annonce l'étape en début d'objet.
const SENDERS: &[(&str, &[&str])] = &[
    (AMAZON, &["amazon.fr", "amazon.com", "amazon.de", "amazon.es", "amazon.it", "amazon.co.uk", "amazon.com.be", "amazon.nl"]),
    ("Colissimo", &["colissimo.fr", "notif-colissimo-laposte.info"]),
    ("La Poste", &["laposte.fr", "laposte.info"]),
    ("Chronopost", &["chronopost.fr", "chronopost.com", "notif-build-laposte.info"]),
    ("Mondial Relay", &["mondialrelay.fr", "mondialrelay.com"]),
    ("Relais Colis", &["relaiscolis.com"]),
    ("Colis Privé", &["colisprive.com", "colisprive.fr"]),
    ("DPD", &["dpd.fr", "dpd.com", "dpdgroup.com", "network.pickup.fr"]),
    ("GLS", &["gls-france.com", "gls-group.com", "gls-group.eu"]),
    ("UPS", &["ups.com"]),
    ("DHL", &["dhl.com", "dhl.fr", "dhl.de"]),
    ("FedEx", &["fedex.com"]),
    ("TNT", &["tnt.com", "tnt.fr"]),
];
const AMAZON: &str = "Amazon";

/// Domaines à chercher dans la base avant un examen plus fin.
pub fn domains() -> impl Iterator<Item = &'static str> {
    SENDERS.iter().flat_map(|(_, d)| d.iter().copied())
}

fn regex(pattern: &str) -> Regex {
    Regex::new(&format!("(?is){pattern}")).expect("motif valide")
}

type Rules = LazyLock<Vec<(Status, Regex)>>;

static AMAZON_RULES: Rules = LazyLock::new(|| {
    use Status::*;
    [
        (Ordered, r"^(commandé|ordered)\b"),
        (Shipped, r"^(expédié|shipped)\b"),
        (Shipped, r"^votre (colis|commande)\b.*\bexpédiée?\b"),
        (Ordered, r"^votre commande amazon"),
        (OutForDelivery, r"^(en cours de livraison|out for delivery)\b"),
        (OutForDelivery, r"^(arrivée?|arriving) (aujourd|today)"),
        (ReadyForPickup, r"^colis prêt pour le retrait"),
        (Delivered, r"^(livré|delivered|collecté)\b"),
        (Updated, r"^tentative de livraison"),
        (Updated, r"^mise à jour (concernant la|de la date de) livraison"),
        (Updated, r"^delivery update"),
        (Cancelled, r"^(articles? annulés?|commande annulée)\b"),
    ]
    .map(|(s, p)| (s, regex(p)))
    .into()
});

/// Les transporteurs écrivent l'étape n'importe où : la première règle l'emporte.
/// « Sera livré demain » n'est pas une livraison, seul compte ce qui est fait.
static CARRIER_RULES: Rules = LazyLock::new(|| {
    use Status::*;
    [
        (
            ReadyForPickup,
            r"(prêt|disponible|à retirer|vous attend|arrivé)\b.*\b(retrait|relais|point|locker|consigne|bureau)|\bà retirer\b|\bvous attend\b|ready for (pick ?up|collection)",
        ),
        (
            Delivered,
            r"\b(a (bien )?été|est|bien) (livré|distribué|remis|récupéré)|^(colis )?(livré|distribué)\b|\bcolis (livré|distribué)\b|(has been|was) delivered|^delivered\b",
        ),
        (
            OutForDelivery,
            r"en cours de livraison|en livraison|livr(é|aison)\b.*aujourd|arrive aujourd|out for delivery|(delivered|arriving) today",
        ),
        (
            Shipped,
            r"\b(expédiée?|pris en charge|en route|en chemin|en transit|en préparation)\b|(sera|être) livré|\barrive (demain|bientôt|le|lundi|mardi|mercredi|jeudi|vendredi|samedi)\b|livraison (est )?(prévue|programmée|demain)|suivi de votre colis|\b(shipped|on (its|the) way)\b|will be delivered",
        ),
    ]
    .map(|(s, p)| (s, regex(p)))
    .into()
});

static AMAZON_ORDER: LazyLock<Regex> = LazyLock::new(|| regex(r"\b\d{3}-\d{7}-\d{7}\b"));
/// Le mot qui précède écarte les numéros de téléphone.
static TRACKING: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?:colis|suivi|expédition|envoi|parcel|tracking|shipment)(?: number| no| n[°ºo]| numéro)?[^\w\n]{0,4}(?:n[°ºo]\s*)?:?\s*\b([A-Z0-9]{8,30})\b")
});
static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex("[«\"“]\\s*(.+?)\\s*(?:[»\"”]|$)"));
static OTHERS: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(et|and) \d+ (autres?|other|more)\b"));
static LATE: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(en retard|retardée?|a pris du retard|running late|delayed)\b"));
static LINKS: LazyLock<Regex> = LazyLock::new(|| regex(r"https?://\S+"));
/// La date est souvent sur la ligne qui suit son intitulé.
static DATE_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?:livraison (?:est )?(?:prévue|estimée|programmée)|arrivée?\b|arrive\b|livré maintenant|nouvelle date|date de livraison|sera livrée?|retrait avant|à retirer avant|arriving|now arriving|estimated delivery|delivery date|will be delivered)(.{0,90})",
    )
});
static FULL_DATE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"\b(\d{1,2})(?:er)?\s+(jan|f[ée]v|feb|mar|avr|apr|mai|may|juin|jun|juil|jul|ao[uû]|aug|sep|oct|nov|d[ée]c)\p{L}*\.?(?:\s+(\d{4}))?")
});
static NUMERIC_DATE: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(\d{1,2})/(\d{1,2})(?:/(\d{4}))?\b"));

/// Espaces simples, ni caractère invisible ni lien.
fn clean(text: &str) -> String {
    let plain = LINKS.replace_all(text, "");
    let plain = plain.replace(['\u{200b}', '\u{200e}', '\u{200f}', '\u{ad}', '\u{34f}'], " ").replace('\u{2019}', "'");
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Ce qu'un mail dit d'un colis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    carrier: &'static str,
    status: Status,
    reference: Option<String>,
    product: Option<String>,
    other_products: bool,
    expected: Option<NaiveDate>,
    late: bool,
    received: i64,
}

impl Notice {
    /// `None` : rien à voir avec un colis, par exemple une publicité de la même boutique.
    pub fn recognise(from: &str, subject: &str, received: i64) -> Option<Self> {
        let domain = from.rsplit_once('@')?.1.to_lowercase();
        let known = |d: &str| domain == d || domain.strip_suffix(d).is_some_and(|s| s.ends_with('.'));
        let carrier = SENDERS.iter().find(|(_, domains)| domains.iter().any(|d| known(d)))?.0;
        let subject = clean(subject);
        let rules = if carrier == AMAZON { &AMAZON_RULES } else { &CARRIER_RULES };
        let status = rules.iter().find(|(_, r)| r.is_match(&subject))?.0;
        let product = QUOTED.captures(&subject).map(|c| c[1].trim_end_matches(['.', '…', ' ']).to_owned()).filter(|p| !p.is_empty());
        let mut notice = Self {
            carrier,
            status,
            reference: None,
            product,
            other_products: OTHERS.is_match(&subject),
            expected: None,
            late: LATE.is_match(&subject),
            received,
        };
        notice.reference = notice.find_reference(&subject);
        notice.expected = notice.find_expected(&subject);
        Some(notice)
    }

    /// Complète avec le corps du message.
    pub fn read_body(&mut self, body: &str) {
        let text = clean(body);
        if self.reference.is_none() {
            self.reference = self.find_reference(&text);
        }
        if self.status.is_final() {
            return;
        }
        self.expected = self.find_expected(&text).or(self.expected);
        // N'importe quel mail explique quoi faire « en cas de retard » : le corps
        // ne compte que si l'objet annonce un changement.
        self.late |= self.status == Status::Updated && LATE.is_match(&text);
    }

    fn find_reference(&self, text: &str) -> Option<String> {
        if self.carrier == AMAZON {
            return AMAZON_ORDER.find(text).map(|m| m.as_str().to_owned());
        }
        let six_digits = |s: &str| s.as_bytes().windows(6).any(|w| w.iter().all(u8::is_ascii_digit));
        TRACKING.captures_iter(text).map(|c| c[1].to_uppercase()).find(|r| six_digits(r))
    }

    fn find_expected(&self, text: &str) -> Option<NaiveDate> {
        DATE_LABEL.captures_iter(text).find_map(|c| parse_date(&c[1], self.received))
    }
}

/// « demain », « vendredi » ou « 26 décembre », par rapport à la réception du mail.
fn parse_date(text: &str, received: i64) -> Option<NaiveDate> {
    let today = local(received).date_naive();
    let text = text.to_lowercase().replace('\u{2019}', "'");
    let first = |words: &[&str]| words.iter().filter_map(|w| text.find(w)).min();

    let written = FULL_DATE
        .captures(&text)
        .and_then(|c| Some((c.get(0)?.start(), c[1].parse().ok()?, month(&c[2])?, c.get(3).and_then(|y| y.as_str().parse().ok()))))
        .or_else(|| {
            let c = NUMERIC_DATE.captures(&text)?;
            Some((c.get(0)?.start(), c[1].parse().ok()?, c[2].parse().ok()?, c.get(3).and_then(|y| y.as_str().parse().ok())))
        })
        .filter(|&(_, _, m, _): &(usize, u32, u32, Option<i32>)| (1..=12).contains(&m));
    let relative = [(0, &["aujourd", "today", "ce jour"][..]), (2, &["après-demain"]), (1, &["demain", "tomorrow"])]
        .iter()
        .filter_map(|(days, words)| Some((first(words)?, *days)))
        .min_by_key(|(at, _)| *at);
    let weekday = [
        ["lundi", "monday"], ["mardi", "tuesday"], ["mercredi", "wednesday"], ["jeudi", "thursday"],
        ["vendredi", "friday"], ["samedi", "saturday"], ["dimanche", "sunday"],
    ]
    .iter()
    .enumerate()
    .filter_map(|(i, words)| Some((first(words)?, (i as u32 + 7 - today.weekday().num_days_from_monday()) % 7)))
    .min_by_key(|(at, _)| *at);

    // « demain, jeudi 24. Commandé le 20 décembre » : le premier jour cité est le bon.
    if let Some((at, days)) = relative
        && written.is_none_or(|w| at < w.0)
        && weekday.is_none_or(|w| at < w.0)
    {
        return today.checked_add_days(Days::new(days));
    }
    // « vendredi 26 décembre » : la date en dit plus que le jour.
    if let Some((_, day, month, year)) = written {
        let year = year.unwrap_or_else(|| match month as i32 - today.month() as i32 {
            // En décembre, « 2 janvier » est l'an prochain.
            ..=-7 => today.year() + 1,
            7.. => today.year() - 1,
            _ => today.year(),
        });
        if let Some(d) = NaiveDate::from_ymd_opt(year, month, day) {
            return Some(d);
        }
    }
    today.checked_add_days(Days::new(weekday?.1.into()))
}

fn month(name: &str) -> Option<u32> {
    Some(match name {
        "jan" => 1,
        "fév" | "fev" | "feb" => 2,
        "mar" => 3,
        "avr" | "apr" => 4,
        "mai" | "may" => 5,
        "juin" | "jun" => 6,
        "juil" | "jul" => 7,
        "aoû" | "aou" | "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "déc" | "dec" => 12,
        _ => return None,
    })
}

/// Un colis, reconstitué à partir de tous ses mails.
#[derive(Debug, Clone)]
struct Parcel {
    carrier: &'static str,
    reference: Option<String>,
    product: Option<String>,
    status: Status,
    expected: Option<NaiveDate>,
    late: bool,
    /// Le dernier mail citait d'autres articles.
    several: bool,
    notices: Vec<usize>,
}

impl Parcel {
    fn new(n: &Notice) -> Self {
        Self { carrier: n.carrier, reference: None, product: None, status: Status::Updated, expected: None, late: false, several: false, notices: Vec::new() }
    }

    fn matches(&self, n: &Notice) -> bool {
        if self.carrier != n.carrier {
            return false;
        }
        let same_product = matches!((&self.product, &n.product), (Some(a), Some(b)) if is_same_product(a, b));
        if let (Some(a), Some(b)) = (&self.reference, &n.reference) {
            // Une commande peut partir en plusieurs colis.
            return a == b && (same_product || self.product.is_none() || n.product.is_none() || self.is_order_of_several());
        }
        // Sans numéro à comparer, le même article a pu être recommandé depuis.
        same_product && !self.status.is_final()
    }

    fn is_order_of_several(&self) -> bool {
        self.status == Status::Ordered && self.several
    }

    fn add(&mut self, index: usize, n: &Notice) {
        // Le premier envoi donne son nom à une commande de plusieurs articles.
        let rename = self.is_order_of_several();
        self.notices.push(index);
        self.several = n.other_products;
        self.reference = self.reference.take().or_else(|| n.reference.clone());
        let longer = n.product.as_ref().map_or(0, String::len) > self.product.as_ref().map_or(0, String::len);
        if n.product.is_some() && (rename || longer) {
            self.product.clone_from(&n.product);
        }
        self.expected = n.expected.or(self.expected);
        // Les mails peuvent arriver dans le désordre : jamais de retour en arrière.
        self.status = self.status.max(n.status);
        self.late = n.late;
    }

    fn badge(&self, now: i64) -> Badge {
        let late = self.late && !self.status.is_final();
        let state = match self.status {
            _ if late => "Colis retardé",
            Status::Updated => "Colis en route",
            Status::Ordered => "Commandé",
            Status::Shipped => "Colis expédié",
            Status::OutForDelivery => "En livraison",
            Status::ReadyForPickup => "Colis à retirer",
            Status::Delivered => "Colis livré",
            Status::Cancelled => "Annulé",
        };
        let text = match self.expected.filter(|_| !self.status.is_final()) {
            Some(d) if self.status == Status::ReadyForPickup => format!("{state} · Avant {}", day(d, now)),
            Some(d) => format!("{state} · Livraison {}", day(d, now)),
            None => state.to_owned(),
        };
        let tone = match self.status {
            Status::Delivered => Tone::Delivered,
            Status::Cancelled => Tone::Cancelled,
            _ if late => Tone::Late,
            _ => Tone::OnItsWay,
        };
        Badge { text, step: self.status.step(), tone }
    }
}

/// Les objets coupent les noms longs, pas toujours au même endroit.
fn is_same_product(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || (a.chars().count().min(b.chars().count()) >= 8 && (a.starts_with(&b) || b.starts_with(&a)))
}

/// « aujourd'hui », « demain », « vendredi », puis « le 26 déc. ».
fn day(d: NaiveDate, now: i64) -> String {
    const WEEKDAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
    const MONTHS: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
    match (d - local(now).date_naive()).num_days() {
        0 => "aujourd'hui".into(),
        1 => "demain".into(),
        2..7 => WEEKDAYS[d.weekday().num_days_from_monday() as usize].into(),
        _ => format!("le {}{} {}", d.day(), if d.day() == 1 { "er" } else { "" }, MONTHS[d.month0() as usize]),
    }
}

/// État actuel du colis de chaque mail d'un compte, dans l'ordre reçu.
pub fn badges(notices: &[Notice], now: i64) -> Vec<Badge> {
    let mut order: Vec<usize> = (0..notices.len()).collect();
    order.sort_by_key(|&i| notices[i].received);
    let mut parcels: Vec<Parcel> = Vec::new();
    for i in order {
        let n = &notices[i];
        // Le plus récent d'abord : le même article a pu être commandé deux fois.
        let at = parcels.iter().rposition(|p| p.matches(n)).unwrap_or_else(|| {
            parcels.push(Parcel::new(n));
            parcels.len() - 1
        });
        parcels[at].add(i, n);
    }
    let mut out = vec![Badge { text: String::new(), step: 0, tone: Tone::OnItsWay }; notices.len()];
    for p in &parcels {
        let badge = p.badge(now);
        for &i in &p.notices {
            out[i] = badge.clone();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};

    const FROM: &str = "shipment-tracking@amazon.fr";
    const ORDER: &str = "404-1234567-7654321";
    const OTHER: &str = "404-9999999-7654321";

    /// Mercredi 23 décembre 2026, 10 h.
    fn now() -> i64 {
        Local.with_ymd_and_hms(2026, 12, 23, 10, 0, 0).unwrap().timestamp()
    }
    fn date(y: i32, m: u32, d: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(y, m, d)
    }
    fn notice(from: &str, subject: &str) -> Option<Notice> {
        Notice::recognise(from, subject, now())
    }
    fn entry(days_ago: i64, subject: &str, body: &str) -> Notice {
        let mut n = Notice::recognise(FROM, subject, now() - days_ago * 86_400).unwrap();
        n.read_body(body);
        n
    }
    fn texts(notices: &[Notice]) -> Vec<String> {
        badges(notices, now()).into_iter().map(|b| b.text).collect()
    }

    #[test]
    fn subjects_give_the_step() {
        use Status::*;
        for (from, subject, status) in [
            (FROM, "Commandé : « Hunger Games, Tome 3 »", Ordered),
            (FROM, "Expédié\u{a0}: \"Hunger Games\"", Shipped),
            (FROM, "En cours de livraison : « Hunger Games", OutForDelivery),
            (FROM, "Arrivée aujourd’hui : « X »", OutForDelivery),
            (FROM, "Colis prêt pour le retrait", ReadyForPickup),
            (FROM, "Livré : « X »", Delivered),
            (FROM, "Mise à jour de la date de livraison", Updated),
            (FROM, "Article annulé : « X »", Cancelled),
            (FROM, "Votre commande Amazon.fr de « X » a été expédiée !", Shipped),
            ("noreply@notif-colissimo-laposte.info", "Votre colis est en route", Shipped),
            ("noreply@notif-colissimo-laposte.info", "Votre colis sera livré demain", Shipped),
            ("noreply@notif-colissimo-laposte.info", "Votre colis sera livré aujourd'hui", OutForDelivery),
            ("noreply@notif-colissimo-laposte.info", "Votre colis a bien été distribué", Delivered),
            ("info@mondialrelay.fr", "Votre colis est disponible dans votre Point Relais", ReadyForPickup),
            ("x@dhl.com", "Your parcel has been delivered", Delivered),
        ] {
            assert_eq!(notice(from, subject).map(|n| n.status), Some(status), "{subject}");
        }
        assert_eq!(notice(FROM, "Expédié : « Hunger Games, Tome 3... »").unwrap().product.as_deref(), Some("Hunger Games, Tome 3"));
        assert_eq!(notice(FROM, "Expédié : \"Hunger Games, Tome").unwrap().product.as_deref(), Some("Hunger Games, Tome"));
    }

    #[test]
    fn other_mail_is_ignored() {
        for (from, subject) in [
            ("store-news@amazon.fr", "Nos offres de Noël"),
            (FROM, "Votre retour de « X »"),
            ("info@laposte.fr", "Vos timbres à prix réduit"),
            ("a@amazon.fr.exemple.test", "Expédié : « X »"),
            ("a@fakeamazon.fr", "Expédié : « X »"),
            ("ami@exemple.test", "Expédié : « X »"),
        ] {
            assert_eq!(notice(from, subject), None, "{from} {subject}");
        }
    }

    #[test]
    fn dates_are_relative_to_the_mail() {
        for (text, expected) in [
            ("aujourd'hui", date(2026, 12, 23)),
            ("demain", date(2026, 12, 24)),
            ("après-demain", date(2026, 12, 25)),
            ("vendredi", date(2026, 12, 25)),
            ("mardi", date(2026, 12, 29)),
            ("vendredi 8 janvier", date(2027, 1, 8)),
            ("le 1er août 2027", date(2027, 8, 1)),
            ("26 déc. - 28 déc.", date(2026, 12, 26)),
            ("le 26/12/2026 avant 18h", date(2026, 12, 26)),
            ("demain, 8h - 12h. Commandé le 20 décembre", date(2026, 12, 24)),
            ("Thursday, December 24 tomorrow", date(2026, 12, 24)),
            ("bientôt", None),
            ("31 février 2027", None),
        ] {
            assert_eq!(parse_date(text, now()), expected, "{text}");
        }
    }

    #[test]
    fn body_gives_number_and_date() {
        let n = entry(0, "Expédié : « X »", &format!("Bonjour,\nhttps://www.amazon.fr/404-0000000-0000000\nLivraison prévue :\r\n  jeudi 24 décembre\n\nN° de commande\n{ORDER}"));
        assert_eq!((n.reference.as_deref(), n.expected), (Some(ORDER), date(2026, 12, 24)));
        let mut n = notice("x@chronopost.fr", "Votre colis est en route").unwrap();
        n.read_body("Service client 0969391391. Numéro de suivi : XY123456789FR");
        assert_eq!(n.reference.as_deref(), Some("XY123456789FR"));
        assert_eq!(notice("x@laposte.fr", "Votre colis 6A12345678901 est en route").unwrap().reference.as_deref(), Some("6A12345678901"));
    }

    #[test]
    fn every_mail_of_a_parcel_shows_its_current_state() {
        let mails = [
            entry(3, "Commandé : « Hunger Games, Tome 3 : La révolte »", ORDER),
            entry(0, "En cours de livraison : « Hunger Games", &format!("{ORDER} Arrivée aujourd'hui")),
            entry(1, "Expédié : « Hunger Games, Tome 3 : La… »", &format!("{ORDER} Arrivée demain")),
            entry(0, "Livré : « Autre chose »", OTHER),
        ];
        let shown = badges(&mails, now());
        for b in &shown[..3] {
            assert_eq!((b.text.as_str(), b.step, b.tone), ("En livraison · Livraison aujourd'hui", 3, Tone::OnItsWay));
        }
        assert_eq!((shown[3].text.as_str(), shown[3].step, shown[3].tone), ("Colis livré", 4, Tone::Delivered));
    }

    #[test]
    fn an_order_may_ship_in_several_parcels() {
        let shown = texts(&[
            entry(5, "Commandé : « Livre » et 2 autres articles", ORDER),
            entry(3, "Livré : « Lampe de bureau »", ORDER),
            entry(2, "Expédié : « Chargeur »", ORDER),
        ]);
        assert_eq!(shown, ["Colis livré", "Colis livré", "Colis expédié"]);
        // Le même article, recommandé après une première livraison.
        let shown = texts(&[entry(9, "Livré : « Café en grains »", ""), entry(1, "Expédié : « Café en grains »", "")]);
        assert_eq!(shown, ["Colis livré", "Colis expédié"]);
    }

    #[test]
    fn delays_and_days() {
        let shown = badges(
            &[
                entry(3, "Expédié : « X »", &format!("{ORDER} Arrivée demain")),
                entry(1, "Mise à jour concernant la livraison", &format!("{ORDER} Votre colis est en retard. Nouvelle date : samedi")),
            ],
            now(),
        );
        assert_eq!((shown[0].text.as_str(), shown[0].tone), ("Colis retardé · Livraison samedi", Tone::Late));
        assert_eq!(day(date(2026, 12, 21).unwrap(), now()), "le 21 déc.");
        assert_eq!(day(date(2027, 1, 1).unwrap(), now()), "le 1er janv.");
    }
}
