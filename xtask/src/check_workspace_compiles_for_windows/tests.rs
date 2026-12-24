// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn a_list(entries: &[(&str, WindowsShortfall)]) -> WindowsShortfallByCrateName {
    entries
        .iter()
        .map(|(crate_name, shortfall)| ((*crate_name).to_owned(), *shortfall))
        .collect()
}

fn a_workspace_crate(name: &str, dev_dependency_names: &[&str]) -> WorkspaceCrate {
    WorkspaceCrate {
        name: name.to_owned(),
        dev_dependency_names: dev_dependency_names
            .iter()
            .map(|dependency_name| (*dependency_name).to_owned())
            .collect(),
    }
}

fn names_of<'a>(crates: &[&'a WorkspaceCrate]) -> Vec<&'a str> {
    crates.iter().map(|member| member.name.as_str()).collect()
}

#[test]
fn each_entry_names_a_crate_its_shortfall_and_what_is_missing() {
    let list = parse_the_list(
        "# a comment\n\nengine does-not-compile Unix calls\nclient compiles-with-parts-left-out \
         the lock\n",
    )
    .unwrap();
    assert_eq!(
        list,
        a_list(&[
            ("engine", WindowsShortfall::DoesNotCompile),
            ("client", WindowsShortfall::CompilesWithPartsLeftOut),
        ])
    );
}

#[test]
fn an_entry_missing_a_part_or_named_twice_is_refused_by_name() {
    for malformed in [
        "engine",
        "engine does-not-compile",
        "engine broken Unix calls",
    ] {
        let refusal = parse_the_list(malformed).unwrap_err().to_string();
        assert!(refusal.contains(&format!("`{malformed}`")), "{refusal}");
    }
    let refusal = parse_the_list("engine does-not-compile a\nengine does-not-compile b")
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("names engine twice"), "{refusal}");
}

#[test]
fn the_list_may_lose_an_entry_or_lessen_one_and_never_gain_or_worsen_one() {
    use WindowsShortfall::{CompilesWithPartsLeftOut, DoesNotCompile, TestsDoNotCompile};
    let earlier = a_list(&[
        ("engine", DoesNotCompile),
        ("client", CompilesWithPartsLeftOut),
    ]);

    refuse_a_list_that_grew(&earlier, &earlier).unwrap();
    refuse_a_list_that_grew(&earlier, &a_list(&[("engine", CompilesWithPartsLeftOut)])).unwrap();
    refuse_a_list_that_grew(&earlier, &a_list(&[("engine", TestsDoNotCompile)])).unwrap();
    refuse_a_list_that_grew(&earlier, &a_list(&[])).unwrap();

    for (grown, named) in [
        (a_list(&[("scope", CompilesWithPartsLeftOut)]), "scope"),
        (a_list(&[("client", DoesNotCompile)]), "client"),
        (a_list(&[("client", TestsDoNotCompile)]), "client"),
    ] {
        let refusal = refuse_a_list_that_grew(&earlier, &grown)
            .unwrap_err()
            .to_string();
        assert!(refusal.contains(&format!("grew by: {named}.")), "{refusal}");
    }
}

#[test]
fn an_entry_naming_no_workspace_crate_is_refused_by_name() {
    let refusal = refuse_an_entry_naming_no_workspace_crate(
        &a_list(&[("gone", WindowsShortfall::DoesNotCompile)]),
        &[a_workspace_crate("engine", &[])],
    )
    .unwrap_err()
    .to_string();
    assert!(refusal.ends_with("does not hold: gone"), "{refusal}");
}

#[test]
fn a_crate_with_parts_left_out_is_compiled_and_tests_linking_one_that_fails_wait() {
    let workspace_crates = [
        a_workspace_crate("engine", &[]),
        a_workspace_crate("client", &[]),
        a_workspace_crate("adapter", &["engine"]),
        a_workspace_crate("scope", &["client"]),
        a_workspace_crate("server", &[]),
        a_workspace_crate("command-line", &["server"]),
        a_workspace_crate("tatolab-vulkanalia", &[]),
    ];
    let shortfalls = a_list(&[
        ("engine", WindowsShortfall::DoesNotCompile),
        ("client", WindowsShortfall::CompilesWithPartsLeftOut),
        ("server", WindowsShortfall::TestsDoNotCompile),
    ]);

    let crates_compiled = crates_that_must_compile(&workspace_crates, &shortfalls);
    assert_eq!(
        names_of(&crates_compiled),
        ["client", "adapter", "scope", "server", "command-line"]
    );
    assert_eq!(
        names_of(&crates_whose_tests_must_compile(
            &crates_compiled,
            &shortfalls
        )),
        ["client", "scope", "command-line"]
    );
}

#[test]
fn only_a_dev_dependency_counts_as_one_its_tests_link() {
    let crates = workspace_crates_in(&serde_json::json!({
        "packages": [
            { "id": "adapter-id", "name": "adapter" },
            { "id": "engine-id", "name": "engine" },
            { "id": "serde-id", "name": "serde" },
        ],
        "workspace_members": ["adapter-id"],
        "resolve": { "nodes": [
            { "id": "adapter-id", "deps": [
                { "pkg": "engine-id", "dep_kinds": [{ "kind": "dev" }] },
                { "pkg": "serde-id", "dep_kinds": [{ "kind": null }] },
            ] },
            { "id": "serde-id", "deps": [] },
        ] },
    }))
    .unwrap();
    assert_eq!(crates.len(), 1);
    assert_eq!(crates[0].name, "adapter");
    assert_eq!(
        crates[0].dev_dependency_names,
        BTreeSet::from(["engine".to_owned()])
    );
}
