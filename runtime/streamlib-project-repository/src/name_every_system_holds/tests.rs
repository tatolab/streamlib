// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{why_windows_cannot_hold, windows_reads_another_file_at};

#[test]
fn a_name_windows_cannot_hold_is_refused_in_any_segment() {
    for refused in [
        "media/take: two.mp4",
        "media/what?.png",
        "media/a\tb.png",
        "media/trailing.",
        "media/trailing ",
        "trailing /clip.mp4",
        "media/CON",
        "media/nul.txt",
        "aux/clip.mp4",
        "media/com1.tar.gz",
        "media/LPT9",
        "media/com¹.png",
    ] {
        assert!(why_windows_cannot_hold(refused).is_some(), "{refused:?}");
    }
}

#[test]
fn a_name_every_system_holds_is_taken() {
    for taken in [
        "media/intro.mp4",
        "media/Été 2026 (final).mp4",
        "media/.hidden",
        "media/console.txt",
        "media/com10.txt",
        "media/com.txt",
        "media/日本.png",
    ] {
        assert_eq!(why_windows_cannot_hold(taken), None, "{taken:?}");
    }
}

#[test]
fn a_name_windows_reads_as_another_file_is_told_apart() {
    for read_as_another in [
        "tatolab-project.json.",
        "nodes/arm.py ",
        ".tatolab./runtime.json",
        "nodes/arm.py::$DATA",
    ] {
        assert!(
            windows_reads_another_file_at(read_as_another),
            "{read_as_another:?}"
        );
    }
    for read_as_itself in ["nodes/arm.py", ".gitignore", "media/a b.c.png"] {
        assert!(
            !windows_reads_another_file_at(read_as_itself),
            "{read_as_itself:?}"
        );
    }
}
