// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::core::{Error, Result};

/// The query that answers at most `most_rows` rows of `query`, which as a part of another query
/// can be no statement but one that reads. Refused when it is more than one statement or ends one
/// of its parts early or never. Perfetto's functions that define a function or import a module
/// still run, and what they define ends with the program that ran the query.
pub(super) fn read_only_query_of(query: &str, most_rows: u32) -> Result<String> {
    let one_statement = the_one_statement_of(query)
        .map_err(|why| Error::Configuration(format!("the query is not run: {why}")))?;
    // On a line of its own, so a comment ending the query does not reach past it.
    Ok(format!(
        "SELECT * FROM (\n{one_statement}\n) LIMIT {most_rows}"
    ))
}

/// `query` without the semicolon that ends it, or why it is not one whole statement.
fn the_one_statement_of(query: &str) -> std::result::Result<&str, &'static str> {
    let mut open_parentheses = 0_u32;
    let mut statement_ends_at = None;
    let mut rest = query;
    while let Some(character) = rest.chars().next() {
        let at = query.len() - rest.len();
        let after = &rest[character.len_utf8()..];
        if rest.starts_with("--") {
            rest = rest.find('\n').map_or("", |line_end| &rest[line_end..]);
            continue;
        }
        if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment
                .split_once("*/")
                .ok_or("a comment in it never ends")?
                .1;
            continue;
        }
        if statement_ends_at.is_some() && !character.is_whitespace() {
            return Err("it is more than one statement");
        }
        rest = match character {
            '\'' | '"' | '`' => after_the_quote(after, character)?,
            '[' => after_the_quote(after, ']')?,
            '\0' => return Err("it holds a null character"),
            // SQLite reads a variable's name on through quotes and parentheses.
            '$' | '@' | ':' | '#' => {
                return Err("it holds `$`, `@`, `:` or `#` outside a quote");
            }
            '(' => {
                open_parentheses += 1;
                after
            }
            ')' => {
                open_parentheses = open_parentheses
                    .checked_sub(1)
                    .ok_or("it closes a parenthesis it did not open")?;
                after
            }
            ';' => {
                statement_ends_at = Some(at);
                after
            }
            _ => after,
        };
    }
    if open_parentheses > 0 {
        return Err("it opens a parenthesis it does not close");
    }
    let statement = &query[..statement_ends_at.unwrap_or(query.len())];
    if statement.trim().is_empty() {
        return Err("it is empty");
    }
    Ok(statement)
}

/// What follows the quote `quoted` is inside of. A doubled quote, which stands for one, reads as
/// one quote ending and another beginning.
fn after_the_quote(quoted: &str, ended_by: char) -> std::result::Result<&str, &'static str> {
    quoted
        .split_once(ended_by)
        .map(|(_, after)| after)
        .ok_or("a quote in it never ends")
}

#[cfg(test)]
mod tests;
