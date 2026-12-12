// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::borrow::Cow;

use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Longest name the cast keeps, in characters — a DNS label's bound.
pub const EXPOSED_NAME_MAXIMUM_LENGTH: usize = 63;

/// The character a cast puts in place of each run of characters it does not keep.
pub const EXPOSED_NAME_REPLACEMENT_CHARACTER: char = '-';

/// How many hex digits of SHA-256 over a cast too long to keep whole end what is kept of it.
pub const EXPOSED_NAME_CUT_HASH_HEX_DIGITS: usize = 6;

/// A name whose cast is empty, `.` or `..`, so it can name nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "the name `{name}` casts to `{cast}`, which cannot name anything — a name has to keep \
     at least one of a-z 0-9 - . _ ~ once lowercased with its accents dropped, and cannot \
     be `.` or `..`"
)]
pub struct ExposedNameCastsToNothingError {
    /// The name as it was given.
    pub name: String,
    /// What the cast made of it.
    pub cast: String,
}

/// Cast `name` to lowercase RFC 3986 unreserved characters (`a-z 0-9 - . _ ~`).
///
/// Accents are dropped, every other character becomes `-`, runs of `-` collapse,
/// `-` is trimmed from both ends. A cast longer than [`EXPOSED_NAME_MAXIMUM_LENGTH`]
/// keeps its start and ends in `-` and the first [`EXPOSED_NAME_CUT_HASH_HEX_DIGITS`]
/// hex digits of SHA-256 over the whole cast, so two long names sharing a start, a comp's
/// node names among them, never cut to one. A name casting to empty, `.` or `..` is
/// refused. A name already in cast form comes back borrowed, so a lookup on the
/// per-bag path allocates nothing.
pub fn cast_exposed_name_to_url_safe(
    name: &str,
) -> Result<Cow<'_, str>, ExposedNameCastsToNothingError> {
    if is_in_exposed_name_cast_form(name) {
        return Ok(Cow::Borrowed(name));
    }
    // Every character pushed is ASCII, so a byte truncate cuts on a character.
    let mut cast = String::with_capacity(name.len().min(EXPOSED_NAME_MAXIMUM_LENGTH));
    let lowercased_without_accents = name
        .nfkd()
        .filter(|character| !is_combining_mark(*character))
        .flat_map(char::to_lowercase);
    for character in lowercased_without_accents {
        if is_rfc_3986_unreserved(character) && character != EXPOSED_NAME_REPLACEMENT_CHARACTER {
            cast.push(character);
        } else if !cast.is_empty() && !cast.ends_with(EXPOSED_NAME_REPLACEMENT_CHARACTER) {
            cast.push(EXPOSED_NAME_REPLACEMENT_CHARACTER);
        }
    }
    while cast.ends_with(EXPOSED_NAME_REPLACEMENT_CHARACTER) {
        cast.pop();
    }
    if cast.len() > EXPOSED_NAME_MAXIMUM_LENGTH {
        cast = cut_to_the_bound_ending_in_its_hash(cast);
    }

    if cast_names_nothing(&cast) {
        return Err(ExposedNameCastsToNothingError {
            name: name.to_string(),
            cast,
        });
    }
    Ok(Cow::Owned(cast))
}

/// The start of `cast` that fits the bound beside `-` and the hash of the whole of it.
fn cut_to_the_bound_ending_in_its_hash(mut cast: String) -> String {
    let hash: String = Sha256::digest(cast.as_bytes())
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .take(EXPOSED_NAME_CUT_HASH_HEX_DIGITS)
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect();
    cast.truncate(EXPOSED_NAME_MAXIMUM_LENGTH - EXPOSED_NAME_CUT_HASH_HEX_DIGITS - 1);
    while cast.ends_with(EXPOSED_NAME_REPLACEMENT_CHARACTER) {
        cast.pop();
    }
    cast.push(EXPOSED_NAME_REPLACEMENT_CHARACTER);
    cast.push_str(&hash);
    cast
}

/// Whether `name` is already what the cast makes of it.
pub fn is_in_exposed_name_cast_form(name: &str) -> bool {
    name.len() <= EXPOSED_NAME_MAXIMUM_LENGTH
        && !cast_names_nothing(name)
        && name.chars().all(is_rfc_3986_unreserved)
        && !name.starts_with(EXPOSED_NAME_REPLACEMENT_CHARACTER)
        && !name.ends_with(EXPOSED_NAME_REPLACEMENT_CHARACTER)
        && !name.contains("--")
}

fn cast_names_nothing(cast: &str) -> bool {
    matches!(cast, "" | "." | "..")
}

fn is_rfc_3986_unreserved(character: char) -> bool {
    character.is_ascii_lowercase()
        || character.is_ascii_digit()
        || matches!(character, '-' | '.' | '_' | '~')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct ExposedNameCastCase {
        name: String,
        #[serde(default)]
        cast: Option<String>,
        #[serde(default)]
        refused: bool,
    }

    #[test]
    fn every_shared_fixture_case_casts_as_written() {
        let cases: Vec<ExposedNameCastCase> = serde_json::from_str(include_str!(
            "../../../runtime/streamlib-engine/tests/fixtures/exposed_name_cast_cases.json"
        ))
        .expect("the shared cast fixture parses");
        assert!(!cases.is_empty());
        for case in cases {
            let outcome = cast_exposed_name_to_url_safe(&case.name);
            if case.refused {
                assert!(
                    outcome.is_err(),
                    "{:?} should be refused, got {outcome:?}",
                    case.name
                );
            } else {
                let expected_cast = case.cast.expect("an unrefused case names its cast");
                assert_eq!(
                    outcome.ok().as_deref(),
                    Some(expected_cast.as_str()),
                    "{:?} cast differently from the fixture",
                    case.name
                );
                assert!(
                    matches!(
                        cast_exposed_name_to_url_safe(&expected_cast).unwrap(),
                        Cow::Borrowed(borrowed) if borrowed == expected_cast
                    ),
                    "{expected_cast:?} is a cast, so it must cast to itself without allocating"
                );
            }
        }
    }
}
