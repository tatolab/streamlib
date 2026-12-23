// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether a node asked for the GPU, itself or through its helper process, each clone the same
/// mark: what sees the node ask sets it, for good.
#[derive(Clone, Debug, Default)]
pub(crate) struct WhetherANodeWorksOnTheGpu(Arc<AtomicBool>);

impl WhetherANodeWorksOnTheGpu {
    pub(crate) fn note_it_does(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub(crate) fn it_does(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
