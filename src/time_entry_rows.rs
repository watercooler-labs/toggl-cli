use crate::models::TimeEntry;
use colored::Colorize;
use jiff::{tz::TimeZone, Timestamp, ZonedDateTime};

/// One clock and column layout for a whole list or history picker.
pub struct TimeEntryRows {
    now: ZonedDateTime,
    verbose: bool,
    show_billable: bool,
}

impl TimeEntryRows {
    pub fn new(verbose: bool, show_billable: bool) -> Self {
        Self {
            now: ZonedDateTime::now(),
            verbose,
            show_billable,
        }
    }

    pub fn render(&self, entry: &TimeEntry) -> String {
        // Reserve the leading '$' column only for lists that use it.
        let summary = entry.to_string();
        let summary = if self.show_billable {
            summary.trim_end()
        } else {
            summary.trim()
        };
        let detail = if self.verbose {
            format!(
                "·  {}  ID {}",
                time_range(entry, self.now.time_zone()),
                entry.id
            )
        } else {
            format!("·  {}", relative_start(entry.start, &self.now))
        };
        format!("{summary}  {}", detail.dimmed())
    }
}

fn relative_start(start: Timestamp, now: &ZonedDateTime) -> String {
    // Compare local calendar days, but measure elapsed hours across clock changes.
    let days = (now.date() - now.time_zone().to_datetime(start).date()).get_days();
    let elapsed = now.timestamp() - start;
    let (count, unit) = match days {
        1 => return "yesterday".into(),
        -1 => return "tomorrow".into(),
        0 if elapsed.as_hours() != 0 => (elapsed.as_hours(), "hour"),
        0 if elapsed.as_mins() != 0 => (elapsed.as_mins(), "minute"),
        0 => return "just now".into(),
        days => (i64::from(days), "day"),
    };
    let plural = if count.abs() == 1 { "" } else { "s" };
    if count < 0 {
        format!("in {} {unit}{plural}", -count)
    } else {
        format!("{count} {unit}{plural} ago")
    }
}

fn time_range(entry: &TimeEntry, zone: &TimeZone) -> String {
    let start = zone.to_datetime(entry.start);
    let stop = entry.stop.map(|time| zone.to_datetime(time));
    let clock = if start.second() == 0 && stop.is_none_or(|end| end.second() == 0) {
        "%R"
    } else {
        "%T"
    };
    let end = match stop {
        None => "running".into(),
        Some(end) if start.date() == end.date() => end.strftime(clock).to_string(),
        Some(end) => format!("{} {}", end.date(), end.strftime(clock)),
    };
    format!("{} {} → {end}", start.date(), start.strftime(clock))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_entry_rows_lead_with_the_summary_and_keep_details_optional() {
        let now = "2026-12-24T09:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_zoned_datetime(TimeZone::fixed(jiff::tz::offset(1)));
        let entry = TimeEntry {
            id: 4_200_000_001,
            description: "Review".into(),
            start: "2026-12-23T22:00:00Z".parse().unwrap(),
            stop: Some("2026-12-23T23:30:00Z".parse().unwrap()),
            duration: 5400,
            ..TimeEntry::default()
        };
        for (verbose, detail) in [
            (false, "·  yesterday"),
            (
                true,
                "·  2026-12-23 23:00 → 2026-12-24 00:30  ID 4200000001",
            ),
        ] {
            let rows = TimeEntryRows {
                now: now.clone(),
                verbose,
                show_billable: false,
            };
            assert_eq!(
                rows.render(&entry),
                format!("[1:30:00]  –  Review  {}", detail.dimmed())
            );
        }
    }

    #[test]
    fn relative_start_uses_local_calendar_days_and_handles_future_entries() {
        let now = "2026-01-02T00:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_zoned_datetime(TimeZone::fixed(jiff::tz::offset(2)));
        for (start, expected) in [
            ("2026-01-02T00:29:30Z", "just now"),
            ("2026-01-02T00:29:00Z", "1 minute ago"),
            ("2026-01-02T00:15:00Z", "15 minutes ago"),
            ("2026-01-01T22:00:00Z", "2 hours ago"),
            ("2026-01-01T21:59:00Z", "yesterday"),
            ("2025-12-30T12:00:00Z", "3 days ago"),
            ("2026-01-02T01:30:00Z", "in 1 hour"),
            ("2026-01-02T22:00:00Z", "tomorrow"),
        ] {
            assert_eq!(
                relative_start(start.parse().unwrap(), &now),
                expected,
                "{start}"
            );
        }
    }

    #[test]
    fn time_ranges_use_local_dates_and_mark_running_entries() {
        let zone = TimeZone::posix("IST-5:30").unwrap();
        let mut entry = TimeEntry {
            start: "2026-12-09T18:00:15Z".parse().unwrap(),
            ..TimeEntry::default()
        };
        assert_eq!(time_range(&entry, &zone), "2026-12-09 23:30:15 → running");
        entry.stop = Some("2026-12-09T18:15:30Z".parse().unwrap());
        assert_eq!(time_range(&entry, &zone), "2026-12-09 23:30:15 → 23:45:30");
        entry.stop = Some("2026-12-09T19:00:00Z".parse().unwrap());
        assert_eq!(
            time_range(&entry, &zone),
            "2026-12-09 23:30:15 → 2026-12-10 00:30:00"
        );
    }

    #[test]
    fn relative_start_counts_elapsed_hours_across_the_repeated_hour() {
        let zone = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let now = "2026-11-01T06:45:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_zoned_datetime(zone);
        assert_eq!(
            relative_start("2026-11-01T05:45:00Z".parse().unwrap(), &now),
            "1 hour ago"
        );
    }
}
