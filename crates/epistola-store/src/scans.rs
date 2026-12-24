//! Verdicts de l'antivirus et file des fichiers à analyser.

use crate::{Result, Store, now};
use epistola_core::MessageId;
use rusqlite::{OptionalExtension, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Aucun virus connu, ce qui n'est pas une garantie.
    Clean,
    Infected(String),
    /// Fichier que l'antivirus n'a pas pu lire, avec la raison.
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub verdict: Verdict,
    pub signatures: i64,
    pub at: i64,
}

/// Ce qu'on sait d'une pièce jointe.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Safety {
    pub part: usize,
    pub scan: Option<Scan>,
    pub warnings: Vec<String>,
}

impl Safety {
    pub fn threat(&self) -> Option<&str> {
        match &self.scan.as_ref()?.verdict {
            Verdict::Infected(name) => Some(name),
            _ => None,
        }
    }
}

/// Pièces jointes d'un virus connu, à joindre à `messages m`.
pub(crate) const INFECTED: &str =
    "EXISTS (SELECT 1 FROM attachments a JOIN scans s ON s.sha256 = a.sha256 WHERE a.message_id = m.id AND s.verdict = 'infected')";

impl Store {
    pub fn scan(&self, sha256: &str) -> Result<Option<Scan>> {
        Ok(self
            .db
            .prepare_cached("SELECT verdict, detail, signatures, scanned_at FROM scans WHERE sha256 = ?1")?
            .query_row([sha256], |r| Ok(scan(&r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?)
    }

    pub fn set_scan(&self, sha256: &str, verdict: &Verdict, signatures: i64) -> Result<()> {
        let (kind, detail) = match verdict {
            Verdict::Clean => ("clean", None),
            Verdict::Infected(d) => ("infected", Some(d)),
            Verdict::Skipped(d) => ("skipped", Some(d)),
        };
        self.db.execute(
            "INSERT OR REPLACE INTO scans (sha256, verdict, detail, signatures, scanned_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![sha256, kind, detail, signatures, now()],
        )?;
        Ok(())
    }

    /// Empreinte et signes de danger d'une pièce jointe. Une empreinte vide : fichier introuvable.
    pub fn set_fingerprint(&self, message: MessageId, part: usize, sha256: &str, warnings: &[String]) -> Result<()> {
        self.db.execute(
            "UPDATE attachments SET sha256 = ?3, warnings = ?4 WHERE message_id = ?1 AND imap_part = ?2",
            params![message, part.to_string(), sha256, serde_json::to_string(warnings)?],
        )?;
        Ok(())
    }

    /// Messages dont une pièce jointe attend son examen.
    ///
    /// `signatures` vaut 0 sans antivirus : seuls les signes de danger sont alors cherchés.
    /// Les fichiers déjà analysés ne le sont de nouveau, avec de nouvelles définitions, que depuis `since`.
    pub fn scan_queue(&self, signatures: i64, since: i64, limit: usize) -> Result<Vec<MessageId>> {
        self.db
            .prepare_cached(
                "SELECT m.id FROM messages m WHERE m.body_state = 'cached' AND m.eml_path IS NOT NULL AND EXISTS (
                   SELECT 1 FROM attachments a LEFT JOIN scans s ON s.sha256 = a.sha256
                   WHERE a.message_id = m.id AND (a.sha256 IS NULL
                     OR (?1 > 0 AND a.sha256 <> '' AND (s.sha256 IS NULL OR (s.signatures < ?1 AND m.date >= ?2)))))
                 ORDER BY m.date DESC LIMIT ?3",
            )?
            .query_map(params![signatures, since, limit as i64], |r| r.get(0))?
            .map(|r| r.map_err(Into::into))
            .collect()
    }

    pub fn safety(&self, message: MessageId) -> Result<Vec<Safety>> {
        self.db
            .prepare_cached(
                "SELECT a.imap_part, a.warnings, s.verdict, s.detail, s.signatures, s.scanned_at
                 FROM attachments a LEFT JOIN scans s ON s.sha256 = a.sha256 WHERE a.message_id = ?1",
            )?
            .query_map([message], |r| {
                Ok(Safety {
                    part: r.get::<_, String>(0)?.parse().unwrap_or(0),
                    warnings: r.get::<_, Option<String>>(1)?.and_then(|w| serde_json::from_str(&w).ok()).unwrap_or_default(),
                    scan: match r.get::<_, Option<String>>(2)? {
                        Some(v) => Some(scan(&v, r.get(3)?, r.get(4)?, r.get(5)?)),
                        None => None,
                    },
                })
            })?
            .map(|r| r.map_err(Into::into))
            .collect()
    }
}

fn scan(verdict: &str, detail: Option<String>, signatures: i64, at: i64) -> Scan {
    let detail = detail.unwrap_or_default();
    let verdict = match verdict {
        "clean" => Verdict::Clean,
        "infected" => Verdict::Infected(detail),
        _ => Verdict::Skipped(detail),
    };
    Scan { verdict, signatures, at }
}
