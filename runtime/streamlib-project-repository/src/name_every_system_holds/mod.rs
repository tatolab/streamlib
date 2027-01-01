// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The names a file or folder of a project may be given, so a project made on one system opens on
//! every other: Windows holds the fewest.

/// The device names Windows keeps, whatever extension follows them.
#[cfg(feature = "history")]
const NAMES_WINDOWS_KEEPS_FOR_DEVICES: [&str; 6] =
    ["con", "prn", "aux", "nul", "conin$", "conout$"];

/// The device names Windows keeps with a digit after them, the superscripts one to three included.
#[cfg(feature = "history")]
const NUMBERED_NAMES_WINDOWS_KEEPS_FOR_DEVICES: [&str; 2] = ["com", "lpt"];

/// Why Windows cannot hold a file or folder at `path`, which is `/`-separated; `None` when every
/// system can.
#[cfg(feature = "history")]
pub(crate) fn why_windows_cannot_hold(path: &str) -> Option<&'static str> {
    path.split('/').find_map(why_windows_cannot_hold_the_name)
}

/// Refuse `path` with what `refusal` makes of why Windows cannot hold it.
#[cfg(feature = "history")]
pub(crate) fn refuse_unless_every_system_holds<Refusal>(
    path: &str,
    refusal: impl FnOnce(&'static str) -> Refusal,
) -> Result<(), Refusal> {
    why_windows_cannot_hold(path).map_or(Ok(()), |why| Err(refusal(why)))
}

/// Whether Windows reads `path`, `/`-separated, as another file than the one it spells: it drops the
/// dots and spaces a name ends in, and reads what follows a `:` as a stream of the file before it.
pub(crate) fn windows_reads_another_file_at(path: &str) -> bool {
    path.split('/')
        .any(|name| name.ends_with(['.', ' ']) || name.contains(':'))
}

#[cfg(feature = "history")]
macro_rules! why_and_where_a_project_opens {
    ($why:literal) => {
        concat!($why, ", and a project opens on every system")
    };
}

#[cfg(feature = "history")]
fn why_windows_cannot_hold_the_name(name: &str) -> Option<&'static str> {
    if name.contains(['<', '>', ':', '"', '|', '?', '*']) {
        return Some(why_and_where_a_project_opens!(
            "Windows cannot hold a name with any of `< > : \" | ? *`"
        ));
    }
    if name.contains(|character: char| u32::from(character) < 32) {
        return Some(why_and_where_a_project_opens!(
            "Windows cannot hold a name with a control character"
        ));
    }
    if name.ends_with(['.', ' ']) {
        return Some(why_and_where_a_project_opens!(
            "Windows cannot hold a name ending in a dot or a space"
        ));
    }
    is_a_device_name(name).then_some(why_and_where_a_project_opens!(
        "Windows keeps that name for a device, such as `con`, `nul` or `com1`"
    ))
}

#[cfg(feature = "history")]
fn is_a_device_name(name: &str) -> bool {
    let before_the_first_dot = name.split('.').next().unwrap_or(name);
    let stem = before_the_first_dot
        .trim_end_matches(' ')
        .to_ascii_lowercase();
    NAMES_WINDOWS_KEEPS_FOR_DEVICES.contains(&stem.as_str())
        || NUMBERED_NAMES_WINDOWS_KEEPS_FOR_DEVICES
            .iter()
            .filter_map(|device| stem.strip_prefix(device))
            .any(|number| {
                matches!(
                    number,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

#[cfg(all(test, feature = "history"))]
mod tests;
