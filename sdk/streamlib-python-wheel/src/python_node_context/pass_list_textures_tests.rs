// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a pass list's stand-in for a texture held under a name reads back as.

use super::pass_list_textures::{
    PassListIdentity, StandInNamed, TemporalHistoryView, what_a_stand_in_names_as,
};

/// A transient's and each view of a history's stand-in read back as what
/// it names, as the declaration named it; a surface id and an export's
/// stand-in name no texture held under a name.
#[test]
fn a_stand_in_reads_back_as_the_texture_it_names() {
    let list = PassListIdentity::of_a_new_list();
    let transient = list.stand_in_of(format_args!("transient:bloom: down 0"));
    assert_eq!(
        what_a_stand_in_names_as(&transient),
        Some(StandInNamed::Transient("bloom: down 0"))
    );
    for view in [TemporalHistoryView::Previous, TemporalHistoryView::Current] {
        let history = list.stand_in_of(format_args!(
            "history:anti-aliasing light:{}",
            view.stand_in_name()
        ));
        assert_eq!(
            what_a_stand_in_names_as(&history),
            Some(StandInNamed::History {
                name: "anti-aliasing light",
                view
            })
        );
    }
    assert_eq!(
        what_a_stand_in_names_as(&transient).map(|named| named.as_a_refusal_names_it()),
        Some("the transient `bloom: down 0`".to_string())
    );
    assert_eq!(what_a_stand_in_names_as("surface-7"), None);
    assert_eq!(
        what_a_stand_in_names_as(&list.stand_in_of(format_args!("export:ring-1"))),
        None
    );
}
