// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo xtask check-american-spelling`: the gate that fails a British spelling anywhere in the
//! repository's own text, and in its file paths. Code, comments, docs, strings, node and pin
//! names and the wire are all written in American English: `color`, `behavior`, `gray`,
//! `center`, `license`, `normalize`, `canceled`.
//!
//! A British spelling is found inside identifiers too, split as a person reads them:
//! `colour_space`, `ColourGrade`, `COLOUR_SPACE` and `recoloured` all fail. A spelling whose
//! letters change case partway (`propertyRead` holds `tyRe`) is not a word, and passes.
//!
//! What other people named passes: the ITU-T H.264 and H.265 syntax elements the Vulkan Video
//! headers copy (`colour_primaries`), tokio's and asyncio's `cancelled`, the Web Audio API's
//! `AnalyserNode`, and the Model Context Protocol's `notifications/cancelled`. So does a pin's former name, which a saved project still
//! uses. Third-party text is not read: `vendor/`, the generated `THIRD-PARTY-NOTICES.md` files and
//! the `THIRD-PARTY-NOTICES.appendix.md` files that reproduce licenses byte for byte, the
//! changelog written from past commit titles, and lock files. Anything else is named in
//! [`ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH`], one file and one British spelling per line.

mod british_spellings;

#[cfg(test)]
mod tests;

use aho_corasick::AhoCorasick;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use british_spellings::{BritishSpelling, WhereItIsFound, every_british_spelling};

/// Every British spelling, and the one automaton that finds them all in a line.
pub(crate) struct BritishSpellingFinder {
    spellings: Vec<BritishSpelling>,
    automaton: AhoCorasick,
}

impl BritishSpellingFinder {
    pub(crate) fn new() -> Result<Self> {
        let spellings = every_british_spelling();
        let automaton = AhoCorasick::new(spellings.iter().map(|spelling| &spelling.british))
            .context("the British spellings build no automaton")?;
        Ok(Self {
            spellings,
            automaton,
        })
    }
}

const GATE_NAME: &str = "check-american-spelling";

/// The file naming each British spelling one file may keep, as `<path> <spelling>` lines.
pub const ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH: &str = "lint-exceptions/british-spelling.txt";

/// The directory this gate's own source lives in, which spells out every British word it refuses.
const THIS_GATES_SOURCE_DIRECTORY: &str = "xtask/src/check_american_spelling/";

/// Names other people own, kept as they spell them wherever they appear.
const NAMES_OTHERS_OWN: &[&str] = &[
    // ITU-T H.264 and H.265 syntax elements, and the Vulkan Video std fields that copy them.
    "separate_colour_plane_flag",
    "colour_primaries",
    "colour_description_present_flag",
    "colour_description_present",
    "mastering_display_colour_volume",
    "colour_plane_id",
    "residual_adaptive_colour_transform_enabled_flag",
    // GitHub Actions' status function.
    "!cancelled()",
    "${{ cancelled()",
    // tokio-util's `CancellationToken`, tokio's `JoinError` and Python's asyncio.
    ".cancelled(",
    ".cancelled_owned(",
    "is_cancelled",
    "CancelledError",
    // The WAI-ARIA attribute, and its DOM property.
    "aria-labelledby",
    "ariaLabelledBy",
    // The Web Audio API.
    "createAnalyser",
    "AnalyserNode",
    // The Model Context Protocol's cancel notification, and rmcp's error for it.
    "notifications/cancelled",
    "ServerInitializeError::Cancelled",
];

/// Text on a line that names a pin's former names, which a saved project still uses.
const MARKS_OF_A_PINS_FORMER_NAMES: &[&str] = &["FormerlyNamed(", "former_names"];

/// One British spelling found in a file or its path.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BritishSpellingFound {
    pub repository_path: String,
    /// The 1-based line it is on; 0 for the file's path.
    pub line_number: usize,
    pub as_written: String,
    pub american: String,
}

/// Run the gate over every file the repository tracks or would track.
pub fn run(workspace_root: &Path) -> Result<()> {
    let allowed = read_the_allowed_spellings(workspace_root)?;
    let repository_paths = crate::list_repository_files_under(workspace_root, ".")?;
    let finder = BritishSpellingFinder::new()?;

    let mut files_scanned = 0usize;
    let mut found: Vec<BritishSpellingFound> = Vec::new();
    for repository_path in &repository_paths {
        if !is_read_by_this_gate(repository_path) {
            continue;
        }
        found.extend(
            british_spellings_in_text(&finder, repository_path, 0, repository_path)
                .into_iter()
                .filter(|finding| !allowed.allows(repository_path, &finding.as_written)),
        );
        let Ok(text) = std::fs::read_to_string(workspace_root.join(repository_path)) else {
            // Not UTF-8, or gone from the worktree since `git ls-files` listed it.
            continue;
        };
        files_scanned += 1;
        for (line_index, line) in text.lines().enumerate() {
            found.extend(
                british_spellings_in_text(&finder, repository_path, line_index + 1, line)
                    .into_iter()
                    .filter(|finding| !allowed.allows(repository_path, &finding.as_written)),
            );
        }
    }

    crate::ensure_source_walking_gate_read_source(
        GATE_NAME,
        "the repository",
        files_scanned,
        "a British spelling to land",
    )?;

    let failure_lines: Vec<String> = found
        .iter()
        .map(|finding| {
            let place = if finding.line_number == 0 {
                format!("{} (its path)", finding.repository_path)
            } else {
                format!("{}:{}", finding.repository_path, finding.line_number)
            };
            format!(
                "{place}: `{}` is British spelling; write `{}`",
                finding.as_written, finding.american
            )
        })
        .collect();
    anyhow::ensure!(
        failure_lines.is_empty(),
        "{GATE_NAME} found {} British spelling(s); this repository is written in American \
         English. A name someone else owns goes in {ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH}:\n{}",
        failure_lines.len(),
        failure_lines.join("\n"),
    );

    tracing::info!("{GATE_NAME}: {files_scanned} files scanned, no British spelling");
    Ok(())
}

/// Whether the gate reads the text of the file at `repository_path`: every file but third-party
/// text, the changelog, lock files and the gate's own lists.
fn is_read_by_this_gate(repository_path: &str) -> bool {
    let file_name = repository_path
        .rsplit('/')
        .next()
        .unwrap_or(repository_path);
    !(repository_path.starts_with("vendor/")
        || repository_path.starts_with(THIS_GATES_SOURCE_DIRECTORY)
        || repository_path == ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH
        || file_name == "CHANGELOG.md"
        || file_name == "THIRD-PARTY-NOTICES.md"
        || file_name == "THIRD-PARTY-NOTICES.appendix.md"
        || file_name.ends_with(".lock"))
}

/// Every British spelling in `text`, which is line `line_number` of `repository_path` (0 for the
/// path itself), but the names others own and a pin's former names.
fn british_spellings_in_text(
    finder: &BritishSpellingFinder,
    repository_path: &str,
    line_number: usize,
    text: &str,
) -> Vec<BritishSpellingFound> {
    if MARKS_OF_A_PINS_FORMER_NAMES
        .iter()
        .any(|mark| text.contains(mark))
    {
        return Vec::new();
    }
    let lowercase = text.to_ascii_lowercase();
    let spans_others_own = spans_of_names_others_own(text);
    // The longest spelling found at each place.
    let mut found_by_start: BTreeMap<usize, BritishSpellingFound> = BTreeMap::new();
    for found_match in finder.automaton.find_overlapping_iter(lowercase.as_str()) {
        let spelling = &finder.spellings[found_match.pattern().as_usize()];
        let (start, end) = (found_match.start(), found_match.end());
        if found_by_start
            .get(&start)
            .is_some_and(|longer| longer.as_written.len() >= end - start)
        {
            continue;
        }
        let as_written = &text[start..end];
        let Some(american) = american_in_the_case_written(as_written, &spelling.american) else {
            continue;
        };
        if spelling.found == WhereItIsFound::AsAWholeWordOrIdentifierPart
            && !stands_as_a_word_or_identifier_part(text, start, end)
        {
            continue;
        }
        if spans_others_own
            .iter()
            .any(|(owned_start, owned_end)| *owned_start <= start && end <= *owned_end)
        {
            continue;
        }
        found_by_start.insert(
            start,
            BritishSpellingFound {
                repository_path: repository_path.to_owned(),
                line_number,
                as_written: as_written.to_owned(),
                american,
            },
        );
    }
    let mut found: Vec<BritishSpellingFound> = found_by_start.into_values().collect();
    found.sort();
    found
}

/// `american` in the case `as_written` is in, `None` when `as_written` is not one word: all
/// lowercase, all uppercase, or capitalized.
fn american_in_the_case_written(as_written: &str, american: &str) -> Option<String> {
    let mut letters = as_written.chars();
    let first = letters.next()?;
    let rest: String = letters.collect();
    if as_written.chars().all(|letter| letter.is_ascii_lowercase()) {
        Some(american.to_owned())
    } else if as_written.chars().all(|letter| letter.is_ascii_uppercase()) {
        Some(american.to_ascii_uppercase())
    } else if first.is_ascii_uppercase() && rest.chars().all(|letter| letter.is_ascii_lowercase()) {
        let mut capitalized = american.to_owned();
        capitalized[..1].make_ascii_uppercase();
        Some(capitalized)
    } else {
        None
    }
}

/// Whether `text[start..end]` is a whole word, or one part of an identifier split at `_`, `-`,
/// a digit or a change to uppercase: `grey`, `solid_grey`, `HALO_GREY`, `oneGrey`.
fn stands_as_a_word_or_identifier_part(text: &str, start: usize, end: usize) -> bool {
    let word = &text[start..end];
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    let is_letter = |character: Option<char>| character.is_some_and(|c| c.is_ascii_alphabetic());
    if word.chars().all(|letter| letter.is_ascii_uppercase()) {
        let is_uppercase =
            |character: Option<char>| character.is_some_and(|c| c.is_ascii_uppercase());
        return !is_uppercase(before) && !is_uppercase(after);
    }
    let starts_a_part = !is_letter(before)
        || (word.starts_with(|c: char| c.is_ascii_uppercase())
            && before.is_some_and(|c| c.is_ascii_lowercase()));
    let ends_a_part = !after.is_some_and(|c| c.is_ascii_lowercase());
    starts_a_part && ends_a_part
}

/// The byte spans of `text` that are names others own.
fn spans_of_names_others_own(text: &str) -> Vec<(usize, usize)> {
    NAMES_OTHERS_OWN
        .iter()
        .flat_map(|name| {
            text.match_indices(name)
                .map(|(start, _)| (start, start + name.len()))
        })
        .collect()
}

/// The British spellings each file may keep, from [`ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH`].
#[derive(Debug, Default)]
pub struct AllowedBritishSpellings {
    lowercase_spellings_by_path: BTreeSet<(String, String)>,
}

impl AllowedBritishSpellings {
    /// Read `<path> <spelling>` lines; `#` starts a comment, and a blank line is skipped.
    pub fn parse(text: &str) -> Result<Self> {
        let mut lowercase_spellings_by_path = BTreeSet::new();
        for (line_index, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split_whitespace();
            let (Some(path), Some(spelling), None) = (fields.next(), fields.next(), fields.next())
            else {
                anyhow::bail!(
                    "{ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH}:{}: `{line}` is not `<path> <spelling>`",
                    line_index + 1
                );
            };
            lowercase_spellings_by_path.insert((path.to_owned(), spelling.to_ascii_lowercase()));
        }
        Ok(Self {
            lowercase_spellings_by_path,
        })
    }

    /// Whether the file at `repository_path` may keep the British spelling `as_written`.
    pub fn allows(&self, repository_path: &str, as_written: &str) -> bool {
        self.lowercase_spellings_by_path
            .contains(&(repository_path.to_owned(), as_written.to_ascii_lowercase()))
    }
}

fn read_the_allowed_spellings(workspace_root: &Path) -> Result<AllowedBritishSpellings> {
    let path = workspace_root.join(ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    AllowedBritishSpellings::parse(&text)
}
