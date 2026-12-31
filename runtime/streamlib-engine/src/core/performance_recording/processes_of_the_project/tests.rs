// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// The process of the number 1 or 2 has moved 1 MB for each time the clock of the test ticked.
fn read_at(
    processes: &mut ProcessesOfTheProject,
    milliseconds: u64,
    those: &[(WhoseProcess, u32)],
) -> Vec<(FigureOfAProcess, u64, f64)> {
    let now = Duration::from_millis(milliseconds);
    let mut figures = Vec::new();
    processes.read(&those.iter().copied().collect(), now, |figure| {
        assert_eq!(figure.whose, WhoseProcess::TheRuntimes);
        figures.push((figure.figure, figure.from_ns / 1_000_000, figure.value));
    });
    figures
}

#[test]
fn what_moved_between_two_readings_is_told_from_the_first_and_a_new_process_begins_anew() {
    use FigureOfAProcess::{Memory, ReadFromDisk, WrittenToDisk};
    thread_local! {
        static MOVED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    let reads: ReadsWhatAProcessUses = |_, process_id| {
        let moved = MOVED.get() + 1_000_000;
        MOVED.set(moved);
        Some(MemoryAndDiskUse {
            memory_bytes: u64::from(process_id) * 1_000_000_000,
            bytes_read: 0,
            bytes_written: moved,
        })
    };
    let mut processes = ProcessesOfTheProject::read_by(Some(reads));
    let the_runtimes = |process_id| [(WhoseProcess::TheRuntimes, process_id)];
    assert!(processes.are_due(Duration::ZERO));
    assert_eq!(
        read_at(&mut processes, 100, &the_runtimes(1)),
        [(Memory, 100, 1.0)]
    );
    assert!(!processes.are_due(Duration::from_millis(349)));
    assert!(processes.are_due(Duration::from_millis(350)));
    assert_eq!(
        read_at(&mut processes, 350, &the_runtimes(1)),
        [
            (Memory, 350, 1.0),
            (ReadFromDisk, 100, 0.0),
            (WrittenToDisk, 100, 4.0)
        ],
        "1 MB in 250 ms"
    );
    assert_eq!(
        read_at(&mut processes, 600, &the_runtimes(2)),
        [(Memory, 600, 2.0)]
    );
    assert_eq!(
        read_at(&mut processes, 850, &[]),
        [
            (Memory, 850, 0.0),
            (ReadFromDisk, 850, 0.0),
            (WrittenToDisk, 850, 0.0)
        ]
    );
    assert_eq!(read_at(&mut processes, 1100, &[]), []);
}
