// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::read_only_query_of;

#[test]
fn a_query_that_reads_is_run_as_part_of_one_holding_it_to_its_rows() {
    for (query, statement) in [
        ("SELECT 1", "SELECT 1"),
        ("SELECT 1 ; -- done\n", "SELECT 1 "),
        (
            "SELECT ';)' , \")\", [;(] -- it's )\n",
            "SELECT ';)' , \")\", [;(] -- it's )\n",
        ),
        ("SELECT '$@:#' -- $", "SELECT '$@:#' -- $"),
        ("SELECT 'it''s (' /* ; ' */", "SELECT 'it''s (' /* ; ' */"),
        (
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "WITH a AS (SELECT 1) SELECT * FROM a",
        ),
    ] {
        assert_eq!(
            read_only_query_of(query, 5).unwrap(),
            format!("SELECT * FROM (\n{statement}\n) LIMIT 5")
        );
    }
}

#[test]
fn a_query_that_would_leave_the_one_around_it_is_refused() {
    for query in [
        "SELECT 1; DROP VIEW slice",
        "SELECT 1); DROP VIEW slice; SELECT * FROM (SELECT 1",
        "SELECT 1) UNION SELECT * FROM (SELECT 2",
        "SELECT (1",
        "SELECT 'a",
        "SELECT 1 /* never ends",
        "SELECT \"a",
        "SELECT 1\0",
        "SELECT $a(') ); DROP VIEW slice; SELECT * FROM (SELECT 1 WHERE 1 OR $b(')",
        "SELECT @a(') ); DROP VIEW slice; SELECT * FROM (SELECT 1 WHERE 1 OR @b(')",
        "SELECT :a(') ); DROP VIEW slice; SELECT * FROM (SELECT 1 WHERE 1 OR :b(')",
        "SELECT #a(') ); DROP VIEW slice; SELECT * FROM (SELECT 1 WHERE 1 OR #b(')",
        "",
        " ; ",
    ] {
        let refusal = read_only_query_of(query, 5).unwrap_err().to_string();
        assert!(
            refusal.contains("the query is not run"),
            "{query}: {refusal}"
        );
    }
}
