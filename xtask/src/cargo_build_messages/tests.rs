// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn each_built_target_is_read_and_everything_else_passed_over() {
    let messages = r#"{"reason":"build-script-executed","package_id":"x"}
not a message
{"reason":"compiler-artifact","target":{"name":"a_library"},"filenames":["/t/a.dll.lib","/t/a.dll"],"executable":null}
{"reason":"compiler-artifact","target":{"name":"a-program"},"filenames":["/t/p"],"executable":"/t/p"}
{"reason":"compiler-artifact"}
{"reason":"build-finished","success":true}"#;
    let built = |name: &str, executable: Option<&str>, files: &[&str]| BuiltCargoTarget {
        name: name.to_owned(),
        executable: executable.map(PathBuf::from),
        files: files.iter().map(PathBuf::from).collect(),
    };
    assert_eq!(
        targets_cargo_built(messages).collect::<Vec<_>>(),
        [
            built("a_library", None, &["/t/a.dll.lib", "/t/a.dll"]),
            built("a-program", Some("/t/p"), &["/t/p"]),
            built("", None, &[]),
        ]
    );
}
