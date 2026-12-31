// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use vulkanalia::vk::{self, Handle as _};

use super::super::BindingResource;
use super::BindingsStagedInOrder;

fn a_view(raw: u64) -> BindingResource {
    BindingResource::StorageImage {
        view: vk::ImageView::from_raw(raw),
    }
}

fn elements_of(staged: &BindingsStagedInOrder, binding: u32) -> Vec<(u32, u64)> {
    staged
        .elements_of(binding)
        .map(|(element, resource)| match resource {
            BindingResource::StorageImage { view } => (element, view.as_raw()),
            _ => unreachable!("every element is a view"),
        })
        .collect()
}

/// Mental-revert: kept in the order they were set, the elements of binding 1
/// would end at the first of binding 2, and one set twice would be there
/// twice.
#[test]
fn elements_set_in_any_order_are_told_by_their_binding_the_last_set_kept() {
    let mut staged = BindingsStagedInOrder::default();
    for (binding, element, raw) in [
        (1, 0, 10),
        (1, 2, 12),
        (2, 1, 21),
        (1, 1, 11),
        (0, 0, 1),
        (1, 2, 13),
    ] {
        staged.set(binding, element, a_view(raw));
    }
    assert_eq!(elements_of(&staged, 0), [(0, 1)]);
    assert_eq!(elements_of(&staged, 1), [(0, 10), (1, 11), (2, 13)]);
    assert_eq!(elements_of(&staged, 2), [(1, 21)]);
    assert_eq!(elements_of(&staged, 3), []);
    assert!(staged.first_element_of(1).is_some());
    assert!(
        staged.first_element_of(2).is_none(),
        "binding 2 has only element 1"
    );
}
