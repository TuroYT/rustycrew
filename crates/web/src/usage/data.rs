//! What the usage screen computes: days, ranges, series, totals and how numbers read.
//!
//! Nothing here touches the browser, so all of it is tested on the host.

use rustycrew_proto::{Millis, TokenUsage, UsageRow};
use std::collections::BTreeMap;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY_MS: i64 = 24 * HOUR;

/// A calendar day, counted from 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(pub i64);

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Day {
    /// `2026-12-23`. Anything that is not a real date is refused.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        let shaped = bytes.len() == 10
            && bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
        if !shaped {
            return None;
        }
        let year: i64 = text[..4].parse().ok()?;
        let month: i64 = text[5..7].parse().ok()?;
        let day: i64 = text[8..].parse().ok()?;
        ((1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day))
            .then(|| Self(days_from_civil(year, month, day)))
    }

    /// The day an instant falls on, for a clock `offset_minutes` east of UTC.
    pub fn of(at: Millis, offset_minutes: i32) -> Self {
        let local = at.saturating_add(i64::from(offset_minutes) * MINUTE);
        Self(local.div_euclid(DAY_MS))
    }

    /// The first instant of the day.
    pub fn start(self, offset_minutes: i32) -> Millis {
        self.0
            .saturating_mul(DAY_MS)
            .saturating_sub(i64::from(offset_minutes) * MINUTE)
    }

    pub fn minus(self, days: i64) -> Self {
        Self(self.0.saturating_sub(days))
    }

    /// 0 is Monday.
    pub fn weekday(self) -> usize {
        // 1970-01-01 was a Thursday.
        (self.0 + 3).rem_euclid(7) as usize
    }

    /// `23 Dec`
    pub fn short(self) -> String {
        let (_, month, day) = civil_from_days(self.0);
        format!("{day} {}", MONTHS[month as usize - 1])
    }

    /// `Wed 23 Dec 2026`
    pub fn long(self) -> String {
        let (year, month, day) = civil_from_days(self.0);
        format!(
            "{} {day} {} {year}",
            WEEKDAYS[self.weekday()],
            MONTHS[month as usize - 1]
        )
    }

    /// `2026-12-23`
    #[cfg(test)]
    pub fn text(self) -> String {
        let (year, month, day) = civil_from_days(self.0);
        format!("{year:04}-{month:02}-{day:02}")
    }
}

// Howard Hinnant's civil calendar algorithms.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Day,
    Week,
    Month,
    Quarter,
}

impl Range {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::Quarter];

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::Month => "30 days",
            Self::Quarter => "90 days",
        }
    }

    fn days(self) -> i64 {
        match self {
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
        }
    }

    /// Where to start counting. Day ranges start at midnight of the first day, so that
    /// each bar holds a whole day; 24 hours is the last 24 hours exactly.
    pub fn since(self, now: Millis, offset_minutes: i32) -> Millis {
        match self {
            Self::Day => now.saturating_sub(DAY_MS),
            other => Day::of(now, offset_minutes)
                .minus(other.days() - 1)
                .start(offset_minutes),
        }
    }

    /// Every day the range touches, oldest first.
    pub fn window(self, now: Millis, offset_minutes: i32) -> Vec<Day> {
        let first = Day::of(self.since(now, offset_minutes), offset_minutes);
        let last = Day::of(now, offset_minutes);
        (first.0..=last.0).map(Day).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Cost,
    Tokens,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Agent,
    Model,
}

/// Cost, or the tokens the agent read and wrote. Cached tokens are counted apart: they
/// are cheap and numerous, and would hide everything else.
pub fn value(usage: &TokenUsage, metric: Metric) -> f64 {
    match metric {
        Metric::Cost => usage
            .cost_usd
            .filter(|c| c.is_finite())
            .map_or(0.0, |c| c.max(0.0)),
        Metric::Tokens => (usage.input + usage.output) as f64,
    }
}

/// How many series get a colour of their own. The rest are summed as "Other".
pub const MAX_SERIES: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    pub total: f64,
    /// The sum of the smaller ones, drawn in a neutral colour.
    pub other: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub day: Day,
    /// One value per series.
    pub parts: Vec<f64>,
    pub total: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub series: Vec<Series>,
    pub bars: Vec<Bar>,
    pub max: f64,
}

/// Rows inside the window, with the day each belongs to. Rows with an unreadable or
/// out-of-range day are left out.
fn in_window<'a>(rows: &'a [UsageRow], days: &[Day]) -> impl Iterator<Item = (Day, &'a UsageRow)> {
    let (first, last) = (days.first().copied(), days.last().copied());
    rows.iter().filter_map(move |row| {
        let day = Day::parse(&row.day)?;
        (first? <= day && day <= last?).then_some((day, row))
    })
}

fn series_name(
    row: &UsageRow,
    group: Group,
    agent_name: &dyn Fn(&rustycrew_proto::AgentId) -> String,
) -> String {
    match group {
        Group::Agent => agent_name(&row.agent),
        Group::Model if row.model.trim().is_empty() => "Unknown model".to_owned(),
        Group::Model => row.model.clone(),
    }
}

pub fn chart(
    rows: &[UsageRow],
    days: &[Day],
    metric: Metric,
    group: Group,
    agent_name: &dyn Fn(&rustycrew_proto::AgentId) -> String,
) -> Chart {
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    let mut cells: BTreeMap<(Day, String), f64> = BTreeMap::new();
    for (day, row) in in_window(rows, days) {
        let amount = value(&row.usage, metric);
        let name = series_name(row, group, agent_name);
        *totals.entry(name.clone()).or_default() += amount;
        *cells.entry((day, name)).or_default() += amount;
    }
    let mut ranked: Vec<(String, f64)> = totals.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let kept: Vec<String> = ranked
        .iter()
        .take(MAX_SERIES)
        .map(|(name, _)| name.clone())
        .collect();
    let rest: f64 = ranked.iter().skip(MAX_SERIES).map(|(_, total)| total).sum();
    let mut series: Vec<Series> = ranked
        .iter()
        .take(MAX_SERIES)
        .map(|(name, total)| Series {
            name: name.clone(),
            total: *total,
            other: false,
        })
        .collect();
    let has_other = ranked.len() > MAX_SERIES;
    if has_other {
        series.push(Series {
            name: "Other".into(),
            total: rest,
            other: true,
        });
    }
    let bars: Vec<Bar> = days
        .iter()
        .map(|&day| {
            let mut parts = vec![0.0; series.len()];
            for ((cell_day, name), amount) in cells.range((day, String::new())..) {
                if *cell_day != day {
                    break;
                }
                match kept.iter().position(|kept| kept == name) {
                    Some(at) => parts[at] += amount,
                    None if has_other => *parts.last_mut().unwrap_or(&mut 0.0) += amount,
                    None => {}
                }
            }
            let total = parts.iter().sum();
            Bar { day, parts, total }
        })
        .collect();
    let max = bars.iter().map(|bar| bar.total).fold(0.0, f64::max);
    Chart { series, bars, max }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    /// `None` when no agent reported a cost, which is not the same as zero.
    pub cost: Option<f64>,
    /// Some turns have no cost, so the total leaves them out.
    pub cost_partial: bool,
    pub tokens: TokenUsage,
    pub turns: u64,
}

pub fn totals(rows: &[UsageRow], days: &[Day]) -> Totals {
    let mut sum = Totals::default();
    let mut costed = 0u64;
    let mut counted = 0u64;
    for (_, row) in in_window(rows, days) {
        counted += 1;
        sum.turns += u64::from(row.turns);
        let mut usage = row.usage;
        usage.cost_usd = None;
        sum.tokens.add(&usage);
        if row.usage.cost_usd.is_some_and(f64::is_finite) {
            costed += 1;
            sum.cost = Some(sum.cost.unwrap_or(0.0) + value(&row.usage, Metric::Cost));
        }
    }
    sum.cost_partial = costed > 0 && costed < counted;
    sum
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub agent: rustycrew_proto::AgentId,
    pub model: String,
    pub turns: u64,
    pub usage: TokenUsage,
}

/// One line per agent and model, costliest first, then by tokens.
pub fn breakdown(rows: &[UsageRow], days: &[Day]) -> Vec<Line> {
    let mut lines: BTreeMap<(String, String), Line> = BTreeMap::new();
    for (_, row) in in_window(rows, days) {
        let line = lines
            .entry((row.agent.to_string(), row.model.clone()))
            .or_insert_with(|| Line {
                agent: row.agent.clone(),
                model: row.model.clone(),
                turns: 0,
                usage: TokenUsage::default(),
            });
        line.turns += u64::from(row.turns);
        line.usage.add(&row.usage);
    }
    let mut lines: Vec<Line> = lines.into_values().collect();
    lines.sort_by(|a, b| {
        let key = |line: &Line| {
            (
                value(&line.usage, Metric::Cost),
                value(&line.usage, Metric::Tokens),
            )
        };
        let (a_key, b_key) = (key(a), key(b));
        b_key
            .0
            .total_cmp(&a_key.0)
            .then(b_key.1.total_cmp(&a_key.1))
    });
    lines
}

/// A round top for the axis and the step between its lines.
pub fn axis(max: f64) -> (f64, f64) {
    if !max.is_finite() || max <= 0.0 {
        return (1.0, 0.25);
    }
    let raw = max / 4.0;
    let power = 10f64.powf(raw.log10().floor());
    let fraction = raw / power;
    let nice = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .find(|nice| fraction <= *nice)
        .unwrap_or(10.0);
    let step = nice * power;
    ((max / step).ceil() * step, step)
}

/// Every how many bars a label is written, so that labels never touch.
pub fn label_every(bars: usize) -> usize {
    bars.div_ceil(8).max(1)
}

/// `$0.00`, `<$0.01`, `$12.30`, `$1,234.50`.
pub fn money(amount: f64) -> String {
    if !amount.is_finite() || amount <= 0.0 {
        return "$0.00".to_owned();
    }
    if amount < 0.005 {
        return "<$0.01".to_owned();
    }
    let cents = (amount * 100.0).round() as u64;
    let (whole, fraction) = (cents / 100, cents % 100);
    let digits = whole.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("${grouped}.{fraction:02}")
}

/// `842`, `1.2k`, `12k`, `1.5M`, `2.3B`. Rounds half up, and never shows `1000k`.
pub fn compact(count: f64) -> String {
    if !count.is_finite() || count < 1.0 {
        return "0".to_owned();
    }
    let units = [(1e9, "B"), (1e6, "M"), (1e3, "k")];
    for (index, (size, suffix)) in units.iter().enumerate() {
        if count >= *size {
            let scaled = count / size;
            // Rounded before formatting, which alone would turn 9.95 into 9.9.
            let text = if scaled < 10.0 {
                format!("{:.1}", (scaled * 10.0).round() / 10.0)
            } else {
                format!("{:.0}", scaled.round())
            };
            if text.starts_with("1000") && index > 0 {
                return format!("1{}", units[index - 1].1);
            }
            return format!("{}{suffix}", text.trim_end_matches(".0"));
        }
    }
    format!("{count:.0}")
}

pub fn amount(value: f64, metric: Metric) -> String {
    match metric {
        Metric::Cost => money(value),
        Metric::Tokens => compact(value),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitState {
    /// Usage as last reported.
    Reported,
    /// The window ended after the report: the figure is old.
    Reset,
}

pub fn limit_state(resets_at: Option<Millis>, now: Millis) -> LimitState {
    match resets_at {
        Some(at) if at <= now => LimitState::Reset,
        _ => LimitState::Reported,
    }
}

/// 0 to 100, whatever nonsense the agent reported.
pub fn percent(used: f64) -> u32 {
    if used.is_nan() {
        0
    } else {
        (used.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::LimitWindow;

    const OFFSET_PARIS: i32 = 60;

    fn row(day: &str, agent: &str, model: &str, input: u64, cost: Option<f64>) -> UsageRow {
        UsageRow {
            day: day.into(),
            agent: agent.into(),
            model: model.into(),
            turns: 1,
            unpriced: false,
            usage: TokenUsage {
                input,
                output: 1,
                cache_read: 1000,
                cache_write: 0,
                cost_usd: cost,
            },
        }
    }

    fn name(id: &rustycrew_proto::AgentId) -> String {
        id.to_string()
    }

    #[test]
    fn days_round_trip_across_leap_years_and_eras() {
        for text in [
            "1970-01-01",
            "1999-12-31",
            "2000-02-29",
            "2024-02-29",
            "2026-12-23",
            "2100-03-01",
            "1969-12-31",
        ] {
            assert_eq!(Day::parse(text).unwrap().text(), text);
        }
        assert_eq!(Day::parse("1970-01-01"), Some(Day(0)));
        assert_eq!(Day::parse("1970-01-02"), Some(Day(1)));
        assert_eq!(Day::parse("1969-12-31"), Some(Day(-1)));
        assert_eq!(Day::parse("2026-12-23").unwrap().long(), "Wed 23 Dec 2026");
        assert_eq!(Day::parse("1970-01-01").unwrap().weekday(), 3, "a Thursday");
        assert_eq!(Day::parse("2026-12-21").unwrap().weekday(), 0, "a Monday");
        assert_eq!(Day::parse("2026-03-05").unwrap().short(), "5 Mar");
    }

    #[test]
    fn dates_that_do_not_exist_are_refused() {
        for bad in [
            "",
            "2026-1-1",
            "2026-13-01",
            "2026-00-10",
            "2026-02-29",
            "2100-02-29",
            "2026-04-31",
            "2026-12-32",
            "2026-12-00",
            "20261223",
            "2026/12/23",
            "2026-12-2é",
            "+026-12-23",
            "2026-12-23 ",
            "日本-12-23",
        ] {
            assert_eq!(Day::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_day_depends_on_the_clock_it_is_read_on() {
        // 23:30 UTC on the 22nd is already the 23rd in Paris, and 18:30 in New York.
        let at = Day::parse("2026-12-22").unwrap().start(0) + 23 * HOUR + 30 * MINUTE;
        assert_eq!(Day::of(at, 0).text(), "2026-12-22");
        assert_eq!(Day::of(at, OFFSET_PARIS).text(), "2026-12-23");
        assert_eq!(Day::of(at, -300).text(), "2026-12-22");
        let midnight = Day::parse("2026-12-23").unwrap();
        assert_eq!(
            Day::of(midnight.start(OFFSET_PARIS), OFFSET_PARIS),
            midnight
        );
        assert_eq!(
            Day::of(midnight.start(OFFSET_PARIS) - 1, OFFSET_PARIS),
            midnight.minus(1)
        );
        assert!(Day::of(i64::MAX, i32::MAX).0 > 0);
        assert!(Day::of(i64::MIN, i32::MIN).0 < 0);
    }

    #[test]
    fn ranges_hold_whole_days_except_the_last_24_hours() {
        let now = Day::parse("2026-12-23").unwrap().start(OFFSET_PARIS) + 15 * HOUR;
        let days = |range: Range| range.window(now, OFFSET_PARIS);
        assert_eq!(days(Range::Week).len(), 7);
        assert_eq!(days(Range::Month).len(), 30);
        assert_eq!(days(Range::Quarter).len(), 90);
        assert_eq!(days(Range::Week).last().unwrap().text(), "2026-12-23");
        assert_eq!(days(Range::Week).first().unwrap().text(), "2026-12-17");
        let day = days(Range::Day);
        assert_eq!(
            day.iter().map(|d| d.text()).collect::<Vec<_>>(),
            ["2026-12-22", "2026-12-23"]
        );
        let early = Day::parse("2026-12-23").unwrap().start(OFFSET_PARIS);
        assert_eq!(days(Range::Day).len(), 2);
        assert_eq!(
            Range::Day.window(early, OFFSET_PARIS).len(),
            2,
            "24 hours before midnight is yesterday"
        );
        assert_eq!(
            Range::Week.since(now, OFFSET_PARIS),
            Day::parse("2026-12-17").unwrap().start(OFFSET_PARIS)
        );
    }

    #[test]
    fn series_are_ranked_and_the_smallest_fold_into_other() {
        let days = [
            Day::parse("2026-12-22").unwrap(),
            Day::parse("2026-12-23").unwrap(),
        ];
        let mut rows = Vec::new();
        for (i, model) in ["a", "b", "c", "d", "e", "f", "g"].iter().enumerate() {
            rows.push(row(
                "2026-12-23",
                "claude",
                model,
                (10 - i) as u64 * 100,
                None,
            ));
        }
        rows.push(row("2026-12-22", "claude", "g", 50, None));
        let chart = chart(&rows, &days, Metric::Tokens, Group::Model, &name);
        let names: Vec<_> = chart.series.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c", "d", "e", "Other"]);
        assert!(chart.series[5].other);
        // f and g are the smallest: 501, and 401 today plus 51 yesterday.
        assert_eq!(chart.series[5].total, 501.0 + 401.0 + 51.0);
        assert_eq!(chart.bars[0].parts[5], 51.0);
        assert_eq!(chart.bars[1].parts[0], 1001.0);
        assert_eq!(chart.max, chart.bars[1].total);
        let sum: f64 = chart.series.iter().map(|s| s.total).sum();
        let bars: f64 = chart.bars.iter().map(|b| b.total).sum();
        assert_eq!(sum, bars, "nothing is lost when series are folded");
    }

    #[test]
    fn exactly_five_series_need_no_other() {
        let days = [Day::parse("2026-12-23").unwrap()];
        let rows: Vec<_> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|m| row("2026-12-23", "x", m, 1, None))
            .collect();
        let chart = chart(&rows, &days, Metric::Tokens, Group::Model, &name);
        assert_eq!(chart.series.len(), 5);
        assert!(chart.series.iter().all(|s| !s.other));
    }

    #[test]
    fn days_without_rows_stay_on_the_axis_and_stray_rows_are_ignored() {
        let days: Vec<Day> = (20..=23)
            .map(|d| Day::parse(&format!("2026-12-{d}")).unwrap())
            .collect();
        let rows = [
            row("2026-12-21", "claude", "m", 5, Some(1.5)),
            row("2026-12-19", "claude", "m", 99, Some(9.0)),
            row("2027-01-01", "claude", "m", 99, Some(9.0)),
            row("garbage", "claude", "m", 99, Some(9.0)),
        ];
        let chart = chart(&rows, &days, Metric::Cost, Group::Agent, &name);
        assert_eq!(chart.bars.len(), 4);
        assert_eq!(
            chart.bars.iter().map(|b| b.total).collect::<Vec<_>>(),
            [0.0, 1.5, 0.0, 0.0]
        );
        let none = super::chart(&[], &days, Metric::Cost, Group::Agent, &name);
        assert!(none.series.is_empty() && none.max == 0.0 && none.bars.len() == 4);
        assert!(
            super::chart(&rows, &[], Metric::Cost, Group::Agent, &name)
                .bars
                .is_empty()
        );
    }

    #[test]
    fn an_unknown_cost_is_not_zero_and_nonsense_costs_are_ignored() {
        let days = [Day::parse("2026-12-23").unwrap()];
        assert_eq!(
            totals(&[row("2026-12-23", "a", "m", 1, None)], &days).cost,
            None
        );
        let mixed = [
            row("2026-12-23", "a", "m", 1, Some(2.0)),
            row("2026-12-23", "a", "n", 1, None),
        ];
        let t = totals(&mixed, &days);
        assert_eq!((t.cost, t.cost_partial, t.turns), (Some(2.0), true, 2));
        assert_eq!(t.tokens.cache_read, 2000);
        assert_eq!(t.tokens.cost_usd, None);
        let odd = [
            row("2026-12-23", "a", "m", 1, Some(f64::NAN)),
            row("2026-12-23", "a", "m", 1, Some(-3.0)),
        ];
        assert_eq!(value(&odd[0].usage, Metric::Cost), 0.0);
        assert_eq!(value(&odd[1].usage, Metric::Cost), 0.0);
        assert_eq!(totals(&odd, &days).cost, Some(0.0));
    }

    #[test]
    fn the_breakdown_lists_the_costliest_first() {
        let days = [
            Day::parse("2026-12-22").unwrap(),
            Day::parse("2026-12-23").unwrap(),
        ];
        let rows = [
            row("2026-12-22", "a", "cheap", 100, Some(0.1)),
            row("2026-12-23", "a", "cheap", 100, Some(0.1)),
            row("2026-12-23", "b", "dear", 1, Some(5.0)),
            row("2026-12-23", "c", "free", 900, None),
        ];
        let lines = breakdown(&rows, &days);
        let order: Vec<_> = lines.iter().map(|l| l.model.as_str()).collect();
        assert_eq!(order, ["dear", "cheap", "free"]);
        assert_eq!((lines[1].turns, lines[1].usage.input), (2, 200));
    }

    #[test]
    fn the_axis_tops_off_at_a_round_number() {
        for (max, top, step) in [
            (0.37, 0.4, 0.1),
            (1.0, 1.0, 0.25),
            (3.0, 3.0, 1.0),
            (12.0, 15.0, 5.0),
            (1_234_567.0, 1_500_000.0, 500_000.0),
        ] {
            let (got_top, got_step) = axis(max);
            assert!(
                (got_top - top).abs() < 1e-9 * top.max(1.0),
                "{max}: {got_top}"
            );
            assert!(
                (got_step - step).abs() < 1e-9 * step.max(1.0),
                "{max}: {got_step}"
            );
            assert!(got_top >= max);
        }
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(axis(bad), (1.0, 0.25));
        }
        let (top, step) = axis(1e-9);
        assert!(top >= 1e-9 && step > 0.0);
    }

    #[test]
    fn labels_thin_out_before_they_touch() {
        assert_eq!([0, 1, 8, 9, 30, 90].map(label_every), [1, 1, 1, 2, 4, 12]);
    }

    #[test]
    fn money_reads_like_money() {
        for (amount, text) in [
            (0.0, "$0.00"),
            (-1.0, "$0.00"),
            (f64::NAN, "$0.00"),
            (0.004, "<$0.01"),
            (0.005, "$0.01"),
            (0.014, "$0.01"),
            (1.0, "$1.00"),
            (12.3, "$12.30"),
            (999.994, "$999.99"),
            (999.995, "$1,000.00"),
            (1234.5, "$1,234.50"),
            (1_234_567.891, "$1,234,567.89"),
        ] {
            assert_eq!(money(amount), text, "{amount}");
        }
    }

    #[test]
    fn counts_never_show_a_thousand_of_the_next_unit() {
        for (count, text) in [
            (0.0, "0"),
            (0.4, "0"),
            (1.0, "1"),
            (842.0, "842"),
            (999.0, "999"),
            (1000.0, "1k"),
            (1234.0, "1.2k"),
            (9949.0, "9.9k"),
            (9950.0, "10k"),
            (12_345.0, "12k"),
            (999_499.0, "999k"),
            (999_500.0, "1M"),
            (1_500_000.0, "1.5M"),
            (999_999_999.0, "1B"),
            (2.3e9, "2.3B"),
            (f64::NAN, "0"),
        ] {
            assert_eq!(compact(count), text, "{count}");
        }
    }

    #[test]
    fn limits_that_have_reset_say_so() {
        let limit = |resets_at| LimitWindow {
            agent: "a".into(),
            label: "5 hours".into(),
            used: 0.5,
            resets_at,
            updated_at: 0,
            window_ms: None,
        };
        assert_eq!(limit_state(limit(None).resets_at, 10), LimitState::Reported);
        assert_eq!(
            limit_state(limit(Some(11)).resets_at, 10),
            LimitState::Reported
        );
        assert_eq!(
            limit_state(limit(Some(10)).resets_at, 10),
            LimitState::Reset
        );
        assert_eq!(
            [-1.0, 0.0, 0.424, 0.425, 1.0, 7.0].map(percent),
            [0, 0, 42, 43, 100, 100]
        );
        assert_eq!(percent(f64::NAN), 0);
    }
}
