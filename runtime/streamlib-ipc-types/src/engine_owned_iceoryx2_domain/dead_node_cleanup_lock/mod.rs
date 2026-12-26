// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One cleaner of dead iceoryx2 nodes at a time in a domain, on Windows.
//!
//! iceoryx2 asks whether a node's process is alive by asking who holds the
//! node's file lock. Windows has no such question, so iceoryx2 takes the lock
//! for an instant instead. A second process asking about the same dead node in
//! that instant is told that the node is alive, and iceoryx2 ends a process
//! that found a node dead and then alive.

use std::ops::Deref;
#[cfg(windows)]
use std::path::Path;

use iceoryx2::node::Node;
use iceoryx2::prelude::*;

use super::Iceoryx2DomainRefusal;

/// The lock file's name, in the domain's root folder.
#[cfg(windows)]
const DEAD_NODE_CLEANUP_LOCK_FILE_NAME: &str = "dead-node-cleanup.lock";

/// Held while this process may ask about, or clean up after, a dead node of the
/// domain. Every other process and thread that would do so waits.
///
/// Held for nothing outside Windows, where asking changes nothing.
#[must_use = "another process may clean up in the domain once this is dropped"]
#[derive(Debug)]
pub struct DeadNodeCleanupLockOfAnIceoryx2Domain {
    #[cfg(windows)]
    _locked_until_closed: std::fs::File,
}

impl DeadNodeCleanupLockOfAnIceoryx2Domain {
    /// Wait for the lock of the domain `config` names. The system lets go of the
    /// lock of a process that ends.
    pub fn wait_for(config: &Config) -> Result<Self, Iceoryx2DomainRefusal> {
        #[cfg(windows)]
        {
            let domain_root = String::from_utf8_lossy(config.global.root_path().as_bytes());
            wait_for_the_lock_file_under(Path::new(domain_root.as_ref()))
                .map(|_locked_until_closed| Self {
                    _locked_until_closed,
                })
                .map_err(|failure| {
                    Iceoryx2DomainRefusal::DeadNodeCleanupLock(format!(
                        "could not lock {DEAD_NODE_CLEANUP_LOCK_FILE_NAME} in the iceoryx2 domain \
                         rooted at {domain_root}: {failure}"
                    ))
                })
        }
        #[cfg(not(windows))]
        {
            let _ = config;
            Ok(Self {})
        }
    }
}

#[cfg(windows)]
fn wait_for_the_lock_file_under(domain_root: &Path) -> std::io::Result<std::fs::File> {
    use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

    create_directory_and_its_missing_parents_at_the_process_umask(domain_root)?;
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(domain_root.join(DEAD_NODE_CLEANUP_LOCK_FILE_NAME))?;
    lock_file.lock()?;
    Ok(lock_file)
}

/// A node to create or open services on, which looks for dead nodes on each of
/// them, while no other process does in its domain.
#[must_use = "another process may clean up in the domain once this is dropped"]
pub struct Iceoryx2NodeOpeningServices<HeldNode> {
    node: HeldNode,
    _dead_node_cleanup_lock: DeadNodeCleanupLockOfAnIceoryx2Domain,
}

impl<HeldNode: Deref<Target = Node<ipc_threadsafe::Service>>>
    Iceoryx2NodeOpeningServices<HeldNode>
{
    /// Wait for the lock of `node`'s domain.
    pub fn on(node: HeldNode) -> Result<Self, Iceoryx2DomainRefusal> {
        let _dead_node_cleanup_lock =
            DeadNodeCleanupLockOfAnIceoryx2Domain::wait_for(node.config())?;
        Ok(Self {
            node,
            _dead_node_cleanup_lock,
        })
    }
}

impl<HeldNode: Deref<Target = Node<ipc_threadsafe::Service>>> Deref
    for Iceoryx2NodeOpeningServices<HeldNode>
{
    type Target = Node<ipc_threadsafe::Service>;

    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

#[cfg(all(test, windows))]
mod dead_node_cleanup_lock_tests;
