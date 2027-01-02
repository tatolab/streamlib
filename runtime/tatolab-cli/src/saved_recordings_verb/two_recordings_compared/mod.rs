// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What `tatolab recordings compare` prints: two recordings side by side.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    CompareRecordingsToolResult, ComparedInputValues, ComparedPictures, ComparedShaderBuilds,
    ComparedTimesOfRecordedBlocks, KindOfARecordedRow, LowestAndHighestReading,
    PackageOfARecording, PackageThatDiffers, PicturesOfANodeTogether, SavedRecordingOnTheWire,
    ShaderBuildsOfARecording, TimesOfRecordedBlocks,
};

use super::{line_saying_there_are_more, printable, rendered_milliseconds, rendered_rows_answered};
use crate::verb_output_table::rendered_padded_table;

pub(super) fn rendered_comparison(compared: &CompareRecordingsToolResult) -> String {
    [
        rendered_recordings_and_their_pictures(compared),
        rendered_shader_builds(compared.shader_builds),
        rendered_times(&compared.times, compared.more_times),
        rendered_input_values(compared.input_values.as_ref()),
        rendered_packages(compared.packages_that_differ.as_deref()),
    ]
    .join("\n")
}

fn rendered_recordings_and_their_pictures(compared: &CompareRecordingsToolResult) -> String {
    let CompareRecordingsToolResult { a, b, pictures, .. } = compared;
    let of_both = |what: &str, stated: fn(&SavedRecordingOnTheWire) -> String| {
        [what.to_owned(), stated(a), stated(b), String::new()]
    };
    let ComparedPictures {
        a: pictures_of_a,
        b: pictures_of_b,
        ..
    } = pictures;
    let pictures_of_both =
        |what: &str, stated: fn(&PicturesOfANodeTogether) -> String, difference: Option<String>| {
            let side = |pictures: &Option<_>| pictures.as_ref().map(stated).unwrap_or_default();
            [
                what.to_owned(),
                side(pictures_of_a),
                side(pictures_of_b),
                difference.unwrap_or_default(),
            ]
        };
    rendered_padded_table(&[
        ["", "A", "B", "DIFFERENCE"].map(str::to_owned),
        of_both("Recording", |recording| printable(&recording.name)),
        pictures_of_both("Pictures of", |pictures| printable(&pictures.node), None),
        pictures_of_both(
            "Pictures a second",
            |pictures| format!("{:.2}", pictures.per_second),
            pictures
                .per_second_difference
                .map(|difference| format!("{difference:+.2}")),
        ),
        pictures_of_both(
            "Median gap",
            |pictures| rendered_milliseconds(pictures.median_gap_ns),
            pictures
                .median_gap_ns_difference
                .map(rendered_difference_in_milliseconds),
        ),
        pictures_of_both(
            "99th gap",
            |pictures| rendered_milliseconds(pictures.ninety_ninth_gap_ns),
            pictures
                .ninety_ninth_gap_ns_difference
                .map(rendered_difference_in_milliseconds),
        ),
        of_both("Runtime", |recording| printable(&recording.runtime_version)),
        of_both("Graphics card", |recording| {
            let device = recording.graphics_device.as_ref();
            device.map_or_else(String::new, |device| printable(&device.name))
        }),
        of_both("Driver", |recording| {
            let device = recording.graphics_device.as_ref();
            device.map_or_else(String::new, |device| printable(&device.driver))
        }),
        of_both("Clock", |recording| {
            let card = recording
                .ended
                .as_ref()
                .and_then(|ended| ended.graphics_card);
            rendered_reading(card.and_then(|card| card.clock_mhz), "MHz")
        }),
        of_both("Temperature", |recording| {
            let card = recording
                .ended
                .as_ref()
                .and_then(|ended| ended.graphics_card);
            rendered_reading(card.and_then(|card| card.temperature_celsius), "°C")
        }),
    ])
}

fn rendered_shader_builds(shader_builds: Option<ComparedShaderBuilds>) -> String {
    let Some(ComparedShaderBuilds { a, b }) = shader_builds else {
        return "This runtime does not tell how long either was building shaders.\n".to_owned();
    };
    let side = |name: &str, side: ShaderBuildsOfARecording| match side.build_count {
        0 => format!("no shader was built during {name}"),
        1 => format!(
            "1 shader was built during {name}, for {}",
            rendered_milliseconds(side.under_way_ns)
        ),
        builds => format!(
            "{builds} shaders were built during {name}, for {}",
            rendered_milliseconds(side.under_way_ns)
        ),
    };
    let only_one_was_building = (a.build_count == 0) != (b.build_count == 0);
    let what_it_does = if only_one_was_building {
        " Building slows every node, so the times below may differ for that alone."
    } else {
        ""
    };
    format!(
        "Shaders: {}; {}.{what_it_does}\n",
        side("A", a),
        side("B", b)
    )
}

/// Each row's name two spaces further in than the one it is inside of.
fn rendered_times(times: &[ComparedTimesOfRecordedBlocks], more: bool) -> String {
    let header = [
        "NAME",
        "KIND",
        "NODE",
        "MEDIAN A",
        "MEDIAN B",
        "DIFFERENCE",
        "99TH A",
        "99TH B",
        "DIFFERENCE",
        "COUNT A",
        "COUNT B",
    ]
    .map(str::to_owned);
    let mut depth_of_each = Vec::with_capacity(times.len());
    for row in times {
        let depth = row
            .inside_of
            .and_then(|around| depth_of_each.get(around as usize))
            .map_or(0, |depth_around: &usize| depth_around + 1);
        depth_of_each.push(depth);
    }
    let rows = times.iter().zip(&depth_of_each).map(|(row, depth)| {
        let side = |times: Option<TimesOfRecordedBlocks>,
                    stated: fn(&TimesOfRecordedBlocks) -> String| {
            times.as_ref().map(stated).unwrap_or_default()
        };
        let median = |times: &TimesOfRecordedBlocks| rendered_milliseconds(times.median_lasted_ns);
        let ninety_ninth =
            |times: &TimesOfRecordedBlocks| rendered_milliseconds(times.ninety_ninth_lasted_ns);
        let count = |times: &TimesOfRecordedBlocks| times.block_count.to_string();
        [
            format!("{}{}", "  ".repeat(*depth), printable(&row.name)),
            words_of_the_kind(row.kind).to_owned(),
            row.node.as_deref().map(printable).unwrap_or_default(),
            side(row.a, median),
            side(row.b, median),
            row.median_lasted_ns_difference
                .map_or_else(String::new, rendered_difference_in_milliseconds),
            side(row.a, ninety_ninth),
            side(row.b, ninety_ninth),
            row.ninety_ninth_lasted_ns_difference
                .map_or_else(String::new, rendered_difference_in_milliseconds),
            side(row.a, count),
            side(row.b, count),
        ]
    });
    rendered_rows_answered(header, rows, more)
}

fn rendered_input_values(input_values: Option<&ComparedInputValues>) -> String {
    let Some(ComparedInputValues {
        that_differ,
        nodes_only_in_a,
        nodes_only_in_b,
        more,
    }) = input_values
    else {
        return "One of the two kept no input values: an earlier version made it.\n".to_owned();
    };
    let mut rendered = if that_differ.is_empty() {
        "No input's value differed as they began.\n".to_owned()
    } else {
        let header = ["NODE", "INPUT", "A", "B"].map(str::to_owned);
        let rows = that_differ.iter().map(|input| {
            [
                printable(&input.node),
                printable(&input.input),
                input.a.as_deref().map(printable).unwrap_or_default(),
                input.b.as_deref().map(printable).unwrap_or_default(),
            ]
        });
        rendered_rows_answered(header, rows, false)
    };
    for (side, nodes) in [("A", nodes_only_in_a), ("B", nodes_only_in_b)] {
        if !nodes.is_empty() {
            let nodes: Vec<_> = nodes.iter().map(|node| printable(node)).collect();
            rendered.push_str(&format!("Only in {side}: {}\n", nodes.join(", ")));
        }
    }
    if *more {
        rendered.push_str(&line_saying_there_are_more());
    }
    rendered
}

fn rendered_packages(packages_that_differ: Option<&[PackageThatDiffers]>) -> String {
    match packages_that_differ {
        None => "What packages one of the two ran is not known.\n".to_owned(),
        Some([]) => "Both ran the same packages.\n".to_owned(),
        Some(packages) => {
            let header = ["PACKAGE", "A", "B"].map(str::to_owned);
            let rows = packages.iter().map(|package| {
                let side = |side: &Option<_>| side.as_ref().map(rendered_package);
                [
                    printable(&package.name),
                    side(&package.a).unwrap_or_default(),
                    side(&package.b).unwrap_or_default(),
                ]
            });
            rendered_rows_answered(header, rows, false)
        }
    }
}

fn rendered_package(package: &PackageOfARecording) -> String {
    let mut rendered = printable(&package.version);
    if let Some(commit) = &package.commit {
        let commit: String = printable(commit).chars().take(12).collect();
        rendered.push_str(&format!(" at {commit}"));
    }
    if package.changed_since_its_commit {
        rendered.push_str(" with changes");
    }
    if let Some(folder) = &package.folder {
        rendered.push_str(&format!(" in {}", printable(&folder.to_string_lossy())));
    }
    rendered
}

fn rendered_reading(reading: Option<LowestAndHighestReading>, unit: &str) -> String {
    reading.map_or_else(
        String::new,
        |LowestAndHighestReading { lowest, highest }| format!("{lowest} to {highest} {unit}"),
    )
}

fn rendered_difference_in_milliseconds(nanoseconds: i64) -> String {
    format!("{:+.3} ms", nanoseconds as f64 / 1e6)
}

fn words_of_the_kind(kind: KindOfARecordedRow) -> &'static str {
    match kind {
        KindOfARecordedRow::Node => "node",
        KindOfARecordedRow::Blocks => "step",
        KindOfARecordedRow::GraphicsPasses => "graphics pass",
        KindOfARecordedRow::ComputePasses => "compute pass",
        KindOfARecordedRow::TransferPasses => "transfer pass",
        KindOfARecordedRow::Waits => "wait",
        KindOfARecordedRow::ShaderCompiles => "shader compile",
        KindOfARecordedRow::RequestsHandled => "request handled",
        KindOfARecordedRow::WaitsForLocks => "wait for a lock",
        _ => "",
    }
}

#[cfg(test)]
mod tests;
