//! Signatures dans le corps d'un message, séparées du texte par la ligne « -- » d'usage.
//!
//! Tout se lit dans le texte lui-même : un brouillon repris plus tard se comporte
//! donc comme un message qui vient d'être ouvert.

use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub id: i64,
    pub name: String,
    pub body: String,
}

const DELIMITER: &str = "-- \n";

/// Début de la citation ou du message transféré, sinon la fin du texte.
pub(crate) fn slot(body: &str) -> usize {
    let mut at = 0;
    let mut previous = 0;
    for line in body.split_inclusive('\n') {
        if line.starts_with("---------- Message transféré") {
            return at;
        }
        if line.starts_with('>') {
            // La ligne « Claire a écrit : » appartient à la citation.
            let introduced = body[previous..at].trim_end().ends_with(':');
            return if introduced { previous } else { at };
        }
        previous = at;
        at += line.len();
    }
    body.len()
}

/// Où se trouve la signature, lignes vides et séparateur compris.
fn current(body: &str) -> Option<Range<usize>> {
    let end = slot(body);
    let own = &body[..end];
    let at = if own.starts_with(DELIMITER) { 0 } else { own.rfind(&format!("\n{DELIMITER}"))? + 1 };
    Some(body[..at].trim_end_matches('\n').len()..end)
}

/// Texte de la signature présente, s'il y en a une.
pub fn find(body: &str) -> Option<&str> {
    let range = current(body)?;
    Some(body[range].trim_start_matches('\n').strip_prefix(DELIMITER)?.trim_end())
}

/// Met `signature` à la place de l'actuelle, avant la citation. `None` : la retire.
pub fn replace(body: &str, signature: Option<&str>) -> String {
    let range = current(body).unwrap_or_else(|| {
        let end = slot(body);
        body[..end].trim_end_matches('\n').len()..end
    });
    let (text, rest) = (&body[..range.start], &body[range.end..]);
    let gap = if rest.is_empty() { "" } else { "\n\n" };
    match signature.map(str::trim_end).filter(|s| !s.is_empty()) {
        Some(s) => format!("{text}\n\n{DELIMITER}{s}{gap}{rest}"),
        None => format!("{text}{gap}{rest}"),
    }
}

/// Comme `replace`, en gardant ce qui a été écrit sous une signature connue :
/// ce texte remonte au-dessus de la nouvelle.
pub fn swap(body: &str, known: &[Signature], signature: Option<&str>) -> String {
    let written = find(body).and_then(|present| {
        let below = known.iter().filter_map(|s| present.strip_prefix(s.body.trim_end())).filter(|r| r.starts_with('\n'));
        below.map(str::trim).min_by_key(|r| r.len()).filter(|r| !r.is_empty())
    });
    let Some(written) = written else { return replace(body, signature) };
    let mut own = replace(body, None);
    let at = own[..slot(&own)].trim_end_matches('\n').len();
    own.insert_str(at, &format!("\n\n{written}"));
    replace(&own, signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_written_below_survives_a_change() {
        let known = [Signature { id: 1, name: "A".into(), body: "Camille".into() }];
        let body = "Bonjour\n\n-- \nCamille\n\nPS : à demain";
        assert_eq!(swap(body, &known, Some("Travail")), "Bonjour\n\nPS : à demain\n\n-- \nTravail");
        assert_eq!(swap(body, &known, None), "Bonjour\n\nPS : à demain");
    }

    const REPLY: &str = "\n\nHier à 10:00, Claire a écrit :\n> Bonjour\n> -- \n> Claire\n";

    #[test]
    fn goes_before_the_quoted_message() {
        let b = replace(REPLY, Some("Camille\n06"));
        assert_eq!(b, "\n\n-- \nCamille\n06\n\nHier à 10:00, Claire a écrit :\n> Bonjour\n> -- \n> Claire\n");
        assert_eq!(find(&b), Some("Camille\n06"));
        assert_eq!(find(REPLY), None, "celle du message cité ne compte pas");
        assert_eq!(replace(&b, None), REPLY);
        let forward = "\n\n---------- Message transféré ----------\nDe : x";
        assert!(replace(forward, Some("C")).starts_with("\n\n-- \nC\n\n---------- Message"));
    }

    #[test]
    fn changing_keeps_the_text() {
        let b = replace("Bonjour,\n\nÀ demain", Some("Pro"));
        assert_eq!(b, "Bonjour,\n\nÀ demain\n\n-- \nPro");
        assert_eq!(replace(&b, Some("Perso")), "Bonjour,\n\nÀ demain\n\n-- \nPerso");
        assert_eq!(replace(&b, None), "Bonjour,\n\nÀ demain");
        assert_eq!(replace("", None), "");
        assert_eq!(find(&replace("", Some("Pro"))), Some("Pro"));
    }
}
