// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one root a test build of the runtime and its clients keeps the
//! machine's directories under: the runtime directory, the state directory and,
//! on Linux, the machine runtime lock; and the port a test build's loopback
//! HTTP listener binds. On macOS the loopback HTTP listener's bind
//! is the machine runtime lock.
//! On Unix, a root too long for iceoryx2's socket paths keeps its iceoryx2 domain under
//! it still, reached through a short symlink in `/tmp` named for the root.
//! Compiled only with the `machine-directories-under-a-test-root` feature,
//! which a release build never enables, so a test build never touches the real
//! machine's.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(unix)]
pub(crate) mod short_link_to_a_long_iceoryx2_domain_root;

/// The environment variable a test build reads its machine root from.
pub const TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE: &str = "TATOLAB_TEST_MACHINE_ROOT";

/// The environment variable a test build reads its loopback HTTP listener's
/// port from; unset, a test build's runtime serves no loopback HTTP on Linux and
/// is refused at the machine runtime lock on macOS.
pub const TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE: &str = "TATOLAB_TEST_LOOPBACK_HTTP_PORT";

/// Why a test build refused its machine root or its loopback HTTP port, naming the variable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TestMachineRootRefusal {
    /// The variable is unset or empty.
    #[error(
        "{TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE} is not set: this build has the \
         machine-directories-under-a-test-root feature and never touches the real machine's \
         directories; set it to a short absolute path such as /tmp/tl-XXXX"
    )]
    NotSet,
    /// The variable names a relative path.
    #[error("{TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE} is {value:?}, which is not an absolute path")]
    NotAnAbsolutePath { value: OsString },
    /// The loopback HTTP port's variable is unset or empty.
    #[error(
        "{TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE} is not set: this build has the \
         machine-directories-under-a-test-root feature and never binds the machine's own loopback \
         HTTP port; set it to a free port"
    )]
    LoopbackHttpPortIsNotSet,
    /// The loopback HTTP port's variable names no port from 1 to 65535.
    #[error(
        "{TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE} is {value:?}, which is not a port from 1 \
         to 65535"
    )]
    LoopbackHttpPortIsNotAPort { value: OsString },
}

/// The root every machine directory sits under in this test build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestMachineRoot {
    path: PathBuf,
}

impl TestMachineRoot {
    /// Read the root from [`TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE`], refusing it unset or relative.
    pub fn from_the_environment() -> Result<Self, TestMachineRootRefusal> {
        test_machine_root_from(std::env::var_os(TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE))
    }

    /// The root itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `<root>/run/`, the runtime directory.
    pub fn runtime_directory(&self) -> PathBuf {
        self.path.join("run")
    }

    /// `<root>/state/`, the state directory.
    pub fn state_directory(&self) -> PathBuf {
        self.path.join("state")
    }

    /// `tatolab-runtime:<root>`, the Linux machine runtime lock's abstract socket name.
    pub fn machine_runtime_lock_abstract_socket_name(&self, production_name: &str) -> String {
        format!("{production_name}:{}", self.path.display())
    }
}

fn test_machine_root_from(
    value: Option<OsString>,
) -> Result<TestMachineRoot, TestMachineRootRefusal> {
    let value = value
        .filter(|value| !value.is_empty())
        .ok_or(TestMachineRootRefusal::NotSet)?;
    let path = PathBuf::from(&value);
    if !path.is_absolute() {
        return Err(TestMachineRootRefusal::NotAnAbsolutePath { value });
    }
    Ok(TestMachineRoot { path })
}

/// The port [`TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE`] names, refusing it unset or not a port.
pub fn test_loopback_http_port_from_the_environment() -> Result<u16, TestMachineRootRefusal> {
    test_loopback_http_port_from(std::env::var_os(
        TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE,
    ))
}

fn test_loopback_http_port_from(value: Option<OsString>) -> Result<u16, TestMachineRootRefusal> {
    let value = value
        .filter(|value| !value.is_empty())
        .ok_or(TestMachineRootRefusal::LoopbackHttpPortIsNotSet)?;
    value
        .to_str()
        .and_then(|port| port.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .ok_or(TestMachineRootRefusal::LoopbackHttpPortIsNotAPort { value })
}

#[cfg(test)]
mod tests;
