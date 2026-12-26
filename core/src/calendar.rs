//! Which category of scenes each evening gets, from dates and moving holidays.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, Days, NaiveDate, Weekday};
use serde::Deserialize;

use crate::scene::Scene;

/// The furthest `+N`/`-N` may move a day.
const MAX_SHIFT: i64 = 60;

/// Maps evenings to scene categories (see `calendar.yaml`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calendar {
    /// Category for every evening no entry covers.
    default: String,
    /// Checked in order; the first that covers the evening wins.
    days: Vec<Entry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    category: String,
    from: Day,
    /// Last evening; the same as `from` if left out.
    to: Option<Day>,
}

/// A day of any year, e.g. `12-01`, `easter-2` or `4th thu of 11`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "String")]
struct Day {
    rule: Rule,
    shift: i64,
}

#[derive(Debug, Clone, Copy)]
enum Rule {
    Date { month: u32, day: u32 },
    Easter,
    Nth { n: u8, weekday: Weekday, month: u32 },
    Last { weekday: Weekday, month: u32 },
}

impl TryFrom<String> for Day {
    type Error = anyhow::Error;

    fn try_from(text: String) -> Result<Self> {
        let day = match Rule::parse(&text) {
            Some(rule) => Some(Day { rule, shift: 0 }),
            // Not a day by itself: maybe one with +N or -N after it.
            None => text.rfind(['+', '-']).and_then(|i| {
                let rule = Rule::parse(&text[..i])?;
                let shift = text[i..].parse().ok()?;
                (-MAX_SHIFT..=MAX_SHIFT)
                    .contains(&shift)
                    .then_some(Day { rule, shift })
            }),
        };
        day.ok_or_else(|| {
            anyhow!("bad day {text:?}; use e.g. 12-01, easter-2, 4th thu of 11 or last mon of 05")
        })
    }
}

impl Rule {
    fn parse(text: &str) -> Option<Self> {
        if text == "easter" {
            return Some(Rule::Easter);
        }
        if let Some((nth, rest)) = text.split_once(' ') {
            let (weekday, month) = rest.split_once(" of ")?;
            let weekday = weekday.parse().ok()?;
            let month = month.parse().ok().filter(|m| (1..=12).contains(m))?;
            return match nth {
                "last" => Some(Rule::Last { weekday, month }),
                _ => {
                    let n = ["1st", "2nd", "3rd", "4th", "5th"]
                        .iter()
                        .position(|x| *x == nth)?;
                    let n = n as u8 + 1;
                    Some(Rule::Nth { n, weekday, month })
                }
            };
        }
        let (month, day) = text.split_once('-')?;
        let (month, day) = (month.parse().ok()?, day.parse().ok()?);
        // Checked in a leap year, so 02-29 is allowed.
        NaiveDate::from_ymd_opt(2000, month, day)?;
        Some(Rule::Date { month, day })
    }

    /// This day in `year`; None if it doesn't have one (a fifth Monday).
    fn in_year(self, year: i32) -> Option<NaiveDate> {
        match self {
            // 02-29 is the 28th in other years.
            Rule::Date { month, day } => NaiveDate::from_ymd_opt(year, month, day)
                .or_else(|| NaiveDate::from_ymd_opt(year, month, day - 1)),
            Rule::Easter => easter(year),
            Rule::Nth { n, weekday, month } => {
                NaiveDate::from_weekday_of_month_opt(year, month, weekday, n)
            }
            Rule::Last { weekday, month } => (4..=5)
                .rev()
                .find_map(|n| NaiveDate::from_weekday_of_month_opt(year, month, weekday, n)),
        }
    }
}

impl Day {
    fn in_year(self, year: i32) -> Option<NaiveDate> {
        let day = self.rule.in_year(year)?;
        let shift = Days::new(self.shift.unsigned_abs());
        if self.shift < 0 {
            day.checked_sub_days(shift)
        } else {
            day.checked_add_days(shift)
        }
    }
}

/// Western Easter Sunday (the anonymous Gregorian algorithm).
fn easter(year: i32) -> Option<NaiveDate> {
    let a = year % 19;
    let (b, c) = (year / 100, year % 100);
    let (d, e) = (b / 4, b % 4);
    let g = (8 * b + 13) / 25;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    NaiveDate::from_ymd_opt(year, (n / 31) as u32, (n % 31 + 1) as u32)
}

impl Entry {
    fn covers(&self, date: NaiveDate) -> bool {
        // Last year's range may reach into this one (New Year's).
        (date.year() - 1..=date.year() + 1).any(|year| {
            let to = self.to.unwrap_or(self.from);
            let Some(first) = self.from.in_year(year) else {
                return false;
            };
            let last = to
                .in_year(year)
                .filter(|last| *last >= first)
                .or_else(|| to.in_year(year + 1));
            last.is_some_and(|last| first <= date && date <= last)
        })
    }
}

impl Calendar {
    /// Read a calendar file.
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }

    /// Read a calendar file's text.
    pub fn parse(text: &str) -> Result<Self> {
        Ok(serde_yaml_ng::from_str(text)?)
    }

    /// The category for the night that starts on the evening of `date`.
    pub fn category(&self, date: NaiveDate) -> &str {
        self.days
            .iter()
            .find(|e| e.covers(date))
            .map_or(&self.default, |e| &e.category)
    }

    /// Every category the calendar can choose, once each.
    pub fn categories(&self) -> impl Iterator<Item = &str> {
        let days = self.days.iter().enumerate();
        std::iter::once(self.default.as_str()).chain(days.filter_map(|(i, e)| {
            let earlier = self.days[..i].iter().map(|d| &d.category);
            let new = earlier
                .chain([&self.default])
                .all(|c| !c.eq_ignore_ascii_case(&e.category));
            new.then_some(e.category.as_str())
        }))
    }

    /// The first evening after `date` with another category, within a year.
    pub fn next_change(&self, date: NaiveDate) -> Option<(NaiveDate, &str)> {
        let now = self.category(date);
        date.iter_days()
            .skip(1)
            .take(366)
            .map(|d| (d, self.category(d)))
            .find(|(_, c)| *c != now)
    }

    /// Names of the scenes to pick from in `category`; an error if there are none.
    pub fn rotation(&self, category: &str, scenes: &[Scene]) -> Result<Vec<String>> {
        let names: Vec<_> = scenes
            .iter()
            .filter(|s| s.rotate && s.category.eq_ignore_ascii_case(category))
            .map(|s| s.name.clone())
            .collect();
        if names.is_empty() {
            bail!("no scene has the category {category:?}");
        }
        Ok(names)
    }
}
