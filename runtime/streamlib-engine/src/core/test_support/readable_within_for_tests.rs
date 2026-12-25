// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use crate::core::execution::readable_descriptor_wait::wait_until_any_is_readable;
use crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor;

/// Whether `waited` turns readable within `longest_wait`.
pub(crate) fn is_readable_within(waited: RawWaitedDescriptor, longest_wait: Duration) -> bool {
    !wait_until_any_is_readable(&[waited], longest_wait)
        .expect("the descriptor can be waited on")
        .is_empty()
}
