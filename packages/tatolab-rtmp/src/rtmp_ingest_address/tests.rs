// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn parsed(server_url: &str, stream_key: &str) -> RtmpIngestAddress {
    RtmpIngestAddress::parse(server_url, stream_key)
        .unwrap_or_else(|refusal| panic!("{server_url} is refused: {refusal}"))
}

fn refusal_of(server_url: &str, stream_key: &str) -> RtmpIngestAddressRefusal {
    match RtmpIngestAddress::parse(server_url, stream_key) {
        Ok(_) => panic!("{server_url} is taken"),
        Err(refusal) => refusal,
    }
}

#[test]
fn a_services_server_url_gives_its_server_port_and_application() {
    let tiktok = parsed(
        " rtmp://push.example.com/game/\n",
        "stream-12?expire=9&sign=ab\n",
    );
    assert!(!tiktok.over_tls);
    assert_eq!(
        (tiktok.host.as_str(), tiktok.port),
        ("push.example.com", 1935)
    );
    assert_eq!(tiktok.app, "game");
    assert_eq!(tiktok.tc_url, "rtmp://push.example.com/game");
    assert_eq!(tiktok.stream_key, "stream-12?expire=9&sign=ab");

    let facebook = parsed("rtmps://live.example.com:4443/rtmp/backup", "key");
    assert!(facebook.over_tls);
    assert_eq!(facebook.port, 4443);
    assert_eq!(facebook.app, "rtmp/backup");
    assert_eq!(facebook.tc_url, "rtmps://live.example.com:4443/rtmp/backup");

    assert_eq!(parsed("rtmps://a.example.com/app", "key").port, 443);
    assert_eq!(parsed("rtmp://[::1]:19350/live", "key").host, "::1");
}

#[test]
fn an_address_nothing_can_be_sent_to_is_refused_saying_why() {
    for (server_url, refusal) in [
        (
            "https://example.com/live",
            RtmpIngestAddressRefusal::NotRtmp("https".into()),
        ),
        (
            "rtmp://example.com",
            RtmpIngestAddressRefusal::NoApplication,
        ),
        ("rtmp:///live", RtmpIngestAddressRefusal::NoHost),
        (
            "rtmp://user:word@example.com/live",
            RtmpIngestAddressRefusal::CarriesALogin,
        ),
    ] {
        assert_eq!(refusal_of(server_url, "key"), refusal);
    }
    assert_eq!(
        refusal_of("rtmp://example.com/live", "two words"),
        RtmpIngestAddressRefusal::StreamKeyHoldsWhitespace
    );
}

#[test]
fn text_from_the_server_loses_the_stream_key_and_the_bare_stream_name() {
    let address = parsed("rtmp://example.com/live?token=t0k", "stream-12?sign=ab");
    assert_eq!(
        address.without_credentials("stream-12?sign=ab, stream-12 and token=t0k are taken"),
        "<hidden>, <hidden> and <hidden> are taken"
    );
}

#[test]
fn text_from_the_server_loses_each_part_of_the_address_that_may_be_a_credential() {
    let address = parsed(
        "rtmp://example.com/live2/abcd-efgh?token=t0ken",
        "stream-12?expire=9&sign=c2Vj%2BmV0",
    );
    assert_eq!(
        address.without_credentials(
            "live2/abcd-efgh: invalid sign c2Vj%2BmV0 or c2Vj+mV0, token t0ken, 9 s ago"
        ),
        "live2/<hidden>: invalid sign <hidden> or <hidden>, token <hidden>, 9 s ago"
    );
    assert_eq!(
        parsed("rtmp://example.com/live", "hid").without_credentials("hid it"),
        "<hidden> it",
        "what stands in for a credential is not searched for one"
    );
}
