//! Values of collection fields: what fits a field, and how it is kept.
//!
//! One function, [`fit`], decides for every origin. A value that fits is
//! kept exactly or not at all: nothing is rounded, cut short or guessed.

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use serde_json::{json, Map, Value};

use super::format::{currency_code, Field, FieldType};
use crate::labs::fold;
use crate::sync::process::clean_text;

/// Longest text kept in one field, in characters.
pub const MAX_TEXT: usize = 20_000;
/// Digits an amount or a whole number given as text may have: few enough
/// that the REAL column next to the exact one shows the same number.
const MAX_DIGITS: usize = 15;
/// How much of a value that does not fit is repeated in the message.
const SHOWN: usize = 60;

/// What the caller knows about values from this origin.
#[derive(Debug, Clone, Copy, Default)]
pub struct Origin {
    /// For date-times: the offset of those written in UTC or without one
    /// (a recipe's `utc_offset`). Without it they stay as written, and a
    /// date-time without an offset has no known instant.
    pub local: Option<FixedOffset>,
    /// For money: the amount counts minor units (1280 is 12.80).
    pub minor_units: bool,
}

/// A value that fits its field.
#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    /// As a person or agent writes it; filing it again gives the same value.
    pub plain: Value,
    /// The value's columns, in the order of [`FieldType::columns`].
    pub cells: Vec<Value>,
    /// For dates and date-times.
    pub moment: Option<Moment>,
    /// The value as part of a key.
    pub key: String,
}

/// When something happened, as precisely as the value says.
#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
    /// UTC, RFC 3339; only with a time and a known offset.
    pub utc: Option<String>,
    pub offset: Option<i32>,
    /// `YYYY-MM-DD HH:MM:SS` where it happened, or `YYYY-MM-DD`.
    pub local: String,
}

impl Moment {
    pub fn local_date(&self) -> &str {
        &self.local[..10]
    }
}

/// The value in the field's type; `None` when there is none (null or empty
/// text), and a message when it does not fit.
pub fn fit(field: &Field, v: &Value, origin: Origin) -> Result<Option<Fitted>, String> {
    if v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()) {
        return Ok(None);
    }
    let one = |plain: Value, key: String| Fitted { cells: vec![plain.clone()], plain, moment: None, key };
    Ok(Some(match field.kind {
        FieldType::Text => {
            let Some(text) = text(field, v)? else { return Ok(None) };
            one(json!(text), text)
        }
        FieldType::Integer => {
            let n = integer(v).ok_or_else(|| format!("{} is not a whole number", shown(v)))?;
            one(json!(n), n.to_string())
        }
        FieldType::Number => {
            let n = number(v).ok_or_else(|| format!("{} is not a number", shown(v)))?;
            one(json!(n), n.to_string())
        }
        FieldType::Boolean => {
            let b = boolean(v).ok_or_else(|| format!("{} is not true or false", shown(v)))?;
            one(json!(b), b.to_string())
        }
        FieldType::Money => money(field, v, origin)?,
        FieldType::Date => {
            let m = moment(v, origin.local).ok_or_else(|| format!("{} is not a date (YYYY-MM-DD)", shown(v)))?;
            let date = m.local_date().to_string();
            Fitted {
                plain: json!(date),
                cells: vec![json!(date)],
                key: date.clone(),
                moment: Some(Moment { utc: None, offset: None, local: date }),
            }
        }
        FieldType::Datetime => {
            let m = moment(v, origin.local).ok_or_else(|| {
                format!("{} is not a date and time (2026-11-02T18:30:00+08:00, 2026-11-02 18:30, or the date alone)", shown(v))
            })?;
            let plain = match m.offset.and_then(FixedOffset::east_opt) {
                Some(offset) => json!(format!("{}{offset}", m.local.replace(' ', "T"))),
                None => json!(m.local),
            };
            Fitted { plain, cells: vec![json!(m.local), json!(m.utc)], key: m.local.clone(), moment: Some(m) }
        }
    }))
}

/// A value as it appears in a message: short, on one line, in quotes.
fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{}'", clean_text(&s.replace(['\n', '\r'], " "), SHOWN)),
        Value::Array(_) => "a list".into(),
        Value::Object(_) => "an object".into(),
        other => format!("'{other}'"),
    }
}

/// A number that text can repeat exactly. JSON numbers beyond 64 bits have
/// already lost digits when they arrive here.
fn exact_digits(n: &serde_json::Number) -> Option<String> {
    (n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.abs() < 1e15)).then(|| n.to_string())
}

fn text(field: &Field, v: &Value) -> Result<Option<String>, String> {
    let scalar = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => exact_digits(n),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    };
    let raw = match v {
        // Several names in one field, such as a book's authors.
        Value::Array(parts) => {
            let parts: Option<Vec<String>> = parts.iter().map(scalar).collect();
            parts.map(|p| p.join(", "))
        }
        v => scalar(v),
    };
    let raw = raw.ok_or_else(|| match v {
        Value::Number(_) => format!("{} has too many digits to be kept exactly as a number", shown(v)),
        _ => format!("{} is not text", shown(v)),
    })?;
    let cleaned: String = raw.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
    let text = cleaned.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > MAX_TEXT {
        return Err(format!("the text is longer than {MAX_TEXT} characters"));
    }
    if field.choices.is_empty() {
        return Ok(Some(text.to_string()));
    }
    match field.choices.iter().find(|c| c.to_lowercase() == text.to_lowercase()) {
        Some(choice) => Ok(Some(choice.clone())),
        None => Err(format!("{} is not one of {}", shown(&json!(text)), field.choices.join(", "))),
    }
}

/// A plain decimal: sign, digits before the point, digits after it without
/// trailing zeros. Thousands separators are accepted where they belong
/// (`1,280.50`); anything else with a comma is ambiguous and refused.
fn decimal(s: &str) -> Option<(bool, String, String)> {
    let folded = fold(s);
    let t = folded.trim();
    let (negative, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let (whole, fraction) = match t.split_once('.') {
        Some((_, "")) => return None,
        Some((w, f)) => (w, f),
        None => (t, ""),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let whole = if whole.contains(',') {
        let groups: Vec<&str> = whole.split(',').collect();
        let grouped = (1..=3).contains(&groups[0].len()) && groups[1..].iter().all(|g| g.len() == 3);
        if !grouped {
            return None;
        }
        groups.concat()
    } else {
        whole.to_string()
    };
    if whole.is_empty() || !digits(&whole) || !digits(fraction) {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    Some((negative, if whole.is_empty() { "0" } else { whole }.to_string(), fraction.trim_end_matches('0').to_string()))
}

fn integer(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64()?;
            (f.fract() == 0.0 && f.abs() < 1e15).then_some(f as i64)
        }
        Value::Number(n) => n.as_i64(),
        Value::String(s) => {
            let (negative, whole, fraction) = decimal(s)?;
            if !fraction.is_empty() {
                return None;
            }
            format!("{}{whole}", if negative { "-" } else { "" }).parse().ok()
        }
        _ => None,
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let (negative, whole, fraction) = decimal(s)?;
            format!("{}{whole}.{fraction}0", if negative { "-" } else { "" }).parse().ok()
        }
        _ => None,
    }
    .filter(|f| f.is_finite())
}

fn boolean(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(s) => match s.trim().to_lowercase().as_str() {
            "true" | "yes" | "是" => Some(true),
            "false" | "no" | "否" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Digits after the point in a currency's minor unit (ISO 4217).
fn exponent(currency: &str) -> usize {
    match currency {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX" | "UYI" | "VND" | "VUV" | "XAF"
        | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" | "UYW" => 4,
        _ => 2,
    }
}

/// An amount: `{"amount": "12.50", "currency": "CNY"}`, `"12.50 CNY"`, or
/// the amount alone when the field has a currency of its own.
fn money(field: &Field, v: &Value, origin: Origin) -> Result<Fitted, String> {
    let bad = |v: &Value| format!("{} is not an amount (write {{\"amount\": \"12.50\", \"currency\": \"CNY\"}})", shown(v));
    let (amount, currency) = match v {
        Value::Object(m) => {
            if let Some(key) = m.keys().find(|k| !matches!(k.as_str(), "amount" | "currency")) {
                return Err(format!("an amount has 'amount' and 'currency', not {}", shown(&json!(key))));
            }
            (m.get("amount").cloned().unwrap_or(Value::Null), m.get("currency").cloned().unwrap_or(Value::Null))
        }
        Value::String(s) => {
            let t = s.trim();
            let letters = |c: char| c.is_ascii_alphabetic();
            let (head, tail) = (t.trim_start_matches(letters), t.trim_end_matches(letters));
            if tail.len() < t.len() && !tail.is_empty() {
                (json!(tail.trim()), json!(t[tail.len()..]))
            } else if head.len() < t.len() && !head.is_empty() {
                (json!(head.trim()), json!(t[..t.len() - head.len()]))
            } else {
                (json!(t), Value::Null)
            }
        }
        other => (other.clone(), Value::Null),
    };
    let written = match &amount {
        Value::String(s) => s.clone(),
        Value::Number(n) => exact_digits(n).ok_or_else(|| bad(&amount))?,
        _ => return Err(bad(&amount)),
    };
    let (negative, whole, fraction) = decimal(&written).ok_or_else(|| bad(&amount))?;
    let currency = match &currency {
        Value::Null => field.currency.clone().ok_or_else(|| format!("{} names no currency, and the field has no default", shown(v)))?,
        Value::String(c) => currency_code(c).ok_or_else(|| format!("{} is not a three-letter currency code such as CNY", shown(&currency)))?,
        other => return Err(format!("{} is not a three-letter currency code such as CNY", shown(other))),
    };
    let places = exponent(&currency);
    let digits = if origin.minor_units {
        if !fraction.is_empty() {
            return Err(format!("{} is not a whole number of minor units", shown(&amount)));
        }
        whole
    } else {
        if fraction.len() > places {
            return Err(format!("{} has more decimals than {currency} has ({places})", shown(&amount)));
        }
        format!("{whole}{fraction:0<places$}")
    };
    let digits = digits.trim_start_matches('0');
    if digits.len() > MAX_DIGITS {
        return Err(format!("{} is too large to be kept exactly", shown(&amount)));
    }
    let magnitude: i64 = if digits.is_empty() { 0 } else { digits.parse().map_err(|_| bad(&amount))? };
    let minor = if negative { -magnitude } else { magnitude };
    let sign = if minor < 0 { "-" } else { "" };
    let padded = format!("{magnitude:0>width$}", width = places + 1);
    let (w, f) = padded.split_at(padded.len() - places);
    let text = if places == 0 { format!("{sign}{w}") } else { format!("{sign}{w}.{f}") };
    let value: f64 = text.parse().map_err(|_| bad(&amount))?;
    let plain: Map<String, Value> = [("amount".to_string(), json!(text)), ("currency".to_string(), json!(currency))].into_iter().collect();
    Ok(Fitted {
        plain: Value::Object(plain),
        key: format!("{text} {currency}"),
        cells: vec![json!(value), json!(minor), json!(text), json!(currency)],
        moment: None,
    })
}

/// A date or date-time: ISO 8601 with or without a time and an offset,
/// `2026/11/02 18:30`, or Unix time in seconds or milliseconds.
fn moment(v: &Value, local: Option<FixedOffset>) -> Option<Moment> {
    let in_range = |d: NaiveDate| (1000..=9999).contains(&d.year());
    // An instant written in UTC says nothing about where it happened.
    let at = |t: DateTime<FixedOffset>| {
        let offset = match local {
            Some(local) if t.offset().local_minus_utc() == 0 => local,
            _ => *t.offset(),
        };
        let there = t.with_timezone(&offset);
        in_range(there.date_naive()).then(|| Moment {
            utc: Some(t.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Secs, true)),
            offset: Some(offset.local_minus_utc()),
            local: there.format("%Y-%m-%d %H:%M:%S").to_string(),
        })
    };
    let s = match v {
        // Seconds from 1973 on, or milliseconds: anything smaller is more
        // likely a year or a day number than a time.
        Value::Number(n) => {
            let n = n.as_f64()?;
            let seconds = match n {
                n if (1e8..1e11).contains(&n) => n,
                n if (1e11..1e14).contains(&n) => n / 1000.0,
                _ => return None,
            };
            return at(Utc.timestamp_opt(seconds.floor() as i64, 0).single()?.fixed_offset());
        }
        Value::String(s) => fold(s).trim().to_string(),
        _ => return None,
    };
    // `2026/11/02` is as clear as `2026-11-02`; no other order is read.
    let (date, rest) = s.split_at(s.find([' ', 'T', 't']).unwrap_or(s.len()));
    let date = NaiveDate::parse_from_str(&date.replace('/', "-"), "%Y-%m-%d").ok().filter(|d| in_range(*d))?;
    let time = rest.trim_start_matches(['T', 't', ' ']);
    if time.is_empty() {
        return Some(Moment { utc: None, offset: None, local: date.to_string() });
    }
    let time = match time.strip_suffix(['Z', 'z']) {
        Some(t) => format!("{}+00:00", t.trim_end()),
        None => time.to_string(),
    };
    for format in ["%Y-%m-%d %H:%M:%S%.f%#z", "%Y-%m-%d %H:%M%#z"] {
        if let Ok(t) = DateTime::parse_from_str(&format!("{date} {}", time.replace(' ', "")), format) {
            return at(t);
        }
    }
    for format in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(&format!("{date} {time}"), format) {
            return match local {
                Some(offset) => at(offset.from_local_datetime(&t).single()?),
                None => Some(Moment { utc: None, offset: None, local: t.format("%Y-%m-%d %H:%M:%S").to_string() }),
            };
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(kind: FieldType) -> Field {
        Field {
            id: "f".into(),
            kind,
            display: "F".into(),
            display_zh: None,
            description: None,
            required: false,
            currency: None,
            choices: Vec::new(),
        }
    }

    fn cells(f: &Field, v: Value, origin: Origin) -> Vec<Value> {
        let fitted = fit(f, &v, origin).unwrap_or_else(|e| panic!("{v}: {e}")).unwrap();
        assert_eq!(fitted.cells.len(), f.kind.columns().len());
        // What is shown can be filed again and gives the same value.
        assert_eq!(fit(f, &fitted.plain, Origin { minor_units: false, ..origin }).unwrap().unwrap(), fitted, "{v}");
        fitted.cells
    }

    fn refused(f: &Field, v: Value) -> String {
        fit(f, &v, Origin::default()).expect_err(&v.to_string())
    }

    #[test]
    fn money_is_exact_and_knows_its_currency() {
        let f = field(FieldType::Money);
        let plain = Origin::default();
        let cny = |amount: Value| json!({ "amount": amount, "currency": "CNY" });
        assert_eq!(cells(&f, cny(json!("128.5")), plain), [json!(128.5), json!(12850), json!("128.50"), json!("CNY")]);
        // A JSON number is read by its digits: 0.1 + 0.2 never happens.
        assert_eq!(cells(&f, cny(json!(1234567890123.45)), plain)[1], json!(123456789012345i64));
        assert_eq!(cells(&f, cny(json!(19.99)), plain)[1], json!(1999));
        assert_eq!(cells(&f, json!("1,280.00 cny"), plain)[1..], [json!(128000), json!("1280.00"), json!("CNY")]);
        assert_eq!(cells(&f, json!("RMB 0.05"), plain)[1..], [json!(5), json!("0.05"), json!("CNY")]);
        assert_eq!(cells(&f, json!("-3.20 USD"), plain), [json!(-3.2), json!(-320), json!("-3.20"), json!("USD")]);
        assert_eq!(cells(&f, json!("-0.00 USD"), plain)[1..3], [json!(0), json!("0.00")]);
        // Minor units follow the currency.
        assert_eq!(cells(&f, json!("1200 JPY"), plain), [json!(1200.0), json!(1200), json!("1200"), json!("JPY")]);
        assert_eq!(cells(&f, json!("1.234 KWD"), plain)[1..3], [json!(1234), json!("1.234")]);
        let minor = Origin { minor_units: true, ..plain };
        assert_eq!(cells(&f, json!({ "amount": 1280, "currency": "usd" }), minor)[1..], [json!(1280), json!("12.80"), json!("USD")]);
        assert_eq!(cells(&f, json!({ "amount": 7, "currency": "usd" }), minor)[2], json!("0.07"));
        // The field's own currency stands in for a missing one.
        let yen = Field { currency: Some("JPY".into()), ..field(FieldType::Money) };
        assert_eq!(cells(&yen, json!(500), plain)[1..], [json!(500), json!("500"), json!("JPY")]);

        assert_eq!(refused(&f, json!(12.5)), "'12.5' names no currency, and the field has no default");
        assert_eq!(refused(&f, cny(json!("12.345"))), "'12.345' has more decimals than CNY has (2)");
        assert_eq!(refused(&f, json!("1200.5 JPY")), "'1200.5' has more decimals than JPY has (0)");
        assert!(refused(&f, json!("12,50 EUR")).starts_with("'12,50' is not an amount"));
        assert!(refused(&f, json!("¥12 CNY")).starts_with("'¥12' is not an amount"));
        assert!(refused(&f, cny(json!(null))).contains("is not an amount"));
        assert!(refused(&f, json!({ "amount": 1, "currency": "yuan" })).contains("'yuan' is not a three-letter currency code"));
        assert!(refused(&f, json!({ "amount": 1, "unit": "CNY" })).contains("not 'unit'"));
        assert!(refused(&f, cny(json!("99999999999999.99"))).contains("too large to be kept exactly"));
        assert!(fit(&f, &json!({ "amount": "1.5", "currency": "USD" }), minor).unwrap_err().contains("whole number of minor units"));
    }

    #[test]
    fn numbers_text_and_yes_or_no() {
        let plain = Origin::default();
        let int = field(FieldType::Integer);
        assert_eq!(cells(&int, json!(412), plain), [json!(412)]);
        assert_eq!(cells(&int, json!("1,412"), plain), [json!(1412)]);
        assert_eq!(cells(&int, json!(5.0), plain), [json!(5)]);
        assert_eq!(cells(&int, json!("-007"), plain), [json!(-7)]);
        assert_eq!(refused(&int, json!(4.5)), "'4.5' is not a whole number");
        assert_eq!(refused(&int, json!("about 400")), "'about 400' is not a whole number");
        assert_eq!(refused(&int, json!([1])), "a list is not a whole number");

        let num = field(FieldType::Number);
        assert_eq!(cells(&num, json!(4), plain), [json!(4.0)]);
        assert_eq!(cells(&num, json!("4.50"), plain), [json!(4.5)]);
        assert_eq!(refused(&num, json!("4.5/5")), "'4.5/5' is not a number");

        let yes = field(FieldType::Boolean);
        assert_eq!(cells(&yes, json!("Yes"), plain), [json!(true)]);
        assert_eq!(cells(&yes, json!("否"), plain), [json!(false)]);
        assert_eq!(refused(&yes, json!(2)), "'2' is not true or false");

        let text = field(FieldType::Text);
        assert_eq!(cells(&text, json!("  a\r\nb\u{7} "), plain), [json!("a\nb")]);
        assert_eq!(cells(&text, json!(9787000000012u64), plain), [json!("9787000000012")]);
        assert_eq!(cells(&text, json!(["Lin Xi", "Zhou Ye"]), plain), [json!("Lin Xi, Zhou Ye")]);
        assert_eq!(refused(&text, json!({ "a": 1 })), "an object is not text");
        // Digits that were already lost are not kept as if they were right.
        let long: Value = serde_json::from_str("123456789012345678901").unwrap();
        assert!(refused(&text, long).contains("too many digits"));
        assert!(refused(&text, json!("长".repeat(MAX_TEXT + 1))).contains("longer than 20000 characters"));
        for empty in [json!(null), json!(""), json!("  ")] {
            assert_eq!(fit(&text, &empty, plain), Ok(None));
        }
        let kind = Field { choices: vec!["train".into(), "flight".into()], ..field(FieldType::Text) };
        assert_eq!(cells(&kind, json!("Train"), plain), [json!("train")]);
        assert_eq!(refused(&kind, json!("boat")), "'boat' is not one of train, flight");
        // A message repeats little of what it refuses, and on one line.
        assert_eq!(
            refused(&int, json!(format!("a\n{}", "9".repeat(200)))),
            format!("'a {}…' is not a whole number", "9".repeat(58))
        );
    }

    #[test]
    fn times_keep_what_is_known_and_nothing_more() {
        let f = field(FieldType::Datetime);
        let plain = Origin::default();
        let cn = Origin { local: FixedOffset::east_opt(28_800), ..plain };
        let both = |local: &str, utc: &str| vec![json!(local), json!(utc)];
        assert_eq!(cells(&f, json!("2026-11-02T18:30:00+08:00"), plain), both("2026-11-02 18:30:00", "2026-11-02T10:30:00Z"));
        assert_eq!(cells(&f, json!("2026-11-02 18:30:05.25+0800"), plain), both("2026-11-02 18:30:05", "2026-11-02T10:30:05Z"));
        assert_eq!(cells(&f, json!("2026-11-02T18:30Z"), plain), both("2026-11-02 18:30:00", "2026-11-02T18:30:00Z"));
        // A recipe knows where its times are; a filed value does not.
        assert_eq!(cells(&f, json!("2026-11-02T18:30:00Z"), cn), both("2026-11-03 02:30:00", "2026-11-02T18:30:00Z"));
        assert_eq!(cells(&f, json!("2026-11-02T18:30:00-05:00"), cn), both("2026-11-02 18:30:00", "2026-11-02T23:30:00Z"));
        assert_eq!(cells(&f, json!("2026-11-02 18:30"), cn), both("2026-11-02 18:30:00", "2026-11-02T10:30:00Z"));
        assert_eq!(cells(&f, json!("2026-11-02 18:30"), plain), [json!("2026-11-02 18:30:00"), json!(null)]);
        assert_eq!(cells(&f, json!("2026/11/2"), cn), [json!("2026-11-02"), json!(null)]);
        assert_eq!(cells(&f, json!(1_793_000_000), cn), both("2026-10-26 15:33:20", "2026-10-26T07:33:20Z"));
        assert_eq!(cells(&f, json!(1_793_000_000_000i64), cn), both("2026-10-26 15:33:20", "2026-10-26T07:33:20Z"));
        for bad in [json!("yesterday"), json!("02/11/2026"), json!("2026-13-01"), json!("2026-11-02 25:00"), json!(2026), json!(20261102), json!("26-11-02")] {
            assert!(refused(&f, bad).contains("is not a date and time"));
        }

        let d = field(FieldType::Date);
        assert_eq!(cells(&d, json!("2026-11-02"), plain), [json!("2026-11-02")]);
        assert_eq!(cells(&d, json!("2026-11-02T18:30:00Z"), cn), [json!("2026-11-03")]);
        assert_eq!(cells(&d, json!("1851-10-18"), plain), [json!("1851-10-18")]);
        assert_eq!(refused(&d, json!("2026")), "'2026' is not a date (YYYY-MM-DD)");
    }
}
