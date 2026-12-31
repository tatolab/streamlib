// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a draw stages for each element of each binding, in order: a draw of a
//! scene's materials stages hundreds, one after another.

use super::BindingResource;

/// What each element of each binding is set to, by its binding and then its
/// element: element 0 for a binding of one resource.
#[derive(Clone, Default)]
pub(super) struct BindingsStagedInOrder(Vec<((u32, u32), BindingResource)>);

impl BindingsStagedInOrder {
    /// Set `element` of `binding` to `resource`, in place of what it was set
    /// to.
    pub(super) fn set(&mut self, binding: u32, element: u32, resource: BindingResource) {
        let key = (binding, element);
        if self.0.last().is_none_or(|(last, _)| *last < key) {
            self.0.push((key, resource));
            return;
        }
        match self.0.binary_search_by_key(&key, |(set, _)| *set) {
            Ok(at) => self.0[at].1 = resource,
            Err(at) => self.0.insert(at, (key, resource)),
        }
    }

    /// What element 0 of `binding` is set to.
    pub(super) fn first_element_of(&self, binding: u32) -> Option<&BindingResource> {
        match self.elements_of(binding).next() {
            Some((0, resource)) => Some(resource),
            _ => None,
        }
    }

    /// Each element of `binding` that is set, in order.
    pub(super) fn elements_of(
        &self,
        binding: u32,
    ) -> impl Iterator<Item = (u32, &BindingResource)> {
        let first = self.0.partition_point(|((set, _), _)| *set < binding);
        self.0[first..]
            .iter()
            .take_while(move |((set, _), _)| *set == binding)
            .map(|((_, element), resource)| (*element, resource))
    }
}

#[cfg(test)]
mod tests;
