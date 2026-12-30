// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use std::io::Write;

fn an_archive_holding(archive: &Path, path: &str, contents: &[u8]) {
    let mut writer = zip::ZipWriter::new(std::fs::File::create(archive).unwrap());
    writer
        .start_file(path, zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(contents).unwrap();
    writer.finish().unwrap();
}

#[test]
fn each_archive_is_perfettos_release_of_the_pinned_version() {
    assert_eq!(
        PINNED_PERFETTO_ARCHIVE_FOR_MACOS_AARCH64.url(),
        "https://github.com/google/perfetto/releases/download/v60.0/mac-arm64.zip"
    );
}

#[test]
fn the_program_alone_is_unpacked_over_what_was_there() {
    let scratch = tempfile::tempdir().unwrap();
    let archive = scratch.path().join("perfetto.zip");
    let unpacked = scratch.path().join("unpacked");
    std::fs::create_dir(&unpacked).unwrap();
    std::fs::write(unpacked.join("left over"), "").unwrap();
    an_archive_holding(
        &archive,
        &format!("some-target/{RUNTIME_UNIT_TRACE_PROCESSOR_EXECUTABLE_FILE_NAME}"),
        b"the program",
    );

    let trace_processor = unpack_the_trace_processor(&archive, "some-target", &unpacked).unwrap();

    assert_eq!(std::fs::read(&trace_processor).unwrap(), b"the program");
    assert_eq!(std::fs::read_dir(&unpacked).unwrap().count(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = trace_processor.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
    }
}

#[test]
fn an_archive_without_the_program_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    let archive = scratch.path().join("perfetto.zip");
    an_archive_holding(&archive, "some-target/perfetto", b"another program");

    let refusal =
        unpack_the_trace_processor(&archive, "some-target", &scratch.path().join("unpacked"))
            .unwrap_err();

    assert!(refusal.to_string().contains("trace_processor_shell"));
}
