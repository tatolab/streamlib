// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn an_action_resource_uri_names_its_action_and_no_other_uri_names_one() {
    assert_eq!(
        the_action_a_project_action_resource_uri_names(&project_action_resource_uri("Rabc-3")),
        Some("Rabc-3")
    );
    assert_eq!(
        the_action_a_project_action_resource_uri_names("streamlib://project-action/"),
        None
    );
    assert_eq!(
        the_action_a_project_action_resource_uri_names("streamlib://project-action/a/b"),
        None
    );
    assert_eq!(
        the_action_a_project_action_resource_uri_names(PROJECT_ACTIONS_UNDER_WAY_RESOURCE_URI),
        None
    );
}

#[test]
fn a_listen_is_accepted_for_the_project_action_resources_alone() {
    let requested = SubscriptionFilter::builder()
        .resource_subscriptions(vec![
            PROJECT_ACTIONS_UNDER_WAY_RESOURCE_URI.to_owned(),
            project_action_resource_uri("Rabc-3"),
            "streamlib://graph".to_owned(),
        ])
        .build();
    assert_eq!(
        accepted_project_action_subscriptions(&requested),
        [
            PROJECT_ACTIONS_UNDER_WAY_RESOURCE_URI.to_owned(),
            project_action_resource_uri("Rabc-3"),
        ]
    );
}
