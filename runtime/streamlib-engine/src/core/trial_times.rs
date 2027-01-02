// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Trial only, never to merge: how long what a request does takes, told in the log every ten seconds.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

type Held = (Option<Instant>, BTreeMap<String, Vec<f64>>);
static HELD: Mutex<Held> = Mutex::new((None, BTreeMap::new()));

pub(crate) fn since(name: &str, start: Instant) {
    let took = start.elapsed().as_secs_f64() * 1000.0;
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    held.1.entry(name.to_owned()).or_default().push(took);
    let began = *held.0.get_or_insert_with(Instant::now);
    if began.elapsed().as_secs() < 10 {
        return;
    }
    let mut told = String::from("TRIAL request times, ms (count mean median p95):");
    for (name, times) in &mut held.1 {
        times.sort_by(f64::total_cmp);
        let n = times.len();
        told += &format!(
            " | {name}: {n} {:.3} {:.3} {:.3}",
            times.iter().sum::<f64>() / n as f64,
            times[n / 2],
            times[n * 95 / 100]
        );
    }
    held.1.clear();
    held.0 = Some(Instant::now());
    drop(held);
    tracing::info!("{told}");
}
