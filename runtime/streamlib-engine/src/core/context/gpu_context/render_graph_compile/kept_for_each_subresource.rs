// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A value kept for each level and layer of one resource: once for the whole
//! of it while they are all alike, and for each once a pass reaches only some
//! of them.

use super::GraphResource;

/// What of its resource an access reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reached {
    TheWhole,
    /// By its layer and level.
    OneSubresource((u32, u32)),
}

impl Reached {
    pub(super) fn overlaps(self, other: Self) -> bool {
        self == other || self == Self::TheWhole || other == Self::TheWhole
    }
}

pub(super) enum KeptForEachSubresource<T> {
    AlikeThroughout(T),
    /// By [`GraphResource::subresource_index`].
    ToldApart(Vec<T>),
}

impl<T: Copy + PartialEq> KeptForEachSubresource<T> {
    /// `each`, by [`GraphResource::subresource_index`].
    pub(super) fn of_each(each: Vec<T>) -> Self {
        let mut kept = Self::ToldApart(each);
        kept.stand_for_all_where_alike();
        kept
    }

    /// Hold one value for the whole resource where every subresource's is
    /// alike.
    fn stand_for_all_where_alike(&mut self) {
        if let Self::ToldApart(each) = self
            && let [first, rest @ ..] = each.as_slice()
            && rest.iter().all(|kept| kept == first)
        {
            *self = Self::AlikeThroughout(*first);
        }
    }

    /// Every value kept, one standing for all where they are alike.
    pub(super) fn each(&self) -> &[T] {
        match self {
            Self::AlikeThroughout(alike) => std::slice::from_ref(alike),
            Self::ToldApart(each) => each,
        }
    }

    /// Every value kept for what is `reached` of `resource`.
    pub(super) fn over(&self, resource: &GraphResource, reached: Reached) -> &[T] {
        match (self, reached) {
            (Self::ToldApart(each), Reached::OneSubresource((layer, level))) => {
                std::slice::from_ref(&each[resource.subresource_index(level, layer)])
            }
            _ => self.each(),
        }
    }

    /// `change` each value kept for what is `reached` of `resource`, told
    /// which part of it the value stands for.
    pub(super) fn change_over(
        &mut self,
        resource: &GraphResource,
        reached: Reached,
        mut change: impl FnMut(Reached, &mut T),
    ) {
        if let (Self::AlikeThroughout(alike), Reached::OneSubresource(_)) = (&*self, reached)
            && resource.subresource_count() > 1
        {
            *self = Self::ToldApart(vec![*alike; resource.subresource_count()]);
        }
        match (&mut *self, reached) {
            (Self::AlikeThroughout(alike), _) => change(reached, alike),
            (Self::ToldApart(each), Reached::OneSubresource((layer, level))) => {
                change(reached, &mut each[resource.subresource_index(level, layer)]);
            }
            (Self::ToldApart(each), Reached::TheWhole) => {
                for (layer, level) in resource.every_subresource() {
                    let one = Reached::OneSubresource((layer, level));
                    change(one, &mut each[resource.subresource_index(level, layer)]);
                }
                self.stand_for_all_where_alike();
            }
        }
    }
}
