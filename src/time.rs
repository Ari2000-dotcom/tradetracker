//! Times are plain seconds on the Indian clock (Unix time + 5:30), so a day begins at a multiple of 86400.
use std::time::{SystemTime, UNIX_EPOCH};

pub const DAY: i64 = 86400;
/// Seconds from midnight: 9:15 and 15:30.
pub const OPEN: i64 = 9 * 3600 + 15 * 60;
pub const CLOSE: i64 = 15 * 3600 + 30 * 60;

pub fn unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
pub fn now() -> i64 {
    unix() + 19800
}
pub fn day(t: i64) -> i64 {
    t.div_euclid(DAY)
}
/// Days since 1970 of a calendar date.
pub fn from_ymd(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}
pub fn ymd(day: i64) -> (i64, i64, i64) {
    let z = day + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// 0 for Monday.
pub fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}
pub fn iso(day: i64) -> String {
    let (y, m, d) = ymd(day);
    format!("{y:04}-{m:02}-{d:02}")
}
pub fn short(day: i64) -> String {
    let (_, m, d) = ymd(day);
    format!("{d} {}", MONTHS[(m - 1) as usize])
}
pub fn hm(t: i64) -> String {
    let s = t.rem_euclid(DAY);
    format!("{:02}:{:02}", s / 3600, s / 60 % 60)
}
pub fn hms(t: i64) -> String {
    format!("{}:{:02}", hm(t), t.rem_euclid(60))
}

/// Dates as Kotak writes them: 2026-12-29, 22-Jan-2025, 28 Jul, 2026, 2025/01/22.
pub fn parse_day(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split(['-', ' ', ',', '/']).filter(|x| !x.is_empty()).collect();
    let [a, b, c] = p[..] else { return None };
    let month = |s: &str| -> Option<i64> {
        s.parse().ok().or_else(|| {
            MONTHS.iter().position(|m| s.len() >= 3 && s[..3].eq_ignore_ascii_case(m)).map(|i| i as i64 + 1)
        })
    };
    let (y, m, d) = if a.len() == 4 { (a, b, c) } else { (c, b, a) };
    let (y, m, d) = (y.parse::<i64>().ok()?, month(m)?, d.parse::<i64>().ok()?);
    ((1990..2200).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)).then(|| from_ymd(y, m, d))
}
pub fn parse_clock(s: &str) -> Option<i64> {
    let mut p = s.split(':').map(|x| x.get(..2).unwrap_or(x).parse::<i64>().ok());
    Some(p.next()?? * 3600 + p.next()?? * 60 + p.next().flatten().unwrap_or(0))
}
/// "22-Jan-2025 14:28:01", "2026-08-20T09:15:00+0530".
pub fn parse(s: &str) -> Option<i64> {
    let s = s.trim();
    let at = s.find('T').filter(|i| *i == 10).or_else(|| s.rfind(' '))?;
    Some(parse_day(&s[..at])? * DAY + parse_clock(&s[at + 1..])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates() {
        let d = from_ymd(2026, 12, 29);
        assert_eq!(ymd(d), (2026, 12, 29));
        assert_eq!(weekday(d), 1);
        for s in ["2026-12-29", "29-Dec-2026", "29 Dec, 2026", "2026/12/29", "29-DEC-2026"] {
            assert_eq!(parse_day(s), Some(d), "{s}");
        }
        assert_eq!(parse("2026-12-29T09:15:00+0530"), Some(d * DAY + OPEN));
        assert_eq!(parse("29-Dec-2026 15:30:00"), Some(d * DAY + CLOSE));
        assert_eq!(parse("NA"), None);
        assert_eq!(parse_day("--"), None);
    }
}
