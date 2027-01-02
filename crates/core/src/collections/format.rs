//! `[[collection]]` in a schema pack: a kind of record with typed fields.
//!
//! A collection is data. Its ids become view and column names, so they are
//! held to a strict slug and checked against the words SQL reserves; every
//! other string in it is shown to people and agents and used for nothing
//! else. See the README ("Schema packs") for the format.

use serde::{Deserialize, Serialize};

/// Most collections one pack may define.
pub const MAX_COLLECTIONS: usize = 64;
/// Most fields one collection may have.
pub const MAX_FIELDS: usize = 64;
/// Most fields that together form a key.
pub const MAX_KEY: usize = 4;
/// Longest collection or field id.
pub const MAX_ID: usize = 40;
/// Longest display name.
pub const MAX_DISPLAY: usize = 80;
/// Longest description.
pub const MAX_DESCRIPTION: usize = 300;
/// Most values a text field may be limited to, and the longest of them.
pub const MAX_CHOICES: usize = 50;
pub const MAX_CHOICE: usize = 80;

/// Prefix of the view that shows one collection.
pub const VIEW_PREFIX: &str = "v_c_";

/// Categories a collection may belong to: the rows of `categories`.
pub const CATEGORIES: &[&str] = &[
    "sleep", "activity", "cardio", "metabolic", "labs", "nutrition", "symptoms", "meds", "finance", "work", "documents",
    "media", "travel", "culture", "other",
];

/// Columns of every collection's view that are not fields. More may come,
/// always under `record_`, which no field id may start with.
pub const VIEW_COLUMNS: &[&str] = &["record_id", "local_date", "record_origin", "record_problems", "item_id", "raw_id"];

/// Words SQLite does not accept as a bare column name.
const SQL_WORDS: &[&str] = &[
    "add", "all", "alter", "and", "as", "autoincrement", "between", "case", "cast", "check", "collate", "commit",
    "constraint", "create", "default", "deferrable", "delete", "distinct", "drop", "else", "escape", "except", "exists",
    "foreign", "from", "group", "having", "in", "index", "insert", "intersect", "into", "is", "isnull", "join", "limit",
    "not", "nothing", "notnull", "null", "on", "or", "order", "primary", "raise", "references", "returning", "select",
    "set", "table", "then", "to", "transaction", "union", "unique", "update", "using", "values", "when", "where",
];
/// Words SQLite reads as the clock, not as the column of that name.
const SQL_CLOCK: &[&str] = &["current_date", "current_time", "current_timestamp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    Text,
    Integer,
    Number,
    /// An exact amount with its currency.
    Money,
    Date,
    /// A local date and time, with its UTC instant when the offset is known.
    Datetime,
    /// Yes or no.
    Boolean,
}

impl FieldType {
    pub fn as_str(self) -> &'static str {
        match self {
            FieldType::Text => "text",
            FieldType::Integer => "integer",
            FieldType::Number => "number",
            FieldType::Money => "money",
            FieldType::Date => "date",
            FieldType::Datetime => "datetime",
            FieldType::Boolean => "boolean",
        }
    }

    /// The columns a field of this type has in its view: what is appended to
    /// the field's id, and the SQL type.
    pub fn columns(self) -> &'static [(&'static str, &'static str)] {
        match self {
            FieldType::Text | FieldType::Date => &[("", "TEXT")],
            FieldType::Integer | FieldType::Boolean => &[("", "INTEGER")],
            FieldType::Number => &[("", "REAL")],
            FieldType::Money => &[("", "REAL"), ("_minor", "INTEGER"), ("_text", "TEXT"), ("_currency", "TEXT")],
            FieldType::Datetime => &[("", "TEXT"), ("_utc", "TEXT")],
        }
    }
}

/// `[[collection]]` as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CollectionEntry {
    pub id: String,
    display: String,
    display_zh: Option<String>,
    description: Option<String>,
    category: String,
    #[serde(default)]
    key: Vec<String>,
    time: Option<String>,
    title: String,
    #[serde(default, rename = "field")]
    fields: Vec<FieldEntry>,
}

/// `[[collection.field]]` as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldEntry {
    id: String,
    #[serde(rename = "type")]
    kind: FieldType,
    display: String,
    display_zh: Option<String>,
    description: Option<String>,
    #[serde(default)]
    required: bool,
    currency: Option<String>,
    #[serde(default)]
    choices: Vec<String>,
}

/// A kind of record, checked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Collection {
    pub id: String,
    pub display: String,
    pub display_zh: Option<String>,
    pub description: Option<String>,
    pub category: String,
    /// Fields that together identify a record; may be empty.
    pub key: Vec<String>,
    /// The `date` or `datetime` field that says when a record happened.
    pub time: Option<String>,
    /// The text field a record is called by.
    pub title: String,
    pub fields: Vec<Field>,
    /// The pack that defines it. Not part of what its records depend on.
    #[serde(skip)]
    pub pack: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    pub display: String,
    pub display_zh: Option<String>,
    pub description: Option<String>,
    pub required: bool,
    /// For money: the currency of an amount that names none.
    pub currency: Option<String>,
    /// For text: the only values allowed, when not empty.
    pub choices: Vec<String>,
}

impl Collection {
    pub fn field(&self, id: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.id == id)
    }

    /// The view that shows its records.
    pub fn view(&self) -> String {
        format!("{VIEW_PREFIX}{}", self.id)
    }

    /// The statement that creates the view. Everything variable in it is an
    /// id that passed [`check_id`] or a constant of this module.
    pub fn view_sql(&self) -> String {
        let mut columns = vec!["  r.id AS record_id".to_string(), "  r.local_date".to_string()];
        for f in &self.fields {
            for (suffix, sql_type) in f.kind.columns() {
                let name = format!("{}{suffix}", f.id);
                columns.push(format!("  CAST(json_extract(r.cells, '$.{name}') AS {sql_type}) AS {name}"));
            }
        }
        columns.push("  r.origin AS record_origin, r.problems AS record_problems, r.item_id, r.raw_id".to_string());
        format!("CREATE VIEW {} AS\nSELECT\n{}\nFROM records r WHERE r.collection = '{}'", self.view(), columns.join(",\n"), self.id)
    }
}

/// An id that is safe as a bare SQL identifier.
pub fn check_id(what: &str, id: &str) -> Result<(), String> {
    let mut chars = id.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && id.len() <= MAX_ID
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !ok {
        return Err(format!("{what} '{id}' must be 1 to {MAX_ID} of a-z, 0-9 and '_', starting with a letter"));
    }
    Ok(())
}

/// A three-letter currency code in upper case; `RMB` is a common name for CNY.
pub fn currency_code(written: &str) -> Option<String> {
    let code = written.trim().to_ascii_uppercase();
    let ok = code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase());
    ok.then(|| if code == "RMB" { "CNY".to_string() } else { code })
}

fn line(what: &str, text: &str, max: usize) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if text.chars().count() > max {
        return Err(format!("{what} is longer than {max} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("{what} contains a line break or another control character"));
    }
    Ok(text.to_string())
}

fn optional_line(what: &str, text: Option<String>, max: usize) -> Result<Option<String>, String> {
    text.map(|t| line(what, &t, max)).transpose()
}

impl CollectionEntry {
    /// The entry as a collection, or what is wrong with it.
    pub(crate) fn check(self, pack: &str) -> Result<Collection, String> {
        check_id("id", &self.id)?;
        let display = line("display", &self.display, MAX_DISPLAY)?;
        let display_zh = optional_line("display_zh", self.display_zh, MAX_DISPLAY)?;
        let description = optional_line("description", self.description, MAX_DESCRIPTION)?;
        if !CATEGORIES.contains(&self.category.as_str()) {
            return Err(format!("category '{}' must be one of {}", self.category, CATEGORIES.join(", ")));
        }
        if self.fields.is_empty() {
            return Err("has no fields: add at least one [[collection.field]]".into());
        }
        if self.fields.len() > MAX_FIELDS {
            return Err(format!("has {} fields; at most {MAX_FIELDS} are allowed", self.fields.len()));
        }
        let mut fields: Vec<Field> = Vec::with_capacity(self.fields.len());
        // Column → the field it belongs to.
        let mut columns: Vec<(String, String)> = Vec::new();
        for (i, entry) in self.fields.into_iter().enumerate() {
            let label = format!("field {} ({})", i + 1, entry.id);
            let field = entry.check().map_err(|problem| format!("{label}: {problem}"))?;
            if fields.iter().any(|f| f.id == field.id) {
                return Err(format!("{label}: the id '{}' is used twice", field.id));
            }
            for (suffix, _) in field.kind.columns() {
                let name = format!("{}{suffix}", field.id);
                if let Some((_, other)) = columns.iter().find(|(c, _)| *c == name) {
                    return Err(format!("{label}: its column '{name}' is already a column of field '{other}'"));
                }
                columns.push((name, field.id.clone()));
            }
            fields.push(field);
        }
        let find = |what: &str, id: &str| {
            fields.iter().find(|f| f.id == id).ok_or_else(|| format!("{what} names '{id}', which is not one of its fields"))
        };
        if self.key.len() > MAX_KEY {
            return Err(format!("key names {} fields; at most {MAX_KEY} are allowed", self.key.len()));
        }
        for (i, id) in self.key.iter().enumerate() {
            find("key", id)?;
            if self.key[..i].contains(id) {
                return Err(format!("key names '{id}' twice"));
            }
        }
        if let Some(time) = &self.time {
            if !matches!(find("time", time)?.kind, FieldType::Date | FieldType::Datetime) {
                return Err(format!("time names '{time}', which is not a date or datetime field"));
            }
        }
        if find("title", &self.title)?.kind != FieldType::Text {
            return Err(format!("title names '{}', which is not a text field", self.title));
        }
        Ok(Collection {
            id: self.id,
            display,
            display_zh,
            description,
            category: self.category,
            key: self.key,
            time: self.time,
            title: self.title,
            fields,
            pack: pack.to_string(),
        })
    }
}

impl FieldEntry {
    fn check(self) -> Result<Field, String> {
        check_id("id", &self.id)?;
        if SQL_WORDS.contains(&self.id.as_str()) || SQL_CLOCK.contains(&self.id.as_str()) {
            return Err(format!("'{}' is a word SQL reserves; choose another id, such as '{}_value'", self.id, self.id));
        }
        for (suffix, _) in self.kind.columns() {
            let name = format!("{}{suffix}", self.id);
            if name.starts_with("record_") || VIEW_COLUMNS.contains(&name.as_str()) {
                return Err(format!("'{name}' is a column every collection has; choose another id"));
            }
        }
        let currency = match (self.kind, self.currency) {
            (_, None) => None,
            (FieldType::Money, Some(c)) => {
                Some(currency_code(&c).ok_or_else(|| format!("currency '{c}' must be a three-letter code such as CNY"))?)
            }
            (_, Some(_)) => return Err("only a money field has a currency".into()),
        };
        if !self.choices.is_empty() && self.kind != FieldType::Text {
            return Err("only a text field has choices".into());
        }
        if self.choices.len() > MAX_CHOICES {
            return Err(format!("has {} choices; at most {MAX_CHOICES} are allowed", self.choices.len()));
        }
        let mut choices: Vec<String> = Vec::with_capacity(self.choices.len());
        for c in &self.choices {
            let c = line("a choice", c, MAX_CHOICE)?;
            if choices.contains(&c) {
                return Err(format!("the choice '{c}' is listed twice"));
            }
            choices.push(c);
        }
        Ok(Field {
            display: line("display", &self.display, MAX_DISPLAY)?,
            display_zh: optional_line("display_zh", self.display_zh, MAX_DISPLAY)?,
            description: optional_line("description", self.description, MAX_DESCRIPTION)?,
            id: self.id,
            kind: self.kind,
            required: self.required,
            currency,
            choices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list is exactly what SQLite refuses, so an id that passes can be
    /// written in a query without quotes.
    #[test]
    fn reserved_words_are_the_ones_sqlite_refuses() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let usable = |word: &str| conn.prepare(&format!("SELECT x.{word} FROM (SELECT 1 AS {word}) x WHERE {word} = 1")).is_ok();
        for word in SQL_WORDS {
            assert!(!usable(word), "{word} works as a column name");
        }
        for word in ["date", "time", "text", "key", "title", "total", "start", "end_time", "row", "number", "status", "type", "name"] {
            assert!(usable(word), "{word} does not work as a column name");
        }
    }
}
