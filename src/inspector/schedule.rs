//! Job schedules: `every <n>m|h|d` or a five-field cron in local time (hand-written, no names).
//!
//! Cron fields: minute 0-59, hour 0-23, day 1-31, month 1-12, weekday 0-7 (0 and 7 are
//! Sunday). Each field is a list of `*`, `n`, `a-b`, optionally with `/step`. When both day
//! and weekday are restricted, either one matching is enough (classic cron).

use std::fmt;

use chrono::{
    DateTime, Datelike, Duration, Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Timelike,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Schedule {
    Every { secs: i64, label: String },
    Cron(Cron),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cron {
    label: String,
    minute: u64,
    hour: u64,
    day: u64,
    month: u64,
    weekday: u64,
    day_star: bool,
    weekday_star: bool,
}

/// How far `next_after` looks: enough for a Feb 29 cron across a non-leap century year.
const HORIZON_DAYS: i64 = 8 * 366;

impl Schedule {
    pub fn parse(s: &str) -> anyhow::Result<Schedule> {
        let s = s.trim();
        if let Some(rest) = s.strip_prefix("every") {
            let rest = rest.trim();
            let (num, unit) = rest.split_at(
                rest.find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len()),
            );
            let n: i64 = num
                .parse()
                .map_err(|_| anyhow::anyhow!("schedule {s:?}: expected `every <n>m|h|d`"))?;
            let mult = match unit {
                "m" => 60,
                "h" => 3600,
                "d" => 86400,
                _ => anyhow::bail!("schedule {s:?}: the unit is m, h or d"),
            };
            if n == 0 {
                anyhow::bail!("schedule {s:?}: the interval must be positive");
            }
            return Ok(Schedule::Every {
                secs: n * mult,
                label: format!("every {n}{unit}"),
            });
        }
        Ok(Schedule::Cron(Cron::parse(s)?))
    }

    pub fn is_every(&self) -> bool {
        matches!(self, Schedule::Every { .. })
    }

    pub fn next_after(&self, after: DateTime<Local>) -> DateTime<Local> {
        next_after_with(self, after, &Local)
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Schedule::Every { label, .. } => f.write_str(label),
            Schedule::Cron(c) => f.write_str(&c.label),
        }
    }
}

fn bit(set: u64, n: u32) -> bool {
    set & (1u64 << n) != 0
}

/// One cron field as a bit set over `lo..=hi`; the flag says whether it starts with `*`.
fn field(text: &str, lo: u32, hi: u32) -> anyhow::Result<(u64, bool)> {
    let mut set = 0u64;
    for item in text.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((r, st)) => {
                let st: u32 = st
                    .parse()
                    .map_err(|_| anyhow::anyhow!("bad step in {item:?}"))?;
                if st == 0 {
                    anyhow::bail!("step 0 in {item:?}");
                }
                (r, st)
            }
            None => (item, 1),
        };
        let num = |v: &str| -> anyhow::Result<u32> {
            let n: u32 = v
                .parse()
                .map_err(|_| anyhow::anyhow!("{v:?} is not a number (names are not supported)"))?;
            if n < lo || n > hi {
                anyhow::bail!("{n} is outside {lo}-{hi}");
            }
            Ok(n)
        };
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (num(a)?, num(b)?)
        } else {
            let a = num(range)?;
            (a, if step > 1 { hi } else { a })
        };
        if a > b {
            anyhow::bail!("empty range {range:?}");
        }
        let mut v = a;
        while v <= b {
            set |= 1u64 << v;
            v += step;
        }
    }
    Ok((set, text.starts_with('*')))
}

fn days_in_month(month: u32) -> u32 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Cron {
    fn parse(s: &str) -> anyhow::Result<Cron> {
        let parts: Vec<&str> = s.split_whitespace().collect();
        if parts.len() != 5 {
            anyhow::bail!("schedule {s:?}: expected `every <n>m|h|d` or five cron fields");
        }
        let ctx = |e: anyhow::Error| anyhow::anyhow!("schedule {s:?}: {e}");
        let (minute, _) = field(parts[0], 0, 59).map_err(ctx)?;
        let (hour, _) = field(parts[1], 0, 23).map_err(ctx)?;
        let (day, day_star) = field(parts[2], 1, 31).map_err(ctx)?;
        let (month, _) = field(parts[3], 1, 12).map_err(ctx)?;
        let (mut weekday, weekday_star) = field(parts[4], 0, 7).map_err(ctx)?;
        if bit(weekday, 7) {
            weekday = (weekday & !(1 << 7)) | 1;
        }
        let c = Cron {
            label: parts.join(" "),
            minute,
            hour,
            day,
            month,
            weekday,
            day_star,
            weekday_star,
        };
        // Only a restricted day under an unrestricted weekday can be impossible (`31 4`).
        if weekday_star && !day_star {
            let possible = (1..=12)
                .filter(|m| bit(month, *m))
                .any(|m| (1..=days_in_month(m)).any(|d| bit(day, d)));
            if !possible {
                anyhow::bail!("schedule {s:?}: no such date ever comes");
            }
        }
        Ok(c)
    }

    fn date_matches(&self, d: NaiveDate) -> bool {
        if !bit(self.month, d.month()) {
            return false;
        }
        let dom = bit(self.day, d.day());
        let dow = bit(self.weekday, d.weekday().num_days_from_sunday());
        if self.day_star || self.weekday_star {
            dom && dow
        } else {
            dom || dow
        }
    }

    /// The next local wall-clock minute after `start - 1 min` that matches, within the horizon.
    fn next_naive(&self, start: NaiveDateTime) -> Option<NaiveDateTime> {
        let limit = start.date() + Duration::days(HORIZON_DAYS);
        let mut t = start;
        while t.date() <= limit {
            if !self.date_matches(t.date()) {
                t = (t.date() + Duration::days(1)).and_hms_opt(0, 0, 0)?;
                continue;
            }
            if !bit(self.hour, t.hour()) {
                t = t.with_minute(0)? + Duration::hours(1);
                continue;
            }
            if !bit(self.minute, t.minute()) {
                t += Duration::minutes(1);
                continue;
            }
            return Some(t);
        }
        None
    }
}

/// The first run strictly after `after`. A wall-clock time that does not exist (clocks
/// jumped forward) runs at the first minute after the gap; a repeated hour runs once.
pub fn next_after_with<Tz: TimeZone>(s: &Schedule, after: DateTime<Tz>, tz: &Tz) -> DateTime<Tz> {
    let cron = match s {
        Schedule::Every { secs, .. } => return after + Duration::seconds(*secs),
        Schedule::Cron(c) => c,
    };
    let base = after.naive_local();
    let mut t = base
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(base)
        + Duration::minutes(1);
    while let Some(m) = cron.next_naive(t) {
        let mut g = m;
        // Walk out of a gap minute by minute (a gap is at most a few hours).
        for _ in 0..(24 * 60) {
            if let Some(dt) = pick(tz.from_local_datetime(&g)) {
                if dt > after {
                    return dt;
                }
                break;
            }
            g += Duration::minutes(1);
        }
        t = m + Duration::minutes(1);
    }
    // Unreachable for a parsed schedule (`parse` refuses crons with no possible date).
    after + Duration::days(1)
}

/// The instant of a local wall-clock time: the earliest of a repeated one, none in a gap.
pub fn pick<T>(r: LocalResult<T>) -> Option<T> {
    match r {
        LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => Some(t),
        LocalResult::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .earliest()
            .unwrap()
    }

    #[test]
    fn every_parses_and_steps() {
        let s = Schedule::parse("every 15m").unwrap();
        assert_eq!(
            s.next_after(local(2026, 11, 23, 13, 45)),
            local(2026, 11, 23, 14, 0)
        );
        assert!(s.is_every());
        assert_eq!(s.to_string(), "every 15m");
    }

    #[test]
    fn cron_next_weekday_evening() {
        let s = Schedule::parse("0 19 * * 1-5").unwrap();
        assert!(!s.is_every());
        assert_eq!(
            s.next_after(local(2026, 11, 27, 19, 0)),
            local(2026, 11, 30, 19, 0)
        ); // Fri → Mon
        assert_eq!(s.to_string(), "0 19 * * 1-5");
    }

    #[test]
    fn cron_lists_steps_and_sunday_seven() {
        let s = Schedule::parse("*/20 9,17 * * 7").unwrap();
        assert_eq!(
            s.next_after(local(2026, 11, 29, 9, 5)),
            local(2026, 11, 29, 9, 20)
        );
        assert_eq!(
            s.next_after(local(2026, 11, 29, 9, 40)),
            local(2026, 11, 29, 17, 0)
        );
    }

    #[test]
    fn cron_day_and_weekday_either_matches() {
        // classic cron: both restricted → either one matches
        let s = Schedule::parse("0 9 1 * 1").unwrap();
        assert_eq!(
            s.next_after(local(2026, 11, 23, 10, 0)),
            local(2026, 11, 30, 9, 0)
        ); // Monday
        assert_eq!(
            s.next_after(local(2026, 11, 30, 10, 0)),
            local(2026, 12, 1, 9, 0)
        ); // the 1st
    }

    #[test]
    fn cron_leap_day_finds_the_next_leap_year() {
        let s = Schedule::parse("0 0 29 2 *").unwrap();
        assert_eq!(
            s.next_after(local(2026, 3, 1, 0, 0)),
            local(2028, 2, 29, 0, 0)
        );
    }

    #[test]
    fn bad_schedules_are_refused() {
        for bad in [
            "every",
            "every 0m",
            "every 5x",
            "every m",
            "61 * * * *",
            "* * *",
            "0 9 * * mon",
            "0 0 31 4 *",
            "0 0 30 2 *",
            "*/0 * * * *",
            "5-1 * * * *",
            "* * * * 8",
        ] {
            assert!(Schedule::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn pick_takes_single_or_earliest_and_skips_gaps() {
        assert_eq!(pick(LocalResult::Single(1)), Some(1));
        assert_eq!(pick(LocalResult::Ambiguous(1, 2)), Some(1));
        assert_eq!(pick(LocalResult::<i32>::None), None);
    }
}
