// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn the_spellings_found_in(text: &str) -> Vec<(String, String)> {
    british_spellings_in_text(&BritishSpellingFinder::new().unwrap(), "a/file.rs", 1, text)
        .into_iter()
        .map(|finding| (finding.as_written, finding.american))
        .collect()
}

fn pair(as_written: &str, american: &str) -> (String, String) {
    (as_written.to_owned(), american.to_owned())
}

#[test]
fn a_british_spelling_is_found_in_each_case_and_inside_identifiers() {
    assert_eq!(
        the_spellings_found_in("let colour_space = ColourGrade::new(HDR_COLOUR); recoloured"),
        vec![
            pair("COLOUR", "COLOR"),
            pair("Colour", "Color"),
            pair("colour", "color"),
            pair("colour", "color"),
        ]
    );
}

#[test]
fn the_longest_spelling_at_a_place_is_the_one_reported() {
    assert_eq!(
        the_spellings_found_in("it was catalogued and centred"),
        vec![pair("catalogued", "cataloged"), pair("centred", "centered")]
    );
}

#[test]
fn an_ise_ending_is_found_after_any_prefix() {
    assert_eq!(
        the_spellings_found_in("deserialised, reinitialise, an optimiser, normalisation"),
        vec![
            pair("initialise", "initialize"),
            pair("normalisation", "normalization"),
            pair("optimiser", "optimizer"),
            pair("serialised", "serialized"),
        ]
    );
}

#[test]
fn a_whole_word_spelling_is_found_only_as_a_word_or_identifier_part() {
    assert_eq!(
        the_spellings_found_in("grey solid_grey HALO_GREY oneGrey"),
        vec![
            pair("GREY", "GRAY"),
            pair("Grey", "Gray"),
            pair("grey", "gray"),
            pair("grey", "gray"),
        ]
    );
    assert!(the_spellings_found_in("a programmer analyses the greyhound").is_empty());
}

#[test]
fn letters_that_change_case_partway_are_no_word() {
    assert!(the_spellings_found_in("propertyRead; KernelItRegistered").is_empty());
}

#[test]
fn american_spelling_and_the_words_that_only_look_alike_pass() {
    assert!(
        the_spellings_found_in(
            "color behavior gray center license normalize canceled emphasis realistic organism \
             promise exercise characteristic analyses"
        )
        .is_empty()
    );
}

#[test]
fn names_other_people_own_pass() {
    assert!(
        the_spellings_found_in(
            "flags.set_separate_colour_plane_flag(1); vui.colour_primaries; token.cancelled().await; \
             \"notifications/cancelled\"; except asyncio.CancelledError"
        )
        .is_empty()
    );
    assert_eq!(
        the_spellings_found_in("vui.colour_primaries and colour"),
        vec![pair("colour", "color")]
    );
}

#[test]
fn a_pins_former_names_pass() {
    assert!(the_spellings_found_in("Annotated[float, FormerlyNamed(\"colour\")]").is_empty());
}

#[test]
fn third_party_text_and_the_changelog_are_not_read() {
    for path in [
        "vendor/x/src/lib.rs",
        "CHANGELOG.md",
        "packages/a/THIRD-PARTY-NOTICES.md",
        "packages/a/THIRD-PARTY-NOTICES.appendix.md",
        "Cargo.lock",
        ALLOWED_SPELLINGS_FILE_WORKSPACE_PATH,
    ] {
        assert!(!is_read_by_this_gate(path), "{path}");
    }
    assert!(is_read_by_this_gate(
        "packages/a/THIRD-PARTY-NOTICES.preamble.md"
    ));
    assert!(is_read_by_this_gate("runtime/streamlib-engine/src/lib.rs"));
}

#[test]
fn an_allowed_spelling_passes_only_in_its_own_file() {
    let allowed = AllowedBritishSpellings::parse(
        "# a comment\n\nruntime/a/golden.json colour  # the saved key\n",
    )
    .unwrap();
    assert!(allowed.allows("runtime/a/golden.json", "Colour"));
    assert!(!allowed.allows("runtime/a/other.json", "colour"));
    assert!(!allowed.allows("runtime/a/golden.json", "centre"));
}

#[test]
fn a_malformed_allowed_spellings_line_is_refused_by_its_line_number() {
    let refusal = AllowedBritishSpellings::parse("one/path\n").unwrap_err();
    assert!(refusal.to_string().contains(":1:"), "{refusal}");
}

/// A past tense spelled with a British `-t` is found as a whole word, and the American `-ed`
/// is not.
///
/// Mental-revert: without them, `misspelt` reached a merged comment unnoticed.
#[test]
fn a_british_past_tense_ending_in_t_is_found() {
    let mut found = the_spellings_found_in(
        "a misspelt name, learnt and spelt; misspelled, learned and spelled",
    );
    found.sort();
    assert_eq!(
        found,
        vec![
            pair("learnt", "learned"),
            pair("misspelt", "misspelled"),
            pair("spelt", "spelled"),
        ]
    );
}
