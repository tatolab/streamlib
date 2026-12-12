// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every verb that reaches the machine's runtime does so through one socket at a fixed path, and
//! with nothing answering there refuses at once, naming it and how to start a runtime: no verb
//! starts one. The registry's verb and flags, `tap` and `exchange` are gone, and asking for them
//! is a usage error. The holder line is the in-crate tests'.

mod common;

use common::tatolab_binary_run::{run_tatolab_reading_no_runtime_directory, standard_error_text};

#[test]
fn the_retired_verbs_and_flags_are_usage_errors() {
    for (retired_arguments, named_in_the_usage_error) in [
        (&["nodes"][..], "unrecognized subcommand 'nodes'"),
        (&["open", "--play"][..], "unexpected argument '--play'"),
        (&["play"][..], "unrecognized subcommand 'play'"),
        (&["stop"][..], "unrecognized subcommand 'stop'"),
        (
            &["graph", "--node", "rig"][..],
            "unexpected argument '--node'",
        ),
        (
            &["tap", "rig/cam/video", "--project", "cam"][..],
            "unrecognized subcommand 'tap'",
        ),
        (
            &["logs", "--node", "rig"][..],
            "unexpected argument '--node'",
        ),
        (
            &["exchange", "s#1", "--out", "frames"][..],
            "unrecognized subcommand 'exchange'",
        ),
        (
            &["mcp", "--node", "rig"][..],
            "unexpected argument '--node'",
        ),
        (
            &["logs", "--count", "4"][..],
            "unexpected argument '--count'",
        ),
        (
            &["start", "--dir", "."][..],
            "unrecognized subcommand 'start'",
        ),
        (&["run"][..], "unrecognized subcommand 'run'"),
        (&["dev", "-f", "x.py"][..], "unexpected argument '-f'"),
        (
            &["dev", "--name", "cam"][..],
            "unexpected argument '--name'",
        ),
    ] {
        let refused = run_tatolab_reading_no_runtime_directory(retired_arguments);

        assert_eq!(refused.status.code(), Some(2), "{retired_arguments:?}");
        let usage_error = standard_error_text(&refused);
        assert!(
            usage_error.contains(named_in_the_usage_error),
            "{retired_arguments:?}: {usage_error}"
        );
    }
}

#[cfg(any(target_os = "linux", feature = "machine-directories-under-a-test-root"))]
mod against_an_isolated_machine {
    use super::common::isolated_machine_directories::IsolatedMachineDirectories;
    use super::common::tatolab_binary_run::{standard_error_text, standard_output_text};

    #[test]
    fn with_no_runtime_every_verb_fails_at_once_naming_the_socket_and_how_to_start_one() {
        let isolated_machine_directories = IsolatedMachineDirectories::new();
        let scratch_directory = tempfile::tempdir().unwrap();
        let project_directory = scratch_directory.path().to_str().unwrap();
        let expected_refusal_line = format!(
            "error: no runtime is running on this machine: nothing answers at {}. Start one by \
             opening Tato Studio, or by running `tatolabd` in a terminal.",
            isolated_machine_directories
                .local_api_socket_path()
                .display()
        );

        for verb_arguments in [
            &["open", "--dir", project_directory][..],
            &["close", "--dir", project_directory][..],
            &["reload", "--dir", project_directory][..],
            &["dev", "--dir", project_directory][..],
            &["rm", "--dir", project_directory][..],
            &["projects"][..],
            &["graph"][..],
            &["graph", "--project", "camera"][..],
            &["logs", "--project", "camera"][..],
            &["logs", "--project", "camera", "-f"][..],
            &["mcp"][..],
        ] {
            let refused = isolated_machine_directories.run_tatolab(verb_arguments);

            assert_eq!(refused.status.code(), Some(1), "{verb_arguments:?}");
            assert_eq!(standard_output_text(&refused), "", "{verb_arguments:?}");
            let standard_error = standard_error_text(&refused);
            let refusal_lines: Vec<&str> = standard_error.lines().collect();
            assert_eq!(
                refusal_lines.len(),
                1,
                "{verb_arguments:?}: {standard_error}"
            );
            if cfg!(feature = "machine-directories-under-a-test-root") {
                assert_eq!(
                    refusal_lines[0], expected_refusal_line,
                    "{verb_arguments:?}"
                );
            } else {
                // The real machine's lock may name a holder serving another user.
                assert!(
                    refusal_lines[0].starts_with(&expected_refusal_line),
                    "{verb_arguments:?}: {standard_error}"
                );
            }
        }
    }
}
