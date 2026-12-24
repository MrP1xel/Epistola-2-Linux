//! Classement en catégories, avec un motif toujours affichable.
//!
//! Le premier signal qui correspond l'emporte. Les règles viennent de
//! l'utilisateur : une facture ou une commande n'est jamais une publicité, et
//! « no reply » ne dit rien de la catégorie.

use crate::model::{Category, LABEL_KEEP, SmartMailbox};
use crate::text::fold;

#[derive(Debug, Clone, Default)]
pub struct Signals<'a> {
    pub from_name: &'a str,
    pub from_addr: &'a str,
    pub subject: &'a str,
    /// Extrait ou corps, selon ce qui est déjà téléchargé.
    pub text: &'a str,
    pub attachment_names: &'a [String],
    pub labels: &'a [String],
    pub list_unsubscribe: bool,
    /// `Auto-Submitted` autre que « no », ou `Precedence: bulk`.
    pub automatic: bool,
    pub known_sender: bool,
    pub vip: bool,
    pub learned: Option<LearnedRule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearnedRule {
    pub pattern: String,
    pub category: Category,
    pub mailbox: Option<SmartMailbox>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub category: Category,
    pub mailbox: Option<SmartMailbox>,
    pub reason: String,
}

fn verdict(category: Category, mailbox: Option<SmartMailbox>, reason: impl Into<String>) -> Classification {
    Classification { category, mailbox, reason: reason.into() }
}

/// Mots entiers, accents déjà retirés ; `x` reconnaît aussi le pluriel `xs`.
fn has_phrase(haystack: &str, phrase: &str) -> bool {
    haystack.match_indices(phrase).any(|(i, _)| {
        let before = haystack[..i].chars().next_back();
        let mut after = haystack[i + phrase.len()..].chars();
        let mut next = after.next();
        if next == Some('s') {
            next = after.next();
        }
        !before.is_some_and(char::is_alphanumeric) && !next.is_some_and(char::is_alphanumeric)
    })
}

fn any_phrase(haystack: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| has_phrase(haystack, p))
}

const RECEIPT: &[&str] = &["ticket de caisse", "e-ticket", "ticket de paiement", "recu de paiement", "votre recu", "receipt"];
const INVOICE_SUBJECT: &[&str] = &["facture", "echeancier", "avis d'echeance", "releve de compte", "invoice", "quittance"];
const INVOICE_TEXT: &[&str] = &["montant a payer", "facture en piece jointe", "votre facture", "facture jointe", "prelevement de votre facture", "date d'echeance"];
const PARCEL_SUBJECT: &[&str] = &[
    "colis", "commande", "expedie", "expediee", "expedition", "livraison", "livre", "livree",
    "point relais", "votre retour", "remboursement", "your order", "shipped", "delivered",
];
const PARCEL_TEXT: &[&str] = &[
    "numero de suivi", "suivez votre colis", "suivre votre colis", "suivre mon colis", "votre colis",
    "point relais", "confirmation de commande", "votre commande a ete", "tracking number",
];
/// Un objet promotionnel parle souvent de livraison ou de commande.
const PROMO: &[&str] = &[
    "livraison gratuite", "livraison offerte", "promo", "promotion", "soldes", "code promo", "offre",
    "offres du jour", "reduction", "remise", "vente flash", "bon plan", "bons plans", "black friday", "newsletter",
];
const NOTICE: &[&str] = &[
    "alerte de securite", "nouvelle connexion", "code de verification", "code de connexion", "renouvellement",
    "a ete renouvele", "rapport", "notification", "mise a jour", "confirmation d'inscription", "maintenance",
    "conditions generales", "security alert", "verification code",
];

pub fn classify(s: &Signals) -> Classification {
    use Category::*;
    use SmartMailbox::*;

    if let Some(rule) = &s.learned {
        return verdict(rule.category, rule.mailbox, format!("Règle apprise : {}", rule.pattern));
    }

    let subject = fold(s.subject);
    let text = fold(s.text);
    let sender = fold(&format!("{} {}", s.from_name, s.from_addr));
    let labels: Vec<String> = s.labels.iter().map(|l| fold(l)).collect();
    let labelled = |name: &str| labels.iter().any(|l| l == name);

    let fitness = labelled("fitness club") || has_phrase(&sender, "fitness club");
    if fitness {
        // Une inscription déjà confirmée n'attend plus rien.
        return if any_phrase(&subject, &["confirmation", "inscription confirmee", "inscription validee"])
            || any_phrase(&text, &["inscription est confirmee", "inscription confirmee", "bien inscrit"])
        {
            verdict(Updates, None, "Fitness Club : inscription confirmée")
        } else {
            verdict(Primary, None, "Fitness Club : action possible")
        };
    }
    if labelled("commandes") {
        return verdict(Transactions, Some(Parcels), "Étiquette Commandes");
    }
    if labelled(&fold(LABEL_KEEP)) {
        return verdict(Transactions, Some(Invoices), "Étiquette A CONSERVER");
    }

    // Factures et colis passent avant toute idée de publicité.
    if any_phrase(&subject, RECEIPT) {
        return verdict(Transactions, Some(Invoices), "Ticket de caisse détecté");
    }
    let invoice_file = s.attachment_names.iter().any(|n| {
        let n = fold(n).replace(['_', '-', '.'], " ");
        n.ends_with(" pdf") && any_phrase(&n, &["facture", "invoice", "echeancier", "ticket", "recu", "quittance", "releve"])
    });
    if invoice_file {
        return verdict(Transactions, Some(Invoices), "Facture en pièce jointe");
    }
    if any_phrase(&subject, INVOICE_SUBJECT) || any_phrase(&text, INVOICE_TEXT) {
        return verdict(Transactions, Some(Invoices), "Facture détectée");
    }
    if crate::parcel::Notice::recognise(s.from_addr, s.subject, 0).is_some() {
        return verdict(Transactions, Some(Parcels), format!("Colis ou commande : {}", if s.from_name.trim().is_empty() { s.from_addr } else { s.from_name.trim() }));
    }
    let promo_subject = any_phrase(&subject, PROMO);
    if any_phrase(&text, PARCEL_TEXT) || (any_phrase(&subject, PARCEL_SUBJECT) && !promo_subject) {
        // Un proche qui parle d'un colis reste une personne.
        if !(s.known_sender && !s.list_unsubscribe && !s.automatic) {
            let who = if s.from_name.trim().is_empty() { s.from_addr } else { s.from_name.trim() };
            return verdict(Transactions, Some(Parcels), format!("Colis ou commande : {who}"));
        }
    }

    if labelled("publicite") || labelled("newsletters") || labelled("newsletter") {
        return verdict(Promotions, None, "Étiquette publicité ou newsletter");
    }
    if labelled("investissement") || labelled("notifications") {
        return verdict(Updates, None, "Étiquette de notification");
    }

    if s.vip {
        return verdict(Primary, None, "Expéditeur VIP");
    }
    if s.known_sender && !s.automatic {
        return verdict(Primary, None, "Expéditeur connu");
    }
    if s.list_unsubscribe {
        return verdict(Promotions, None, "Liste de diffusion");
    }
    if s.automatic || any_phrase(&subject, NOTICE) {
        return verdict(Updates, None, "Notification automatique");
    }
    if looks_human(s.from_addr) {
        verdict(Primary, None, "Personne probable")
    } else {
        verdict(Updates, None, "Expéditeur automatique probable")
    }
}

fn looks_human(addr: &str) -> bool {
    let local = fold(addr.split('@').next().unwrap_or("")).replace(['.', '_', '-', '+'], "");
    !["noreply", "nereponse", "nepasrepondre", "donotreply", "notification", "notify", "newsletter", "mailer", "bounce", "alert", "automatic", "support", "info", "service"]
        .iter()
        .any(|w| local.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: Signals) -> (Category, Option<SmartMailbox>) {
        let c = classify(&s);
        assert!(!c.reason.is_empty());
        (c.category, c.mailbox)
    }

    #[test]
    fn usual_automatic_mail_is_not_primary() {
        for (addr, subject, list) in [
            ("no-reply@accounts.google.com", "Security alert", false),
            ("ne-pas-repondre@paie.test", "Nouveau bulletin disponible", false),
            ("contact@podcast.test", "On était 1 000. Merci !", true),
        ] {
            let s = Signals { from_addr: addr, subject, list_unsubscribe: list, ..Default::default() };
            assert_ne!(run(s).0, Category::Primary, "{addr}");
        }
    }

    #[test]
    fn invoice_is_never_promotional() {
        let s = Signals {
            from_addr: "promo@boutique.test",
            subject: "Votre facture et nos offres du jour",
            list_unsubscribe: true,
            ..Default::default()
        };
        assert_eq!(run(s), (Category::Transactions, Some(SmartMailbox::Invoices)));
        let files = ["Facture_2026-114.pdf".to_owned()];
        let s = Signals { from_addr: "a@b.test", subject: "Bonjour", attachment_names: &files, list_unsubscribe: true, ..Default::default() };
        assert_eq!(run(s), (Category::Transactions, Some(SmartMailbox::Invoices)));
    }

    #[test]
    fn order_is_never_promotional() {
        for subject in ["Votre colis arrive demain", "Commande n° 42 expédiée", "Livré : votre paquet"] {
            let s = Signals { from_addr: "no-reply@amazon.test", from_name: "Amazon", subject, list_unsubscribe: true, ..Default::default() };
            assert_eq!(run(s), (Category::Transactions, Some(SmartMailbox::Parcels)), "{subject}");
        }
    }

    #[test]
    fn free_shipping_ad_is_not_an_order() {
        let s = Signals { from_addr: "news@shop.test", subject: "Livraison gratuite ce week-end", list_unsubscribe: true, ..Default::default() };
        assert_eq!(run(s), (Category::Promotions, None));
    }

    #[test]
    fn receipts_and_fitness_club() {
        let s = Signals { from_addr: "noreply@magasin.test", subject: "Votre ticket de caisse", ..Default::default() };
        assert_eq!(run(s), (Category::Transactions, Some(SmartMailbox::Invoices)));
        let s = Signals { from_addr: "x@y.test", from_name: "Fitness Club", subject: "Randonnée de dimanche", text: "Inscriptions ouvertes", list_unsubscribe: true, ..Default::default() };
        assert_eq!(run(s), (Category::Primary, None));
        let labels = ["Fitness Club".to_owned()];
        let s = Signals { from_addr: "x@y.test", subject: "Confirmation d'inscription", labels: &labels, ..Default::default() };
        assert_eq!(run(s), (Category::Updates, None));
    }

    #[test]
    fn no_reply_says_nothing_about_category() {
        let base = Signals { from_addr: "no-reply@x.test", ..Default::default() };
        assert_eq!(run(Signals { subject: "Votre facture", ..base.clone() }).0, Category::Transactions);
        assert_eq!(run(Signals { subject: "Nos nouveautés", list_unsubscribe: true, ..base.clone() }).0, Category::Promotions);
        assert_eq!(run(Signals { subject: "Bonjour", ..base }).0, Category::Updates);
    }

    #[test]
    fn unknown_is_never_hidden_in_promotions() {
        let s = Signals { from_addr: "claire@exemple.test", subject: "Réunion", ..Default::default() };
        assert_eq!(run(s).0, Category::Primary);
    }

    #[test]
    fn learned_rule_wins() {
        let s = Signals {
            subject: "Votre facture",
            learned: Some(LearnedRule { pattern: "x.test".into(), category: Category::Updates, mailbox: None }),
            ..Default::default()
        };
        assert_eq!(classify(&s).reason, "Règle apprise : x.test");
    }

    #[test]
    fn words_are_matched_whole() {
        assert!(!has_phrase("delivree", "livre"));
        assert!(!has_phrase("un manufacture", "facture"));
        assert!(has_phrase("vos factures", "facture"));
    }
}
