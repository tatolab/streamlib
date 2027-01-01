// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::mpsc;
use std::time::Duration;

use super::DeadNodeCleanupLockOfAnIceoryx2Domain;
use crate::engine_owned_iceoryx2_domain::{
    create_iceoryx2_node_in_domain, iceoryx2_config_for_domain,
};

#[test]
fn a_node_is_created_only_once_the_cleaner_before_it_is_done() {
    let domain_root = std::env::temp_dir().join(format!("slclean{}", std::process::id()));
    let config = iceoryx2_config_for_domain(&domain_root, "sltest_").expect("the domain");
    let cleaner = DeadNodeCleanupLockOfAnIceoryx2Domain::wait_for(&config).expect("the lock");

    let (node_was_created, node_created) = mpsc::channel();
    let creating_root = domain_root.clone();
    let creating = std::thread::spawn(move || {
        let node = create_iceoryx2_node_in_domain(&creating_root, "sltest_", "waits");
        node_was_created.send(()).expect("the test still listens");
        drop(node.expect("the node"));
    });

    assert!(
        node_created
            .recv_timeout(Duration::from_millis(300))
            .is_err(),
        "a node was created while another cleaner held the domain"
    );
    drop(cleaner);
    node_created
        .recv_timeout(Duration::from_secs(10))
        .expect("the node is created once the cleaner is done");
    creating.join().expect("the creating thread");
    let _ = std::fs::remove_dir_all(&domain_root);
}
