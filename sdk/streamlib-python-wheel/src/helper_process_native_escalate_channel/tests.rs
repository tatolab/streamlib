// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn read_one_request(parent_end: &mut NativeEscalateStream) -> serde_json::Value {
    let mut length = [0u8; 4];
    parent_end
        .read_exact(&mut length)
        .expect("a request length");
    let mut request = vec![0u8; u32::from_be_bytes(length) as usize];
    parent_end.read_exact(&mut request).expect("a request");
    serde_json::from_slice(&request).expect("a JSON request")
}

fn answer(parent_end: &mut NativeEscalateStream, answer: &serde_json::Value) {
    let payload = serde_json::to_vec(answer).expect("an answer encodes");
    parent_end
        .write_all(&(payload.len() as u32).to_be_bytes())
        .expect("an answer length");
    parent_end.write_all(&payload).expect("an answer");
}

#[test]
fn an_ok_answer_comes_back_and_a_refusal_carries_the_parents_message() {
    let (child_end, mut parent_end) = NativeEscalateStream::pair().expect("socketpair");
    let channel = HelperProcessNativeEscalateChannel::over(child_end);
    let parent = std::thread::spawn(move || {
        let request = read_one_request(&mut parent_end);
        assert_eq!(request["rpc"], "escalate_request");
        assert_eq!(request["op"], "wait_device_idle");
        answer(
            &mut parent_end,
            &serde_json::json!({"request_id": request["request_id"], "result": "ok"}),
        );
        let request = read_one_request(&mut parent_end);
        answer(
            &mut parent_end,
            &serde_json::json!({
                "request_id": request["request_id"],
                "result": "err",
                "message": "no such surface",
            }),
        );
    });
    channel
        .request_from_parent(serde_json::json!({"op": "wait_device_idle"}))
        .expect("the parent answers ok");
    let refusal = channel
        .request_from_parent(serde_json::json!({"op": "release_handle"}))
        .expect_err("the parent refuses");
    assert_eq!(refusal, "no such surface");
    parent.join().expect("the parent stand-in");
}

#[test]
fn a_pass_list_is_never_sent() {
    let (child_end, mut parent_end) = NativeEscalateStream::pair().expect("socketpair");
    let channel = HelperProcessNativeEscalateChannel::over(child_end);
    let refusal = channel
        .request_from_parent(serde_json::json!({"op": "declare_frame_program"}))
        .expect_err("a pass list is refused");
    assert!(refusal.contains("over the bridge"), "{refusal}");
    drop(channel);
    let mut sent = Vec::new();
    parent_end
        .read_to_end(&mut sent)
        .expect("what was sent reads");
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_closed_parent_breaks_the_channel_for_every_later_request() {
    let (child_end, parent_end) = NativeEscalateStream::pair().expect("socketpair");
    let channel = HelperProcessNativeEscalateChannel::over(child_end);
    drop(parent_end);
    let first = channel
        .request_from_parent(serde_json::json!({"op": "wait_device_idle"}))
        .expect_err("a closed parent answers nothing");
    assert!(first.contains("failed"), "{first}");
    let later = channel
        .request_from_parent(serde_json::json!({"op": "wait_device_idle"}))
        .expect_err("a broken channel stays broken");
    assert!(later.contains("broke on an earlier request"), "{later}");
}
