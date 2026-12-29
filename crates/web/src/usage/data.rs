//! What the usage screen computes: days, ranges, series, totals and how numbers read.
//!
//! Nothing here touches the browser, so all of it is tested on the host.

use crate::prefs::UsagePeriod;
use rustycrew_i18n::{Text, t, text};
use rustycrew_proto::{Millis, TokenUsage, UsageBucket, UsageRow};
use std::collections::BTreeMap;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY_MS: i64 = 24 * HOUR;

/// A calendar day, counted from 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(pub i64);

const MONTHS: [Text; 12] = [
    text!("Jan", "janv."),
    text!("Feb", "févr."),
    text!("Mar", "mars"),
    text!("Apr", "avr."),
    text!("May", "mai"),
    text!("Jun", "juin"),
    text!("Jul", "juil."),
    text!("Aug", "août"),
    text!("Sep", "sept."),
    text!("Oct", "oct."),
    text!("Nov", "nov."),
    text!("Dec", "déc."),
];
const WEEKDAYS: [Text; 7] = [
    text!("Mon", "lun."),
    text!("Tue", "mar."),
    text!("Wed", "mer."),
    text!("Thu", "jeu."),
    text!("Fri", "ven."),
    text!("Sat", "sam."),
    text!("Sun", "dim."),
];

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

    pub fn monday(self) -> Self {
        self.minus(self.weekday() as i64)
    }

    pub fn first_of_month(self) -> Self {
        let (_, _, day) = civil_from_days(self.0);
        self.minus(day - 1)
    }

    /// `23 Dec`
    pub fn short(self) -> String {
        let (_, month, day) = civil_from_days(self.0);
        format!("{day} {}", MONTHS[month as usize - 1].get())
    }

    /// `Wed 23 Dec 2026`
    pub fn long(self) -> String {
        let (year, month, day) = civil_from_days(self.0);
        format!(
            "{} {day} {} {year}",
            WEEKDAYS[self.weekday()].get(),
            MONTHS[month as usize - 1].get()
        )
    }

    /// `2026-12-23`
    #[cfg(test)]
    pub fn text(self) -> String {
        let (year, month, day) = civil_from_days(self.0);
        format!("{year:04}-{month:02}-{day:02}")
    }
}

/// One bar of a chart: a day, or an hour of a day for the last 24 hours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    Day(Day),
    Hour(Day, u8),
    /// The week that begins on this Monday.
    Week(Day),
    /// The month that begins on this day.
    Month(Day),
}

/// Over more days than this, a bar is a week.
const MOST_DAILY: i64 = 90;
/// Over more days than this, a bar is a month.
const MOST_WEEKLY: i64 = 2 * 366;

impl Slot {
    /// `2026-12-23` or `2026-12-23T14`, as the server writes the rows. Anything else, or a
    /// date that does not exist, is refused.
    pub fn parse(text: &str) -> Option<Self> {
        match text.len() {
            10 => Day::parse(text).map(Self::Day),
            13 => {
                let (day, hour) = text.split_once('T')?;
                let digits = hour.len() == 2 && hour.bytes().all(|b| b.is_ascii_digit());
                let hour: u8 = digits.then(|| hour.parse().ok()).flatten()?;
                (hour < 24).then_some(())?;
                Day::parse(day).map(|day| Self::Hour(day, hour))
            }
            _ => None,
        }
    }

    /// The hour an instant falls in, for a clock `offset_minutes` east of UTC.
    pub fn hour_of(at: Millis, offset_minutes: i32) -> Self {
        let local = at.saturating_add(i64::from(offset_minutes) * MINUTE);
        let hours = local.div_euclid(HOUR);
        Self::Hour(Day(hours.div_euclid(24)), hours.rem_euclid(24) as u8)
    }

    /// Every hour from `first` to `last`, as slots. Empty when `last` is before `first`.
    fn hours(first: Self, last: Self) -> Vec<Self> {
        let count = |slot: Self| match slot {
            Self::Hour(Day(day), hour) => day.saturating_mul(24).saturating_add(i64::from(hour)),
            Self::Day(Day(day)) | Self::Week(Day(day)) | Self::Month(Day(day)) => {
                day.saturating_mul(24)
            }
        };
        (count(first)..=count(last))
            .map(|hours| Self::Hour(Day(hours.div_euclid(24)), hours.rem_euclid(24) as u8))
            .collect()
    }

    /// The bar of this kind that holds a day.
    fn holding(self, day: Day) -> Self {
        match self {
            Self::Week(_) => Self::Week(day.monday()),
            Self::Month(_) => Self::Month(day.first_of_month()),
            _ => Self::Day(day),
        }
    }

    /// `23 Dec`, or `14:00`.
    pub fn short(self) -> String {
        match self {
            Self::Day(day) => day.short(),
            Self::Hour(_, hour) => format!("{hour:02}:00"),
            Self::Week(monday) => monday.short(),
            Self::Month(first) => {
                let (year, month, _) = civil_from_days(first.0);
                format!("{} {:02}", MONTHS[month as usize - 1].get(), year % 100)
            }
        }
    }

    /// `Wed 23 Dec 2026`, or `Wed 23 Dec, 14:00`.
    pub fn long(self) -> String {
        match self {
            Self::Day(day) => day.long(),
            Self::Week(monday) => t!(
                format!("Week of {}", monday.long()),
                format!("Semaine du {}", monday.long())
            ),
            Self::Month(first) => {
                let (year, month, _) = civil_from_days(first.0);
                format!("{} {year}", MONTHS[month as usize - 1].get())
            }
            Self::Hour(day, hour) => {
                let (_, month, number) = civil_from_days(day.0);
                format!(
                    "{} {number} {}, {hour:02}:00",
                    WEEKDAYS[day.weekday()].get(),
                    MONTHS[month as usize - 1].get()
                )
            }
        }
    }

    #[cfg(test)]
    pub fn text(self) -> String {
        match self {
            Self::Day(day) => day.text(),
            Self::Hour(day, hour) => format!("{}T{hour:02}", day.text()),
            Self::Week(day) => format!("W{}", day.text()),
            Self::Month(day) => format!("M{}", day.text()),
        }
    }
}

impl From<Day> for Slot {
    fn from(day: Day) -> Self {
        Self::Day(day)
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
    All,
}

impl Range {
    pub const ALL: [Self; 5] = [Self::Day, Self::Week, Self::Month, Self::Quarter, Self::All];

    pub fn of(period: UsagePeriod) -> Self {
        match period {
            UsagePeriod::Day => Self::Day,
            UsagePeriod::Week => Self::Week,
            UsagePeriod::Month => Self::Month,
            UsagePeriod::Quarter => Self::Quarter,
            UsagePeriod::All => Self::All,
        }
    }

    pub fn period(self) -> UsagePeriod {
        match self {
            Self::Day => UsagePeriod::Day,
            Self::Week => UsagePeriod::Week,
            Self::Month => UsagePeriod::Month,
            Self::Quarter => UsagePeriod::Quarter,
            Self::All => UsagePeriod::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => t!("Past 24h", "24 h"),
            Self::Week => t!("7 days", "7 jours"),
            Self::Month => t!("30 days", "30 jours"),
            Self::Quarter => t!("90 days", "90 jours"),
            Self::All => t!("All time", "Tout"),
        }
    }

    fn days(self) -> i64 {
        match self {
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
            // As many as there are: the server is asked from the beginning.
            Self::All => 1,
        }
    }

    /// Where to start counting. Day ranges start at midnight of the first day, so that
    /// each bar holds a whole day; 24 hours is the last 24 hours exactly.
    pub fn since(self, now: Millis, offset_minutes: i32) -> Millis {
        match self {
            Self::Day => now.saturating_sub(DAY_MS),
            Self::All => 0,
            other => Day::of(now, offset_minutes)
                .minus(other.days() - 1)
                .start(offset_minutes),
        }
    }

    /// How finely the server cuts the rows for this range.
    pub fn bucket(self) -> UsageBucket {
        match self {
            Self::Day => UsageBucket::Hour,
            _ => UsageBucket::Day,
        }
    }

    /// Every bar the range touches, oldest first: hours for the last 24 hours, else days.
    pub fn window(self, now: Millis, offset_minutes: i32) -> Vec<Slot> {
        let since = self.since(now, offset_minutes);
        if self == Self::Day {
            return Slot::hours(
                Slot::hour_of(since, offset_minutes),
                Slot::hour_of(now, offset_minutes),
            );
        }
        let first = Day::of(since, offset_minutes);
        let last = Day::of(now, offset_minutes);
        (first.0..=last.0).map(|day| Slot::Day(Day(day))).collect()
    }

    /// The bars for what the server answered. All of time begins with the first day that
    /// has something, and is cut into weeks or months when days would be too many.
    pub fn slots(self, rows: &[UsageRow], now: Millis, offset_minutes: i32) -> Vec<Slot> {
        if self != Self::All {
            return self.window(now, offset_minutes);
        }
        let last = Day::of(now, offset_minutes);
        let days = rows.iter().filter_map(|row| Day::parse(&row.day));
        let first = days.min().map_or(last, |first| first.min(last));
        let span = last.0 - first.0 + 1;
        let kind = if span > MOST_WEEKLY {
            Slot::Month(first)
        } else if span > MOST_DAILY {
            Slot::Week(first)
        } else {
            Slot::Day(first)
        };
        let mut slots: Vec<Slot> = (first.0..=last.0)
            .map(|day| kind.holding(Day(day)))
            .collect();
        slots.dedup();
        slots
    }
}

/// `Hourly`, `Daily`, `Weekly` or `Monthly`, to name the chart, and what one bar holds.
pub fn bar_words(slots: &[Slot]) -> (&'static str, &'static str) {
    match slots.first() {
        Some(Slot::Hour(..)) => (t!("Hourly", "par heure"), t!("Hour", "Heure")),
        Some(Slot::Week(_)) => (t!("Weekly", "par semaine"), t!("Week", "Semaine")),
        Some(Slot::Month(_)) => (t!("Monthly", "par mois"), t!("Month", "Mois")),
        _ => (t!("Daily", "par jour"), t!("Day", "Jour")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Cost,
    Tokens,
}

/// Cost, or every token the agent processed, cached ones included.
pub fn value(usage: &TokenUsage, metric: Metric) -> f64 {
    match metric {
        Metric::Cost => usage
            .cost_usd
            .filter(|c| c.is_finite())
            .map_or(0.0, |c| c.max(0.0)),
        Metric::Tokens => usage.total() as f64,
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
    pub slot: Slot,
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
fn in_window<'a>(
    rows: &'a [UsageRow],
    slots: &[Slot],
) -> impl Iterator<Item = (Slot, &'a UsageRow)> {
    let (first, last) = (slots.first().copied(), slots.last().copied());
    rows.iter().filter_map(move |row| {
        let slot = match (first?, Slot::parse(&row.day)?) {
            (kind @ (Slot::Week(_) | Slot::Month(_)), Slot::Day(day)) => kind.holding(day),
            (_, slot) => slot,
        };
        (first? <= slot && slot <= last?).then_some((slot, row))
    })
}

pub fn chart(
    rows: &[UsageRow],
    days: &[Slot],
    metric: Metric,
    agent_name: &dyn Fn(&rustycrew_proto::AgentId) -> String,
) -> Chart {
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    let mut cells: BTreeMap<(Slot, String), f64> = BTreeMap::new();
    for (slot, row) in in_window(rows, days) {
        let amount = value(&row.usage, metric);
        let name = agent_name(&row.agent);
        *totals.entry(name.clone()).or_default() += amount;
        *cells.entry((slot, name)).or_default() += amount;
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
            name: t!("Other", "Autres").into(),
            total: rest,
            other: true,
        });
    }
    let bars: Vec<Bar> = days
        .iter()
        .map(|&slot| {
            let mut parts = vec![0.0; series.len()];
            for ((cell_slot, name), amount) in cells.range((slot, String::new())..) {
                if *cell_slot != slot {
                    break;
                }
                match kept.iter().position(|kept| kept == name) {
                    Some(at) => parts[at] += amount,
                    None if has_other => *parts.last_mut().unwrap_or(&mut 0.0) += amount,
                    None => {}
                }
            }
            let total = parts.iter().sum();
            Bar { slot, parts, total }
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

impl Totals {
    /// Everything the agents processed, cached tokens included.
    pub fn processed(&self) -> u64 {
        self.tokens.total()
    }

    /// Input that had to be read fresh: not served from the cache.
    pub fn uncached(&self) -> u64 {
        self.tokens.input + self.tokens.cache_write
    }

    /// The part of the input that the cache served, from 0 to 100, or `None` without input.
    pub fn cache_share(&self) -> Option<u32> {
        let input = self.uncached() + self.tokens.cache_read;
        (input > 0).then(|| (self.tokens.cache_read as f64 / input as f64 * 100.0).round() as u32)
    }
}

pub fn totals(rows: &[UsageRow], days: &[Slot]) -> Totals {
    let mut sum = Totals::default();
    let mut costed = 0u64;
    let mut counted = 0u64;
    let mut unpriced = false;
    for (_, row) in in_window(rows, days) {
        counted += 1;
        unpriced |= row.unpriced;
        sum.turns += u64::from(row.turns);
        let mut usage = row.usage;
        usage.cost_usd = None;
        sum.tokens.add(&usage);
        if row.usage.cost_usd.is_some_and(f64::is_finite) {
            costed += 1;
            sum.cost = Some(sum.cost.unwrap_or(0.0) + value(&row.usage, Metric::Cost));
        }
    }
    sum.cost_partial = unpriced || (costed > 0 && costed < counted);
    sum
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub agent: rustycrew_proto::AgentId,
    pub model: String,
    pub turns: u64,
    pub usage: TokenUsage,
    /// Some of its turns reported no cost, so `usage.cost_usd` is too low or missing.
    pub unpriced: bool,
}

/// Costliest first, then by tokens, then by name, so the order never jumps.
fn rank_lines(lines: &mut [Line], metric: Metric) {
    lines.sort_by(|a, b| {
        let key = |line: &Line| match metric {
            Metric::Cost => (
                value(&line.usage, Metric::Cost),
                value(&line.usage, Metric::Tokens),
            ),
            Metric::Tokens => (
                value(&line.usage, Metric::Tokens),
                value(&line.usage, Metric::Cost),
            ),
        };
        let (a_key, b_key) = (key(a), key(b));
        b_key
            .0
            .total_cmp(&a_key.0)
            .then(b_key.1.total_cmp(&a_key.1))
            .then_with(|| {
                (a.agent.as_str(), a.model.as_str()).cmp(&(b.agent.as_str(), b.model.as_str()))
            })
    });
}

/// One line per agent and model, the biggest by `metric` first.
pub fn breakdown(rows: &[UsageRow], days: &[Slot], metric: Metric) -> Vec<Line> {
    let mut lines: BTreeMap<(String, String), Line> = BTreeMap::new();
    for (_, row) in in_window(rows, days) {
        let line = lines
            .entry((row.agent.to_string(), row.model.clone()))
            .or_insert_with(|| Line {
                agent: row.agent.clone(),
                model: row.model.clone(),
                turns: 0,
                usage: TokenUsage::default(),
                unpriced: false,
            });
        line.turns += u64::from(row.turns);
        line.unpriced |= row.unpriced || (row.usage.cost_usd.is_none() && row.usage.total() > 0);
        line.usage.add(&row.usage);
    }
    let mut lines: Vec<Line> = lines.into_values().collect();
    rank_lines(&mut lines, metric);
    lines
}

/// One agent's part of the whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub agent: rustycrew_proto::AgentId,
    pub cost: Option<f64>,
    pub tokens: u64,
    /// From 0 to 1, of the cost or of the tokens, as asked for.
    pub fraction: f64,
}

/// What each agent used, the biggest by `metric` first, with its share of the total.
pub fn shares(rows: &[UsageRow], days: &[Slot], metric: Metric) -> Vec<Share> {
    let mut by_agent: BTreeMap<String, Share> = BTreeMap::new();
    for (_, row) in in_window(rows, days) {
        let share = by_agent
            .entry(row.agent.to_string())
            .or_insert_with(|| Share {
                agent: row.agent.clone(),
                cost: None,
                tokens: 0,
                fraction: 0.0,
            });
        share.tokens += row.usage.total();
        if row.usage.cost_usd.is_some_and(f64::is_finite) {
            share.cost = Some(share.cost.unwrap_or(0.0) + value(&row.usage, Metric::Cost));
        }
    }
    let mut shares: Vec<Share> = by_agent.into_values().collect();
    let amount = |share: &Share| match metric {
        Metric::Cost => share.cost.unwrap_or(0.0),
        Metric::Tokens => share.tokens as f64,
    };
    let total: f64 = shares.iter().map(amount).sum();
    for share in &mut shares {
        share.fraction = if total > 0.0 {
            amount(share) / total
        } else {
            0.0
        };
    }
    shares.sort_by(|a, b| {
        amount(b)
            .total_cmp(&amount(a))
            .then_with(|| a.agent.as_str().cmp(b.agent.as_str()))
    });
    shares
}

/// A day or an hour, for the table of time.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeLine {
    pub slot: Slot,
    pub cost: Option<f64>,
    pub tokens: u64,
    pub unpriced: bool,
}

/// One line per bar of the window, the latest first, empty ones included.
pub fn time_lines(rows: &[UsageRow], slots: &[Slot]) -> Vec<TimeLine> {
    let mut lines: Vec<TimeLine> = slots
        .iter()
        .map(|&slot| TimeLine {
            slot,
            cost: None,
            tokens: 0,
            unpriced: false,
        })
        .collect();
    for (slot, row) in in_window(rows, slots) {
        let Ok(at) = lines.binary_search_by_key(&slot, |line| line.slot) else {
            continue;
        };
        let line = &mut lines[at];
        line.tokens += row.usage.total();
        line.unpriced |= row.unpriced;
        if row.usage.cost_usd.is_some_and(f64::is_finite) {
            line.cost = Some(line.cost.unwrap_or(0.0) + value(&row.usage, Metric::Cost));
        }
    }
    lines.reverse();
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

/// How full the bar of a limit is: with what is used, or with what is left.
pub fn bar_percent(used: f64, show_used: bool) -> u32 {
    let used = percent(used);
    if show_used { used } else { 100 - used }
}

/// The part of the window still ahead, from 0 to 1. `None` when the reset time or the length
/// of the window is unknown.
pub fn window_left(resets_at: Option<Millis>, window_ms: Option<i64>, now: Millis) -> Option<f64> {
    let (at, length) = (resets_at?, window_ms.filter(|length| *length > 0)?);
    Some((at.saturating_sub(now) as f64 / length as f64).clamp(0.0, 1.0))
}

/// Where the line "even spending would be here" stands on the bar, from 0 to 100.
pub fn pace_percent(left: f64, show_used: bool) -> u32 {
    let left = left.clamp(0.0, 1.0);
    let at = if show_used { 1.0 - left } else { left };
    (at * 100.0).round() as u32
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

    fn slot(text: &str) -> Slot {
        Slot::parse(text).unwrap()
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
        assert_eq!(
            Range::Week.since(now, OFFSET_PARIS),
            Day::parse("2026-12-17").unwrap().start(OFFSET_PARIS)
        );
        assert_eq!(Range::Week.bucket(), UsageBucket::Day);
        assert_eq!(Range::Day.bucket(), UsageBucket::Hour);
    }

    #[test]
    fn the_last_24_hours_are_cut_by_the_hour() {
        // 15:00 in Paris. 24 hours earlier is 15:00 yesterday: both ends are listed.
        let now = Day::parse("2026-12-23").unwrap().start(OFFSET_PARIS) + 15 * HOUR;
        let hours = Range::Day.window(now, OFFSET_PARIS);
        assert_eq!(hours.len(), 25);
        assert_eq!(hours[0].text(), "2026-12-22T15");
        assert_eq!(hours[24].text(), "2026-12-23T15");
        assert!(hours.windows(2).all(|pair| pair[0] < pair[1]));
        // Half past: the hour of the first instant still counts.
        let half = now + 30 * MINUTE;
        assert_eq!(
            Range::Day.window(half, OFFSET_PARIS)[0].text(),
            "2026-12-22T15"
        );
        // Just after midnight, the window reaches back into the day before.
        let early = Day::parse("2026-12-23").unwrap().start(OFFSET_PARIS);
        let hours = Range::Day.window(early, OFFSET_PARIS);
        assert_eq!(hours[0].text(), "2026-12-22T00");
        assert_eq!(hours.last().unwrap().text(), "2026-12-23T00");
        // Clocks far from UTC, on both sides of the date line, never panic or loop.
        for offset in [-720, -300, 0, 330, 840] {
            let hours = Range::Day.window(now, offset);
            assert!((24..=25).contains(&hours.len()), "{offset}");
        }
    }

    #[test]
    fn slots_read_days_and_hours_and_refuse_the_rest() {
        assert_eq!(slot("2026-12-23").text(), "2026-12-23");
        assert_eq!(slot("2026-12-23T07").text(), "2026-12-23T07");
        assert!(slot("2026-12-23") < slot("2026-12-23T00"));
        assert!(slot("2026-12-23T07") < slot("2026-12-23T08"));
        assert!(slot("2026-12-23T23") < slot("2026-12-24T00"));
        for bad in [
            "",
            "2026-12-23T",
            "2026-12-23T7",
            "2026-12-23T24",
            "2026-12-23T99",
            "2026-12-23T07:00",
            "2026-02-30T07",
            "2026-12-23 07",
            "2026-12-23t07",
            "2026-12-23T0é",
            "2026-12-23T+7",
        ] {
            assert_eq!(Slot::parse(bad), None, "{bad:?}");
        }
        assert_eq!(slot("2026-12-23T07").short(), "07:00");
        assert_eq!(slot("2026-12-23T07").long(), "Wed 23 Dec, 07:00");
        assert_eq!(slot("2026-12-23").short(), "23 Dec");
    }

    #[test]
    fn an_hourly_window_ignores_daily_rows_and_the_other_way_round() {
        let hours = [slot("2026-12-23T07"), slot("2026-12-23T08")];
        let rows = [
            row("2026-12-23T07", "a", "m", 10, None),
            row("2026-12-23T09", "a", "m", 99, None),
            row("2026-12-23", "a", "m", 99, None),
        ];
        assert_eq!(totals(&rows, &hours).turns, 1);
        let days = [slot("2026-12-23")];
        assert_eq!(totals(&rows, &days).turns, 1);
        assert_eq!(totals(&rows, &[]).turns, 0);
    }

    #[test]
    fn series_are_ranked_and_the_smallest_fold_into_other() {
        let days = [slot("2026-12-22"), slot("2026-12-23")];
        let mut rows = Vec::new();
        for (i, model) in ["a", "b", "c", "d", "e", "f", "g"].iter().enumerate() {
            rows.push(row("2026-12-23", model, "m", (10 - i) as u64 * 100, None));
        }
        rows.push(row("2026-12-22", "g", "m", 50, None));
        let chart = chart(&rows, &days, Metric::Tokens, &name);
        let names: Vec<_> = chart.series.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["g", "a", "b", "c", "d", "Other"]);
        assert!(chart.series[5].other);
        // Each row counts its 1000 cached tokens and the 1 it wrote, so g leads with its
        // two days (1401 and 1051), and e and f are the smallest.
        assert_eq!(chart.series[5].total, 1601.0 + 1501.0);
        assert_eq!(chart.bars[0].parts, [1051.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(chart.bars[1].parts[0], 1401.0);
        assert_eq!(chart.bars[1].parts[1], 2001.0);
        assert_eq!(chart.max, chart.bars[1].total);
        let sum: f64 = chart.series.iter().map(|s| s.total).sum();
        let bars: f64 = chart.bars.iter().map(|b| b.total).sum();
        assert_eq!(sum, bars, "nothing is lost when series are folded");
    }

    #[test]
    fn exactly_five_series_need_no_other() {
        let days = [slot("2026-12-23")];
        let rows: Vec<_> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|m| row("2026-12-23", m, "x", 1, None))
            .collect();
        let chart = chart(&rows, &days, Metric::Tokens, &name);
        assert_eq!(chart.series.len(), 5);
        assert!(chart.series.iter().all(|s| !s.other));
    }

    #[test]
    fn days_without_rows_stay_on_the_axis_and_stray_rows_are_ignored() {
        let days: Vec<Slot> = (20..=23).map(|d| slot(&format!("2026-12-{d}"))).collect();
        let rows = [
            row("2026-12-21", "claude", "m", 5, Some(1.5)),
            row("2026-12-19", "claude", "m", 99, Some(9.0)),
            row("2027-01-01", "claude", "m", 99, Some(9.0)),
            row("garbage", "claude", "m", 99, Some(9.0)),
        ];
        let chart = chart(&rows, &days, Metric::Cost, &name);
        assert_eq!(chart.bars.len(), 4);
        assert_eq!(
            chart.bars.iter().map(|b| b.total).collect::<Vec<_>>(),
            [0.0, 1.5, 0.0, 0.0]
        );
        let none = super::chart(&[], &days, Metric::Cost, &name);
        assert!(none.series.is_empty() && none.max == 0.0 && none.bars.len() == 4);
        assert!(
            super::chart(&rows, &[], Metric::Cost, &name)
                .bars
                .is_empty()
        );
    }

    #[test]
    fn an_unknown_cost_is_not_zero_and_nonsense_costs_are_ignored() {
        let days = [slot("2026-12-23")];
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
        let days = [slot("2026-12-22"), slot("2026-12-23")];
        let rows = [
            row("2026-12-22", "a", "cheap", 100, Some(0.1)),
            row("2026-12-23", "a", "cheap", 100, Some(0.1)),
            row("2026-12-23", "b", "dear", 1, Some(5.0)),
            row("2026-12-23", "c", "free", 900, None),
        ];
        let lines = breakdown(&rows, &days, Metric::Cost);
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

    #[test]
    fn shares_split_the_whole_between_agents() {
        let days = [slot("2026-12-23")];
        let rows = [
            row("2026-12-23", "claude", "m", 1000, Some(3.0)),
            row("2026-12-23", "codex", "m", 1000, Some(1.0)),
            row("2026-12-23", "local", "m", 5000, None),
        ];
        let by_cost = shares(&rows, &days, Metric::Cost);
        let order: Vec<_> = by_cost.iter().map(|s| s.agent.as_str()).collect();
        assert_eq!(order, ["claude", "codex", "local"]);
        assert_eq!(by_cost[0].fraction, 0.75);
        assert_eq!(by_cost[1].fraction, 0.25);
        assert_eq!((by_cost[2].cost, by_cost[2].fraction), (None, 0.0));
        let by_tokens = shares(&rows, &days, Metric::Tokens);
        assert_eq!(by_tokens[0].agent.as_str(), "local");
        let total: f64 = by_tokens.iter().map(|s| s.fraction).sum();
        assert!((total - 1.0).abs() < 1e-9);
        // Nothing to share, or nothing in the window: no division by zero.
        assert!(shares(&rows, &[], Metric::Cost).is_empty());
        let free = [row("2026-12-23", "local", "m", 5, None)];
        assert_eq!(shares(&free, &days, Metric::Cost)[0].fraction, 0.0);
    }

    #[test]
    fn the_time_table_lists_every_slot_latest_first() {
        let days: Vec<Slot> = (21..=23).map(|d| slot(&format!("2026-12-{d}"))).collect();
        let mut dear = row("2026-12-23", "a", "m", 1, Some(2.0));
        dear.unpriced = true;
        let rows = [
            row("2026-12-21", "a", "m", 10, Some(0.5)),
            row("2026-12-21", "b", "m", 10, Some(0.25)),
            dear,
            row("2026-12-24", "a", "m", 10, Some(9.0)),
        ];
        let lines = time_lines(&rows, &days);
        let order: Vec<_> = lines.iter().map(|l| l.slot.text()).collect();
        assert_eq!(order, ["2026-12-23", "2026-12-22", "2026-12-21"]);
        assert_eq!(lines[0].cost, Some(2.0));
        assert!(lines[0].unpriced);
        assert_eq!((lines[1].cost, lines[1].tokens), (None, 0));
        assert_eq!(lines[2].cost, Some(0.75));
        assert_eq!(lines[2].tokens, 2 * 1011);
        assert!(time_lines(&rows, &[]).is_empty());
    }

    #[test]
    fn unpriced_turns_are_marked_where_they_are() {
        let days = [slot("2026-12-23")];
        let mut flagged = row("2026-12-23", "a", "flagged", 1, Some(1.0));
        flagged.unpriced = true;
        let rows = [
            flagged,
            row("2026-12-23", "a", "silent", 1, None),
            row("2026-12-23", "a", "fine", 1, Some(1.0)),
        ];
        let lines = breakdown(&rows, &days, Metric::Cost);
        let marked: Vec<_> = lines
            .iter()
            .map(|l| (l.model.as_str(), l.unpriced))
            .collect();
        assert!(marked.contains(&("flagged", true)));
        assert!(marked.contains(&("silent", true)));
        assert!(marked.contains(&("fine", false)));
        // The total is a floor when any turn is unpriced, even if all the others have a cost.
        assert!(totals(&rows, &days).cost_partial);
        assert!(!totals(&rows[2..], &days).cost_partial);
    }

    #[test]
    fn token_totals_separate_what_the_cache_served() {
        let days = [slot("2026-12-23")];
        let t = totals(&[row("2026-12-23", "a", "m", 250, None)], &days);
        // 250 fresh, 1 written, 1000 read from the cache.
        assert_eq!((t.processed(), t.uncached()), (1251, 250));
        assert_eq!(t.cache_share(), Some(80));
        let none = totals(&[], &days);
        assert_eq!((none.processed(), none.cache_share()), (0, None));
    }

    #[test]
    fn a_limit_bar_fills_with_what_is_used_or_what_is_left() {
        assert_eq!(bar_percent(0.3, true), 30);
        assert_eq!(bar_percent(0.3, false), 70);
        assert_eq!(bar_percent(2.0, false), 0);
        assert_eq!(bar_percent(-1.0, true), 0);
        assert_eq!(bar_percent(f64::NAN, false), 100);
    }

    #[test]
    fn the_time_left_in_a_window_stays_between_nothing_and_all() {
        let hour = 3_600_000;
        assert_eq!(
            window_left(Some(10 * hour), Some(5 * hour), 5 * hour),
            Some(1.0)
        );
        assert_eq!(
            window_left(Some(8 * hour), Some(5 * hour), 5 * hour),
            Some(0.6)
        );
        assert_eq!(
            window_left(Some(5 * hour), Some(5 * hour), 5 * hour),
            Some(0.0)
        );
        assert_eq!(window_left(Some(hour), Some(5 * hour), 5 * hour), Some(0.0));
        assert_eq!(window_left(Some(99 * hour), Some(5 * hour), 0), Some(1.0));
        assert_eq!(window_left(None, Some(hour), 0), None);
        assert_eq!(window_left(Some(hour), None, 0), None);
        assert_eq!(window_left(Some(hour), Some(0), 0), None);
        assert_eq!(window_left(Some(hour), Some(-5), 0), None);
        assert_eq!(window_left(Some(i64::MAX), Some(1), i64::MIN), Some(1.0));
        assert_eq!(
            [(1.0, true), (1.0, false), (0.25, true), (0.25, false)]
                .map(|(left, used)| pace_percent(left, used)),
            [0, 100, 75, 25]
        );
        assert_eq!(pace_percent(7.0, true), 0);
        assert_eq!(pace_percent(-1.0, false), 0);
    }

    #[test]
    fn all_of_time_is_cut_into_days_weeks_or_months() {
        let now = Day::parse("2026-12-23").unwrap().start(0) + 15 * HOUR;
        let slots = |first: &str| Range::All.slots(&[row(first, "a", "m", 1, None)], now, 0);
        assert_eq!(Range::All.since(now, 60), 0);
        assert_eq!(Range::All.slots(&[], now, 0).len(), 1);
        // Ninety days are still days, one more makes weeks.
        assert_eq!(slots("2026-09-25").len(), 90);
        assert_eq!(bar_words(&slots("2026-09-25")).0, "Daily");
        let weeks = slots("2026-09-24");
        assert_eq!(bar_words(&weeks), ("Weekly", "Week"));
        assert_eq!(weeks[0], Slot::Week(Day::parse("2026-09-21").unwrap()));
        assert_eq!(
            weeks.last(),
            Some(&Slot::Week(Day::parse("2026-12-21").unwrap()))
        );
        let months = slots("2024-01-31");
        assert_eq!(bar_words(&months), ("Monthly", "Month"));
        assert_eq!(months.len(), 36);
        assert_eq!(months[0].short(), "Jan 24");
        assert_eq!(months[35].long(), "Dec 2026");
        // A date in the future does not stretch the axis.
        assert_eq!(slots("2031-01-01").len(), 1);
        // Days fall into the bar that holds them.
        let rows = [
            row("2026-09-24", "a", "m", 1, None),
            row("2026-09-27", "a", "m", 2, None),
            row("2026-09-28", "a", "m", 4, None),
        ];
        let weeks = Range::All.slots(&rows, now, 0);
        let lines = time_lines(&rows, &weeks);
        assert_eq!(lines.len(), weeks.len());
        assert_eq!(lines.last().map(|line| line.tokens), Some(3 + 2 * 1001));
        assert_eq!(totals(&rows, &weeks).turns, 3);
    }
}
