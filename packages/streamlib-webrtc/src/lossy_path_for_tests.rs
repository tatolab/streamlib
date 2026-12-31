// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A path between two peers on this machine that holds each datagram a while and loses some of
//! the video, so a test can see a connection cope with loss.

#![cfg(test)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::webrtc_peer_connection::H264_PAYLOAD_TYPE;

/// Where each peer sends what is for the other, each peer taken for the first to send there.
pub(crate) struct LossyPath {
    facing_the_sender: SocketAddr,
    facing_the_receiver: SocketAddr,
    carrying: Vec<tokio::task::JoinHandle<()>>,
}

impl LossyPath {
    /// A path that takes `one_way` each way and loses one in `one_in` of the sender's video
    /// packets.
    pub(crate) async fn losing(one_in: usize, one_way: Duration) -> Self {
        let facing_the_sender = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let facing_the_receiver = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let sender = Arc::new(Mutex::new(None));
        let receiver = Arc::new(Mutex::new(None));
        let mut video_packets = 0;
        let is_lost = move |datagram: &[u8]| {
            let is_video = datagram.len() > 1
                && datagram[0] >> 6 == 2
                && datagram[1] & 0x7f == H264_PAYLOAD_TYPE;
            video_packets += usize::from(is_video);
            is_video && video_packets % one_in == 0
        };
        Self {
            facing_the_sender: facing_the_sender.local_addr().unwrap(),
            facing_the_receiver: facing_the_receiver.local_addr().unwrap(),
            carrying: [
                carry(
                    (Arc::clone(&facing_the_sender), Arc::clone(&sender)),
                    (Arc::clone(&facing_the_receiver), Arc::clone(&receiver)),
                    one_way,
                    is_lost,
                ),
                carry(
                    (facing_the_receiver, receiver),
                    (facing_the_sender, sender),
                    one_way,
                    |_| false,
                ),
            ]
            .into_iter()
            .flatten()
            .collect(),
        }
    }

    /// `offer`, its sender reached over this path alone.
    pub(crate) fn instead_of_the_senders_address(&self, offer: &str) -> String {
        reached_only_at(offer, self.facing_the_receiver)
    }

    /// `answer`, its receiver reached over this path alone.
    pub(crate) fn instead_of_the_receivers_address(&self, answer: &str) -> String {
        reached_only_at(answer, self.facing_the_sender)
    }
}

impl Drop for LossyPath {
    fn drop(&mut self) {
        for carrying in &self.carrying {
            carrying.abort();
        }
    }
}

/// One end of the path: its socket, and the peer that sends there once it has.
type EndOfThePath = (Arc<UdpSocket>, Arc<Mutex<Option<SocketAddr>>>);

fn carry(
    (from, from_peer): EndOfThePath,
    (to, to_peer): EndOfThePath,
    one_way: Duration,
    mut is_lost: impl FnMut(&[u8]) -> bool + Send + 'static,
) -> [tokio::task::JoinHandle<()>; 2] {
    let (on_its_way, mut arriving) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
    let taking = tokio::spawn(async move {
        let mut buffer = [0; 2048];
        while let Ok((length, peer)) = from.recv_from(&mut buffer).await {
            *from_peer.lock().unwrap() = Some(peer);
            let datagram = &buffer[..length];
            if !is_lost(datagram) {
                let _ = on_its_way.send((Instant::now() + one_way, datagram.to_vec()));
            }
        }
    });
    let handing_over = tokio::spawn(async move {
        while let Some((due, datagram)) = arriving.recv().await {
            tokio::time::sleep_until(due).await;
            let peer = *to_peer.lock().unwrap();
            if let Some(peer) = peer {
                let _ = to.send_to(&datagram, peer).await;
            }
        }
    });
    [taking, handing_over]
}

/// `session_description` with one candidate in each media section, at `address`.
fn reached_only_at(session_description: &str, address: SocketAddr) -> String {
    let mut the_section_has_one = false;
    let mut lines = Vec::new();
    for line in session_description.lines() {
        if line.starts_with("m=") {
            the_section_has_one = false;
        }
        if !line.starts_with("a=candidate:") {
            lines.push(line.to_owned());
        } else if !std::mem::replace(&mut the_section_has_one, true) {
            lines.push(format!(
                "a=candidate:1 1 udp 2130706431 {} {} typ host",
                address.ip(),
                address.port()
            ));
        }
    }
    lines.join("\r\n") + "\r\n"
}
