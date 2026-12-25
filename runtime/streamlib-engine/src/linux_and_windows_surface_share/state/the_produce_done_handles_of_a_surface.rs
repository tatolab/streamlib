// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The handles another process imports a surface's `produce_done` timeline through.

#[cfg(target_os = "linux")]
pub(crate) use linux::ProduceDoneHandlesOfASurface;
#[cfg(target_os = "windows")]
pub(crate) use windows::ProduceDoneHandlesOfASurface;

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::Arc;

    use streamlib_surface_client::OwnedSurfaceShareHandle;

    use crate::linux_and_windows_surface_share::state::SurfaceHandleInTheTable;

    /// The one descriptor every process imports the timeline through.
    #[derive(Clone, Debug)]
    pub(crate) struct ProduceDoneHandlesOfASurface(SurfaceHandleInTheTable);

    impl ProduceDoneHandlesOfASurface {
        /// Keep `handle` for every process.
        pub(crate) fn keeping(handle: OwnedSurfaceShareHandle) -> std::io::Result<Self> {
            Ok(Self(Arc::new(handle)))
        }

        /// The handle a process is given, `it_may_signal_the_timeline` or not: a descriptor
        /// carries no rights of its own.
        pub(crate) fn for_a_process(
            self,
            _it_may_signal_the_timeline: bool,
        ) -> SurfaceHandleInTheTable {
            self.0
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use std::sync::Arc;

    use streamlib_surface_client::OwnedSurfaceShareHandle;
    use windows_sys::Win32::Foundation::{DuplicateHandle, GENERIC_READ};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use crate::linux_and_windows_surface_share::state::SurfaceHandleInTheTable;

    /// The timeline's handle as it was registered, and one that waits on the timeline but cannot
    /// signal it.
    ///
    /// NVIDIA's driver moves a timeline to `u64::MAX`, in every process and for good, when a process
    /// that could signal it ends without destroying its import. A process that only reads the
    /// surface is therefore given no right to signal.
    #[derive(Clone, Debug)]
    pub(crate) struct ProduceDoneHandlesOfASurface {
        waits_and_signals: SurfaceHandleInTheTable,
        only_waits: SurfaceHandleInTheTable,
    }

    impl ProduceDoneHandlesOfASurface {
        /// Keep `handle` for the process that writes the surface, and open the one its readers get.
        pub(crate) fn keeping(handle: OwnedSurfaceShareHandle) -> std::io::Result<Self> {
            Ok(Self {
                only_waits: Arc::new(a_duplicate_that_only_waits(&handle)?),
                waits_and_signals: Arc::new(handle),
            })
        }

        /// The handle a process is given, which signals the timeline only where
        /// `it_may_signal_the_timeline`.
        pub(crate) fn for_a_process(
            self,
            it_may_signal_the_timeline: bool,
        ) -> SurfaceHandleInTheTable {
            if it_may_signal_the_timeline {
                self.waits_and_signals
            } else {
                self.only_waits
            }
        }
    }

    fn a_duplicate_that_only_waits(
        timeline: &OwnedSurfaceShareHandle,
    ) -> std::io::Result<OwnedSurfaceShareHandle> {
        let mut only_waits = std::ptr::null_mut();
        // SAFETY: `timeline` is open in this process, which both process handles name, and the
        // out-pointer is to a live local.
        let duplicated = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                timeline.as_raw_handle(),
                GetCurrentProcess(),
                &mut only_waits,
                GENERIC_READ,
                0,
                0,
            )
        };
        if duplicated == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the call above just opened this handle and nothing else holds it.
        Ok(unsafe { OwnedHandle::from_raw_handle(only_waits) })
    }
}
