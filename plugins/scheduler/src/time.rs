//! Task times. Everything a person or the model writes is in the user's time zone;
//! everything stored is milliseconds since the Unix epoch.

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use croner::Cron;
use std::str::FromStr;

const SHOWN: &str = "%Y-%m-%dT%H:%M";

#[derive(Debug, Clone, Copy)]
pub enum Zone {
    /// The device's zone.
    Local,
    Named(Tz),
}

impl Zone {
    /// Empty: the device's zone. Otherwise an IANA name such as `Asia/Tokyo`.
    pub fn parse(name: &str) -> Option<Zone> {
        match name.trim() {
            "" => Some(Zone::Local),
            n => n.parse().ok().map(Zone::Named),
        }
    }

    /// A wall-clock time in this zone. A time skipped by a clock change has no answer;
    /// one that occurs twice gets the first.
    fn at(&self, naive: NaiveDateTime) -> Option<i64> {
        match self {
            Zone::Local => Local.from_local_datetime(&naive).earliest().map(|d| d.timestamp_millis()),
            Zone::Named(tz) => tz.from_local_datetime(&naive).earliest().map(|d| d.timestamp_millis()),
        }
    }

    /// `2026-11-18T09:00`
    pub fn show(&self, ms: i64) -> String {
        match self {
            Zone::Local => Local.timestamp_millis_opt(ms).single().map(|d| d.format(SHOWN).to_string()),
            Zone::Named(tz) => tz.timestamp_millis_opt(ms).single().map(|d| d.format(SHOWN).to_string()),
        }
        .unwrap_or_default()
    }

    /// `2026-11-18T09:00`, with or without seconds, with a space for the `T`, or a full
    /// RFC 3339 time with its own offset.
    pub fn parse_at(&self, text: &str) -> Option<i64> {
        let text = text.trim();
        if let Ok(d) = DateTime::parse_from_rfc3339(text) {
            return Some(d.timestamp_millis());
        }
        ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"]
            .iter()
            .find_map(|f| NaiveDateTime::parse_from_str(text, f).ok())
            .and_then(|n| self.at(n))
    }

    /// The first time after `after` that the expression matches.
    pub fn next_cron(&self, cron: &Cron, after: i64) -> Option<i64> {
        fn next<Z: TimeZone>(cron: &Cron, from: Option<DateTime<Z>>) -> Option<i64> {
            // Whole seconds: the search keeps the fraction of the time it started from.
            cron.find_next_occurrence(&from?, false).ok().map(|d| d.timestamp() * 1000)
        }
        match self {
            Zone::Local => next(cron, Local.timestamp_millis_opt(after).single()),
            Zone::Named(tz) => next(cron, tz.timestamp_millis_opt(after).single()),
        }
    }
}

pub fn cron(expr: &str) -> Result<Cron, String> {
    Cron::from_str(expr).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokyo() -> Zone {
        Zone::parse("Asia/Tokyo").unwrap()
    }

    #[test]
    fn times_are_read_in_the_users_zone() {
        let z = tokyo();
        let ms = z.parse_at("2026-11-18T09:00").unwrap();
        assert_eq!(ms, DateTime::parse_from_rfc3339("2026-11-18T00:00:00Z").unwrap().timestamp_millis());
        assert_eq!(z.parse_at(" 2026-11-18 09:00:00 "), Some(ms));
        assert_eq!(z.parse_at("2026-11-18T01:00:00+01:00"), Some(ms));
        assert_eq!(z.show(ms), "2026-11-18T09:00");
        assert_eq!(z.parse_at("next friday"), None);
        assert!(Zone::parse("Mars/Olympus").is_none());
    }

    #[test]
    fn cron_follows_the_zone_and_the_weekdays() {
        let z = tokyo();
        let c = cron("0 8 * * 1-5").unwrap();
        // Friday 20:00 in Tokyo: the next weekday 08:00 is Monday.
        let friday = z.parse_at("2026-11-13T20:00").unwrap();
        assert_eq!(z.show(z.next_cron(&c, friday).unwrap()), "2026-11-16T08:00");
        // Exactly on a match, the next one is the day after.
        let monday = z.parse_at("2026-11-16T08:00").unwrap();
        assert_eq!(z.show(z.next_cron(&c, monday).unwrap()), "2026-11-17T08:00");
        assert_eq!(z.next_cron(&c, monday + 446), z.next_cron(&c, monday));
        assert!(cron("every morning").is_err());
    }

    #[test]
    fn a_skipped_hour_has_no_time_and_a_repeated_one_takes_the_first() {
        let z = Zone::parse("Europe/Berlin").unwrap();
        assert_eq!(z.parse_at("2026-03-29T02:30"), None);
        let first = z.parse_at("2026-10-25T02:30").unwrap();
        assert_eq!(first, DateTime::parse_from_rfc3339("2026-10-25T00:30:00Z").unwrap().timestamp_millis());
    }
}
