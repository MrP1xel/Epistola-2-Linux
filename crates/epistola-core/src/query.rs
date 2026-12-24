//! Grammaire de recherche : `from:claire facture -promo (colis OR retour)`.

use crate::text::fold;
use chrono::{Local, NaiveDate, TimeZone};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// Texte libre ; `prefix` pour le mot en cours de frappe.
    Text { term: String, prefix: bool },
    From(String),
    To(String),
    Subject(String),
    Label(String),
    In(String),
    Account(String),
    Category(String),
    Flag(Flag),
    Before(i64),
    After(i64),
    Larger(i64),
    Smaller(i64),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Unread,
    Read,
    Flagged,
    Answered,
    Draft,
    Attachment,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Open,
    Close,
    Or,
    Not,
    Word { text: String, quoted: bool },
}

fn tokenize(input: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            c if c.is_whitespace() => {
                chars.next();
            }
            '(' => {
                chars.next();
                out.push(Token::Open);
            }
            ')' => {
                chars.next();
                out.push(Token::Close);
            }
            '-' => {
                chars.next();
                if chars.peek().is_some_and(|c| !c.is_whitespace()) {
                    out.push(Token::Not);
                }
            }
            _ => {
                let (mut text, mut quoted, mut in_quotes) = (String::new(), false, false);
                while let Some(&c) = chars.peek() {
                    if c == '"' {
                        in_quotes = !in_quotes;
                        quoted = true;
                    } else if !in_quotes && (c.is_whitespace() || c == '(' || c == ')') {
                        break;
                    } else {
                        text.push(c);
                    }
                    chars.next();
                }
                out.push(match text.as_str() {
                    "OR" | "OU" if !quoted => Token::Or,
                    "NOT" | "NON" if !quoted => Token::Not,
                    "AND" | "ET" if !quoted => continue,
                    "" => continue,
                    _ => Token::Word { text, quoted },
                });
            }
        }
    }
    out
}

/// Ne renvoie jamais d'erreur : une saisie incomplète est interprétée au mieux.
pub fn parse(input: &str, now: i64) -> Option<Expr> {
    let tokens = tokenize(input);
    let mut parser = Parser { tokens: &tokens, pos: 0, now, depth: 0 };
    let mut parts = Vec::new();
    while parser.pos < tokens.len() {
        parts.extend(parser.or());
        if parser.peek() == Some(&Token::Close) {
            parser.pos += 1;
        }
    }
    join(parts, Expr::And)
}

fn join(mut parts: Vec<Expr>, make: fn(Vec<Expr>) -> Expr) -> Option<Expr> {
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(make(parts)),
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    now: i64,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn or(&mut self) -> Option<Expr> {
        let mut parts: Vec<Expr> = self.and().into_iter().collect();
        while self.peek() == Some(&Token::Or) {
            self.pos += 1;
            parts.extend(self.and());
        }
        join(parts, Expr::Or)
    }

    fn and(&mut self) -> Option<Expr> {
        let mut parts = Vec::new();
        while !matches!(self.peek(), None | Some(Token::Or | Token::Close)) {
            parts.extend(self.unary());
        }
        join(parts, Expr::And)
    }

    fn unary(&mut self) -> Option<Expr> {
        let mut negate = false;
        while self.peek() == Some(&Token::Not) {
            self.pos += 1;
            negate = !negate;
        }
        let expr = match self.peek()? {
            Token::Open => {
                self.pos += 1;
                // Borne la récursion : au-delà, les parenthèses sont ignorées.
                if self.depth >= 32 {
                    return None;
                }
                self.depth += 1;
                let inner = self.or();
                self.depth -= 1;
                if self.peek() == Some(&Token::Close) {
                    self.pos += 1;
                }
                inner
            }
            Token::Word { text, quoted } => {
                let last = self.pos + 1 == self.tokens.len();
                let expr = word(text, *quoted, last, self.now);
                self.pos += 1;
                Some(expr)
            }
            _ => None,
        }?;
        Some(if negate { Expr::Not(Box::new(expr)) } else { expr })
    }
}

fn word(text: &str, quoted: bool, last: bool, now: i64) -> Expr {
    let plain = || Expr::Text { term: text.to_owned(), prefix: last && !quoted };
    let Some((key, value)) = text.split_once(':').filter(|(_, v)| !v.is_empty()) else {
        return plain();
    };
    let v = value.to_owned();
    match fold(key).as_str() {
        "from" | "de" => Some(Expr::From(v)),
        "to" | "a" => Some(Expr::To(v)),
        "subject" | "objet" => Some(Expr::Subject(v)),
        "label" | "etiquette" => Some(Expr::Label(v)),
        "in" | "dans" => Some(Expr::In(fold(value))),
        "account" | "compte" => Some(Expr::Account(v)),
        "category" | "categorie" => Some(Expr::Category(fold(value))),
        "is" | "est" => match fold(value).as_str() {
            "unread" | "non-lu" => Some(Expr::Flag(Flag::Unread)),
            "read" | "lu" => Some(Expr::Flag(Flag::Read)),
            "flagged" | "signale" => Some(Expr::Flag(Flag::Flagged)),
            "answered" | "replied" | "repondu" => Some(Expr::Flag(Flag::Answered)),
            "draft" | "brouillon" => Some(Expr::Flag(Flag::Draft)),
            _ => None,
        },
        "has" | "avec" => matches!(fold(value).as_str(), "attachment" | "piece-jointe" | "pj")
            .then_some(Expr::Flag(Flag::Attachment)),
        "before" | "avant" => date(value).map(Expr::Before),
        "after" | "apres" => date(value).map(Expr::After),
        "older" => age(value).map(|s| Expr::Before(now - s)),
        "newer" => age(value).map(|s| Expr::After(now - s)),
        "larger" => size(value).map(Expr::Larger),
        "smaller" => size(value).map(Expr::Smaller),
        _ => None,
    }
    .unwrap_or_else(plain)
}

fn date(s: &str) -> Option<i64> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").or_else(|_| NaiveDate::parse_from_str(s, "%d/%m/%Y")).ok()?;
    Some(Local.from_local_datetime(&d.and_hms_opt(0, 0, 0)?).earliest()?.timestamp())
}

fn split_number(s: &str) -> Option<(i64, String)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    Some((s[..end].parse().ok()?, s[end..].to_ascii_lowercase()))
}

fn age(s: &str) -> Option<i64> {
    let (n, unit) = split_number(s)?;
    let days = match unit.as_str() {
        "d" | "j" | "" => 1,
        "w" | "s" => 7,
        "m" => 30,
        "y" | "a" => 365,
        _ => return None,
    };
    n.checked_mul(days * 86_400)
}

fn size(s: &str) -> Option<i64> {
    let (n, unit) = split_number(s)?;
    let factor = match unit.as_str() {
        "" | "b" | "o" => 1,
        "k" | "kb" | "ko" => 1 << 10,
        "m" | "mb" | "mo" => 1 << 20,
        "g" | "gb" | "go" => 1 << 30,
        _ => return None,
    };
    n.checked_mul(factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str, prefix: bool) -> Expr {
        Expr::Text { term: t.into(), prefix }
    }

    #[test]
    fn boolean_example_from_the_specs() {
        assert_eq!(
            parse("(facture OR ticket) larger:1MB -from:promo", 0),
            Some(Expr::And(vec![
                Expr::Or(vec![text("facture", false), text("ticket", false)]),
                Expr::Larger(1 << 20),
                Expr::Not(Box::new(Expr::From("promo".into()))),
            ]))
        );
    }

    #[test]
    fn last_word_is_a_prefix_unless_quoted() {
        assert_eq!(parse("factu", 0), Some(text("factu", true)));
        assert_eq!(parse("\"la facture\"", 0), Some(text("la facture", false)));
        assert_eq!(parse("from:\"Claire Fontaine\"", 0), Some(Expr::From("Claire Fontaine".into())));
    }

    #[test]
    fn incomplete_input_never_panics() {
        for q in ["", "(", ")", "OR", "-", "NOT", "a OR", ") a", "from:", "is:xyz", "\"abc", "((((", "older:99999999999999999d", "before:hier"] {
            parse(q, 0);
        }
        parse(&"(".repeat(100_000), 0);
        assert_eq!(parse("older:30d", 86_400 * 30), Some(Expr::Before(0)));
    }
}
