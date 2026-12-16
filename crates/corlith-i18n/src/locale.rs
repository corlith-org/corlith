//! How the server writes numbers and dates in a language (mail, feeds, flash messages).
//!
//! The browser uses `Intl` for the same; the server keeps a small table of the conventions
//! of common languages (separators, month names, the order of day, month and year) and
//! writes anything else the international way (`1,234.5`, `2026-01-05 14:30 UTC`).

use std::borrow::Cow;

use chrono::{DateTime, Datelike, Timelike, Utc};
use fluent_bundle::types::{FluentNumber, FluentNumberStyle};
use unic_langid::LanguageIdentifier;

/// The conventions of one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conventions {
    pub group: &'static str,
    pub decimal: &'static str,
    /// Month names, January first; `None` writes dates as `YYYY-MM-DD`.
    pub months: Option<[&'static str; 12]>,
    pub order: DateOrder,
}

/// How a date is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    /// `January 5, 2026`
    MonthDayYear,
    /// `5 janvier 2026`
    DayMonthYear,
    /// `5. Januar 2026`
    DayDotMonthYear,
    /// `2026-01-05`
    Iso,
}

const ENGLISH_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const FRENCH_MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];
const GERMAN_MONTHS: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];

const INTERNATIONAL: Conventions = Conventions {
    group: ",",
    decimal: ".",
    months: None,
    order: DateOrder::Iso,
};

impl Conventions {
    /// The conventions of `language` (its primary subtag decides).
    pub fn of(language: &LanguageIdentifier) -> Self {
        let comma_decimal = |group: &'static str| Conventions {
            group,
            decimal: ",",
            months: None,
            order: DateOrder::Iso,
        };
        match language.language.as_str() {
            "en" => Conventions {
                months: Some(ENGLISH_MONTHS),
                order: DateOrder::MonthDayYear,
                ..INTERNATIONAL
            },
            "fr" => Conventions {
                group: "\u{202f}",
                decimal: ",",
                months: Some(FRENCH_MONTHS),
                order: DateOrder::DayMonthYear,
            },
            "de" => Conventions {
                group: ".",
                decimal: ",",
                months: Some(GERMAN_MONTHS),
                order: DateOrder::DayDotMonthYear,
            },
            "es" | "it" | "pt" | "nl" | "da" | "id" | "tr" => comma_decimal("."),
            "ru" | "pl" | "cs" | "sk" | "sv" | "nb" | "fi" | "uk" => comma_decimal("\u{a0}"),
            _ => INTERNATIONAL,
        }
    }

    /// `number` written with this language's separators (and `options`' fraction digits).
    pub fn number(&self, number: &FluentNumber) -> String {
        let options = &number.options;
        let mut value = number.value;
        if matches!(options.style, FluentNumberStyle::Percent) {
            value *= 100.0;
        }
        let maximum = options.maximum_fraction_digits.unwrap_or(3).min(20);
        let minimum = options.minimum_fraction_digits.unwrap_or(0).min(maximum);
        let fixed = format!("{:.*}", maximum, value.abs());
        let (whole, fraction) = fixed.split_once('.').unwrap_or((fixed.as_str(), ""));
        let mut fraction = fraction.trim_end_matches('0').to_owned();
        while fraction.len() < minimum {
            fraction.push('0');
        }
        let mut out = String::new();
        if value < 0.0 && (whole != "0" || !fraction.is_empty()) {
            out.push('-');
        }
        let digits = whole.len();
        for (index, digit) in whole.chars().enumerate() {
            if options.use_grouping && index > 0 && (digits - index) % 3 == 0 {
                out.push_str(self.group);
            }
            out.push(digit);
        }
        if !fraction.is_empty() {
            out.push_str(self.decimal);
            out.push_str(&fraction);
        }
        if matches!(options.style, FluentNumberStyle::Percent) {
            out.push_str(if self.decimal == "," { "\u{a0}%" } else { "%" });
        }
        out
    }

    /// The date of `time` (in UTC).
    pub fn date(&self, time: &DateTime<Utc>) -> String {
        let (day, month, year) = (time.day(), time.month0() as usize, time.year());
        match (self.months, self.order) {
            (Some(months), DateOrder::MonthDayYear) => format!("{} {day}, {year}", months[month]),
            (Some(months), DateOrder::DayMonthYear) => format!("{day} {} {year}", months[month]),
            (Some(months), DateOrder::DayDotMonthYear) => {
                format!("{day}. {} {year}", months[month])
            }
            _ => time.format("%Y-%m-%d").to_string(),
        }
    }

    /// The time of day of `time`, 24-hour, in UTC.
    pub fn time(&self, time: &DateTime<Utc>) -> String {
        format!("{:02}:{:02} UTC", time.hour(), time.minute())
    }
}

/// What `DATETIME` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DateTimeOptions {
    pub date: bool,
    pub time: bool,
}

/// A moment as a Fluent value: written by its language's conventions.
#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
    pub time: DateTime<Utc>,
    pub options: DateTimeOptions,
}

impl Moment {
    pub fn new(time: DateTime<Utc>) -> Self {
        Self {
            time,
            options: DateTimeOptions {
                date: true,
                time: true,
            },
        }
    }

    fn write(&self, conventions: &Conventions) -> String {
        match (self.options.date, self.options.time) {
            (true, true) => format!(
                "{} {}",
                conventions.date(&self.time),
                conventions.time(&self.time)
            ),
            (false, true) => conventions.time(&self.time),
            _ => conventions.date(&self.time),
        }
    }
}

/// The conventions as an `intl_memoizer` formatter, so each bundle constructs them once for
/// its language.
impl intl_memoizer::Memoizable for Conventions {
    type Args = ();
    type Error = ();

    fn construct(lang: LanguageIdentifier, _args: ()) -> Result<Self, ()> {
        Ok(Self::of(&lang))
    }
}

fn with_conventions<R>(
    intls: &intl_memoizer::concurrent::IntlLangMemoizer,
    write: impl FnOnce(&Conventions) -> R,
) -> Option<R> {
    intls.with_try_get::<Conventions, _, _>((), write).ok()
}

impl fluent_bundle::types::FluentType for Moment {
    fn duplicate(&self) -> Box<dyn fluent_bundle::types::FluentType + Send> {
        Box::new(self.clone())
    }

    fn as_string(&self, _intls: &intl_memoizer::IntlLangMemoizer) -> Cow<'static, str> {
        self.write(&INTERNATIONAL).into()
    }

    fn as_string_threadsafe(
        &self,
        intls: &intl_memoizer::concurrent::IntlLangMemoizer,
    ) -> Cow<'static, str> {
        with_conventions(intls, |conventions| self.write(conventions))
            .unwrap_or_else(|| self.write(&INTERNATIONAL))
            .into()
    }
}

/// The bundle's number formatter: the language's separators.
pub(crate) fn format_value(
    value: &fluent_bundle::FluentValue,
    intls: &intl_memoizer::concurrent::IntlLangMemoizer,
) -> Option<String> {
    match value {
        fluent_bundle::FluentValue::Number(number) => {
            with_conventions(intls, |conventions| conventions.number(number))
        }
        _ => None,
    }
}

/// `DATETIME($time, dateStyle: "medium", timeStyle: "short")`: a date, a time or both (an
/// option set to `"none"` leaves its part out).
pub(crate) fn datetime<'a>(
    positional: &[fluent_bundle::FluentValue<'a>],
    named: &fluent_bundle::FluentArgs,
) -> fluent_bundle::FluentValue<'a> {
    let Some(fluent_bundle::FluentValue::Custom(custom)) = positional.first() else {
        return fluent_bundle::FluentValue::Error;
    };
    let Some(moment) = custom.as_ref().as_any().downcast_ref::<Moment>() else {
        return fluent_bundle::FluentValue::Error;
    };
    let given = |name: &str| match named.get(name) {
        Some(fluent_bundle::FluentValue::String(style)) => Some(style.as_ref() != "none"),
        _ => None,
    };
    let (date, time) = match (given("dateStyle"), given("timeStyle")) {
        (None, None) => (true, true),
        (date, time) => (date.unwrap_or(false), time.unwrap_or(false)),
    };
    fluent_bundle::FluentValue::Custom(Box::new(Moment {
        time: moment.time,
        options: DateTimeOptions {
            date: date || !time,
            time,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluent_bundle::types::FluentNumberOptions;

    fn lang(code: &str) -> LanguageIdentifier {
        code.parse().expect("language")
    }

    fn number(value: f64, options: FluentNumberOptions) -> FluentNumber {
        FluentNumber::new(value, options)
    }

    #[test]
    fn numbers_follow_the_language() {
        let plain = FluentNumberOptions::default();
        assert_eq!(
            Conventions::of(&lang("en")).number(&number(1234567.5, plain.clone())),
            "1,234,567.5"
        );
        assert_eq!(
            Conventions::of(&lang("fr")).number(&number(1234.5, plain.clone())),
            "1\u{202f}234,5"
        );
        assert_eq!(
            Conventions::of(&lang("de")).number(&number(-1234.0, plain.clone())),
            "-1.234"
        );
        assert_eq!(
            Conventions::of(&lang("ru")).number(&number(12345.0, plain.clone())),
            "12\u{a0}345"
        );
        assert_eq!(
            Conventions::of(&lang("ja")).number(&number(999.0, plain.clone())),
            "999"
        );
        assert_eq!(
            Conventions::of(&lang("es")).number(&number(0.25, plain.clone())),
            "0,25"
        );
        let fixed = FluentNumberOptions {
            minimum_fraction_digits: Some(2),
            use_grouping: false,
            ..Default::default()
        };
        assert_eq!(
            Conventions::of(&lang("en")).number(&number(1234.0, fixed)),
            "1234.00"
        );
        let percent = FluentNumberOptions {
            style: FluentNumberStyle::Percent,
            ..Default::default()
        };
        assert_eq!(
            Conventions::of(&lang("en")).number(&number(0.5, percent.clone())),
            "50%"
        );
        assert_eq!(
            Conventions::of(&lang("fr")).number(&number(0.5, percent)),
            "50\u{a0}%"
        );
        assert_eq!(
            Conventions::of(&lang("en")).number(&number(-0.0001, plain)),
            "0"
        );
    }

    #[test]
    fn dates_follow_the_language() {
        let time = "2026-01-05T14:30:00Z"
            .parse::<DateTime<Utc>>()
            .expect("time");
        let moment = Moment::new(time);
        assert_eq!(
            moment.write(&Conventions::of(&lang("en"))),
            "January 5, 2026 14:30 UTC"
        );
        assert_eq!(
            moment.write(&Conventions::of(&lang("fr"))),
            "5 janvier 2026 14:30 UTC"
        );
        assert_eq!(
            moment.write(&Conventions::of(&lang("de"))),
            "5. Januar 2026 14:30 UTC"
        );
        assert_eq!(
            moment.write(&Conventions::of(&lang("ar"))),
            "2026-01-05 14:30 UTC"
        );
        let date_only = Moment {
            options: DateTimeOptions {
                date: true,
                time: false,
            },
            ..moment.clone()
        };
        assert_eq!(
            date_only.write(&Conventions::of(&lang("en"))),
            "January 5, 2026"
        );
        let time_only = Moment {
            options: DateTimeOptions {
                date: false,
                time: true,
            },
            ..moment
        };
        assert_eq!(time_only.write(&Conventions::of(&lang("en"))), "14:30 UTC");
    }
}
