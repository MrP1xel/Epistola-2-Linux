//! Lecture minimale d'une invitation iCalendar (`text/calendar`).

use crate::text;
use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub summary: String,
    pub start: i64,
    pub end: Option<i64>,
    pub all_day: bool,
    pub location: Option<String>,
    pub organizer: Option<String>,
}

impl Invitation {
    /// « Réunion de janvier, demain à 14:00 – 15:00 »
    pub fn describe(&self, now: i64) -> String {
        let when = text::full_time(self.start, now);
        if self.all_day {
            let day = when.rsplit_once(" à ").map_or(when.as_str(), |(d, _)| d);
            return format!("{}, {day}", self.summary);
        }
        match self.end {
            Some(end) if text::local(end).date_naive() == text::local(self.start).date_naive() => {
                format!("{}, {when} – {}", self.summary, text::local(end).format("%H:%M"))
            }
            _ => format!("{}, {when}", self.summary),
        }
    }
}

pub fn parse(ics: &str) -> Option<Invitation> {
    // Les lignes repliées commencent par une espace ou une tabulation.
    let unfolded = ics.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut depth = 0;
    let (mut summary, mut start, mut end, mut location, mut organizer) = (None, None, None, None, None);
    for line in unfolded.lines() {
        let Some((head, value)) = split_property(line) else { continue };
        let name = head.split(';').next().unwrap_or("").to_ascii_uppercase();
        match (name.as_str(), value.to_ascii_uppercase().as_str()) {
            ("BEGIN", "VEVENT") => depth = 1,
            ("END", "VEVENT") if depth == 1 => break,
            // Les blocs internes (VALARM) ont leurs propres propriétés.
            ("BEGIN", _) if depth > 0 => depth += 1,
            ("END", _) if depth > 1 => depth -= 1,
            _ if depth != 1 => {}
            ("SUMMARY", _) => summary = Some(unescape(value)),
            ("LOCATION", _) if !value.is_empty() => location = Some(unescape(value)),
            ("DTSTART", _) => start = moment(value),
            ("DTEND", _) => end = moment(value),
            ("ORGANIZER", _) => {
                let lower = value.to_ascii_lowercase();
                organizer = Some(if lower.starts_with("mailto:") { value[7..].to_owned() } else { value.to_owned() })
            }
            _ => {}
        }
    }
    let (start, all_day) = start?;
    Some(Invitation {
        summary: summary.filter(|s| !s.is_empty()).unwrap_or_else(|| "Événement".into()),
        start,
        end: end.map(|(e, _)| e),
        all_day,
        location,
        organizer,
    })
}

/// Sépare au premier « : » hors guillemets.
fn split_property(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    let i = line.find(|c| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ':' && !quoted
    })?;
    Some((&line[..i], line[i + 1..].trim_end()))
}

fn unescape(s: &str) -> String {
    s.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

/// Les heures avec TZID sont lues comme heure locale : l'interface le signale.
fn moment(value: &str) -> Option<(i64, bool)> {
    if let Some(utc) = value.strip_suffix('Z') {
        let t = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        return Some((Utc.from_utc_datetime(&t).timestamp(), false));
    }
    if let Ok(t) = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S") {
        return Some((Local.from_local_datetime(&t).earliest()?.timestamp(), false));
    }
    let d = NaiveDate::parse_from_str(value, "%Y%m%d").ok()?;
    Some((Local.from_local_datetime(&d.and_hms_opt(0, 0, 0)?).earliest()?.timestamp(), true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_event_and_ignores_alarm() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Réunion\\, jan\r\n vier\r\nDTSTART:20261225T130000Z\r\nDTEND:20261225T140000Z\r\nORGANIZER;CN=\"C: F\":mailto:claire@exemple.test\r\nBEGIN:VALARM\r\nSUMMARY:non\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let i = parse(ics).unwrap();
        assert_eq!(i.summary, "Réunion, janvier");
        assert_eq!(i.end.unwrap() - i.start, 3600);
        assert_eq!(i.organizer.as_deref(), Some("claire@exemple.test"));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse("bonjour"), None);
        assert_eq!(parse("BEGIN:VEVENT\nDTSTART:demain\nEND:VEVENT"), None);
        assert_eq!(parse("BEGIN:VEVENT\nORGANIZER:é\nDTSTART:x"), None);
    }
}
