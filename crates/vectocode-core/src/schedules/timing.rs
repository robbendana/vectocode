//! Evaluate a saved schedule without starting work or reading the wall clock.
use super::{ScheduleError, ScheduleItem, ScheduleResult};
use chrono::{DateTime, Datelike, TimeZone, Utc};
use std::collections::BTreeSet;

type Field = BTreeSet<u32>;

fn invalid() -> ScheduleError {
    ScheduleError::Invalid(
        "Use five valid schedule fields (minute hour day month weekday). For example, 0 9 * * 1-5."
            .into(),
    )
}

fn parse_field(text: &str, low: u32, high: u32, names: &[&str]) -> ScheduleResult<Field> {
    let value = |s: &str| {
        s.parse::<u32>()
            .ok()
            .or_else(|| {
                names
                    .iter()
                    .position(|name| s.eq_ignore_ascii_case(name))
                    .map(|n| n as u32 + low)
            })
            .filter(|v| (low..=high).contains(v))
            .ok_or_else(invalid)
    };
    let mut field = Field::new();
    for piece in text.split(',') {
        let (span, step) = if let Some((span, step)) = piece.split_once('/') {
            (
                span,
                step.parse::<usize>()
                    .ok()
                    .filter(|&v| v > 0 && v <= (high - low + 1) as usize)
                    .ok_or_else(invalid)?,
            )
        } else {
            (piece, 1)
        };
        let (first, last) = if span == "*" {
            (low, high)
        } else if let Some((start, end)) = span.split_once('-') {
            (value(start)?, value(end)?)
        } else {
            let n = value(span)?;
            (n, if piece.contains('/') { high } else { n })
        };
        if first > last {
            return Err(invalid());
        }
        field.extend((first..=last).step_by(step));
    }
    Ok(field)
}

struct Calendar {
    minute: Field,
    hour: Field,
    day: Field,
    month: Field,
    weekday: Field,
    either_day: bool,
}

fn parse(expr: &str) -> ScheduleResult<Calendar> {
    let fields: Vec<_> = expr.split_whitespace().collect();
    let [minute, hour, day, month, weekday] = fields.as_slice() else {
        return Err(invalid());
    };
    Ok(Calendar {
        minute: parse_field(minute, 0, 59, &[])?,
        hour: parse_field(hour, 0, 23, &[])?,
        day: parse_field(day, 1, 31, &[])?,
        month: parse_field(
            month,
            1,
            12,
            &[
                "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
            ],
        )?,
        weekday: parse_field(
            weekday,
            0,
            7,
            &["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"],
        )?,
        either_day: !day.starts_with('*') && !weekday.starts_with('*'),
    })
}

pub(super) fn check_calendar(expr: &str) -> ScheduleResult<()> {
    parse(expr).map(|_| ())
}

/// The first occurrence strictly after 'now'. A nonexistent wall time is skipped.
/// During a fall-back hour each local time runs at most once.
pub fn next_occurrence(item: &ScheduleItem, now: DateTime<Utc>) -> ScheduleResult<DateTime<Utc>> {
    if item.kind == "loop" {
        return chrono::Duration::try_seconds(item.interval_secs)
            .filter(|_| item.interval_secs >= 5)
            .and_then(|d| now.checked_add_signed(d))
            .ok_or_else(|| {
                ScheduleError::Invalid(
                    "Choose an interval of at least 5 seconds within the supported date range."
                        .into(),
                )
            });
    }
    let calendar = parse(&item.cron)?;
    let zone: chrono_tz::Tz = item
        .cron_tz
        .parse()
        .map_err(|_| ScheduleError::Invalid("Choose a valid time zone.".into()))?;
    let mut date = now.with_timezone(&zone).date_naive();
    // A leap day may be separated by eight years across a century.
    for _ in 0..=366 * 8 {
        let weekday = date.weekday().num_days_from_sunday();
        let dow =
            calendar.weekday.contains(&weekday) || (weekday == 0 && calendar.weekday.contains(&7));
        let dom = calendar.day.contains(&date.day());
        let match_day = if calendar.either_day {
            dow || dom
        } else {
            dow && dom
        };
        if calendar.month.contains(&date.month()) && match_day {
            for &h in &calendar.hour {
                for &m in &calendar.minute {
                    let local = date.and_hms_opt(h, m, 0).ok_or_else(invalid)?;
                    if let Some(at) = zone.from_local_datetime(&local).earliest()
                        && at > now
                    {
                        return Ok(at.to_utc());
                    }
                }
            }
        }
        date = date.succ_opt().ok_or_else(invalid)?;
    }
    Err(ScheduleError::Invalid(
        "This calendar has no future occurrence. Check the date.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_calendar_dst_and_invalid_patterns() {
        let mut schedule = ScheduleItem {
            id: "fixture".into(),
            project_id: "default".into(),
            name: "Fixture".into(),
            cron: "0 9 * * MON-FRI".into(),
            cron_tz: "America/New_York".into(),
            prompt: "Read".into(),
            enabled: false,
            worktree: "main".into(),
            max_iterations: 2,
            run_count: 0,
            kind: "cron".into(),
            interval_secs: 5,
        };
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        let friday = at("2026-03-06T14:00:00Z");
        assert_eq!(
            next_occurrence(&schedule, friday).unwrap(),
            at("2026-03-09T13:00:00Z")
        );
        schedule.cron = "30 2 * * *".into();
        assert_eq!(
            next_occurrence(&schedule, at("2026-03-08T06:00:00Z")).unwrap(),
            at("2026-03-09T06:30:00Z")
        );
        schedule.cron = "30 1 * * *".into();
        assert_eq!(
            next_occurrence(&schedule, at("2026-11-01T05:30:00Z")).unwrap(),
            at("2026-11-02T06:30:00Z")
        );
        schedule.cron = "*/15 * * * *".into();
        assert_eq!(
            next_occurrence(&schedule, friday).unwrap(),
            at("2026-03-06T14:15:00Z")
        );
        for invalid in [
            "60 0 * * *",
            "* 12-2 * * *",
            "*/0 * * * *",
            "bad syntax",
            "* * 31 FEB *",
        ] {
            schedule.cron = invalid.into();
            assert!(next_occurrence(&schedule, friday).is_err());
        }
        schedule.kind = "loop".into();
        assert_eq!(
            next_occurrence(&schedule, friday).unwrap(),
            at("2026-03-06T14:00:05Z")
        );
    }
}
