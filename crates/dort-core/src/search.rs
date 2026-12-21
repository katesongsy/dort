//! Literal substring queries for saved history and copies.
use crate::{Error, Result};

const SEPARATOR: char = '\u{1f}';

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query(String);

impl Query {
    pub fn parse(text: &str) -> Result<Option<Self>> {
        if text.is_empty() {
            return Ok(None);
        }
        if text.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "Search cannot contain control characters.".into(),
            ));
        }
        if text.chars().count() < 3 {
            return Err(Error::Invalid(
                "Enter at least 3 characters to search.".into(),
            ));
        }
        Ok(Some(Self(text.to_owned())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn matches(&self, field: &str) -> bool {
        field.to_lowercase().contains(&self.0.to_lowercase())
    }

    pub(crate) fn phrase(&self) -> String {
        format!("\"{}\"", self.0.to_lowercase().replace('"', "\"\""))
    }
}

pub(crate) fn document<'a>(fields: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = String::new();
    for field in fields {
        if !text.is_empty() {
            text.push(SEPARATOR);
        }
        text.extend(field.to_lowercase().chars().map(
            |ch| {
                if ch.is_control() { SEPARATOR } else { ch }
            },
        ));
    }
    text
}

#[cfg(test)]
pub(crate) fn explain(db: &rusqlite::Connection, sql: &str, args: impl rusqlite::Params) -> String {
    let mut stmt = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let plan = stmt
        .query_map(args, |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join("\n");
    eprintln!("{plan}");
    plan
}
