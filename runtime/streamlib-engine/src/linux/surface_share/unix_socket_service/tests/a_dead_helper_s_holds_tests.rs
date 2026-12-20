// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper process held on the frames it read, given back once it dies.

use std::io::BufRead as _;
use std::time::{Duration, Instant};

use super::*;
use crate::core::context::texture_pools_and_rings::gpu_pool_claim_table::GpuPoolClaimTablesOfOnePool;
use streamlib_ipc_types::{
    GPU_POOL_CLAIM_TABLE_ROW_BYTES, GPU_POOL_CLAIM_TABLE_ROW_CLAIM_COUNTS_OFFSET,
    GpuPoolSlotRehandTest,
};

/// A helper reading frames: two checkouts of one surface over the wire, and
/// a claim of a pool slot's frame in the claim table it was handed, then
/// nothing more until it is killed.
const A_HELPER_HOLDING_FRAMES: &str = r#"
import json, mmap, socket, struct, sys, time
path, surface_id, pool, row, row_bytes, counts_offset = sys.argv[1], sys.argv[2], sys.argv[3], *map(int, sys.argv[4:7])
connection = socket.socket(socket.AF_UNIX)
connection.connect(path)
def ask(request, most_fds):
    request = json.dumps(request).encode()
    connection.sendall(struct.pack(">I", len(request)) + request)
    (reply_len,) = struct.unpack(">I", connection.recv(4))
    reply, fds, _, _ = socket.recv_fds(connection, reply_len, most_fds)
    return json.loads(reply), fds
for _ in range(2):
    reply, _ = ask({"op": "check_out", "surface_id": surface_id}, 4)
    assert "error" not in reply, reply
reply, fds = ask({"op": "claim_table_of_gpu_pool", "pool": pool}, 1)
table = mmap.mmap(fds[0], 0)
count_at = row * row_bytes + counts_offset + 4 * reply["claimant_column"]
table[count_at:count_at + 4] = struct.pack("<I", 1)
print("holding", flush=True)
time.sleep(60)
"#;

/// The longest the test waits for a dead helper's holds to be given back.
const A_DEAD_HELPER_S_HOLDS_GO_WITHIN: Duration = Duration::from_secs(5);

/// A helper killed while it holds frames, its checkout leases and its claim
/// of a pool slot's frame, sends no release: the kernel closing its socket
/// gives the leases back, and once it is seen to exit its claim table column
/// is cleared, so its producer may hand both frames out again.
#[test]
fn a_helper_killed_while_it_holds_frames_gives_back_its_leases_and_claims() {
    let state = SurfaceShareState::new();
    let check_out_leases = Arc::clone(state.check_out_leases());
    let mut claim_tables = GpuPoolClaimTablesOfOnePool::named("dead-helper");
    let leased_row = claim_tables
        .lease_a_row_for_a_slot(check_out_leases.gpu_pool_claim_tables(), "dead-helper-slot")
        .unwrap();
    leased_row.row().publish_generation(1);
    let (_socket_dir, socket_path, mut service) = started_service(state);
    let publisher = connect_to_surface_share_socket(&socket_path).expect("connect the publisher");
    let surface_id = check_in_one_surface(&publisher);

    let Ok(mut helper) = std::process::Command::new("python3")
        .arg("-c")
        .arg(A_HELPER_HOLDING_FRAMES)
        .arg(&socket_path)
        .arg(&surface_id)
        .arg(gpu_pool_uuid_wire_name(&leased_row.table().pool_uuid()))
        .arg(leased_row.row_index().to_string())
        .arg(GPU_POOL_CLAIM_TABLE_ROW_BYTES.to_string())
        .arg(GPU_POOL_CLAIM_TABLE_ROW_CLAIM_COUNTS_OFFSET.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
    else {
        tracing::warn!("skipping: no python3 to stand in for a helper process");
        service.stop();
        return;
    };
    let mut helper_says = String::new();
    std::io::BufReader::new(helper.stdout.take().unwrap())
        .read_line(&mut helper_says)
        .unwrap();
    assert_eq!(helper_says.trim(), "holding");
    assert_eq!(
        check_out_leases
            .outstanding_check_out_count(&surface_id)
            .unwrap(),
        2
    );
    assert!(leased_row.row().is_claimed());

    let killed_at = Instant::now();
    helper.kill().expect("the helper is killed");
    let mut leases_given_back_after = None;
    let mut claims_given_back_after = None;
    while (leases_given_back_after.is_none() || claims_given_back_after.is_none())
        && killed_at.elapsed() < A_DEAD_HELPER_S_HOLDS_GO_WITHIN
    {
        if leases_given_back_after.is_none()
            && check_out_leases
                .outstanding_check_out_count(&surface_id)
                .unwrap()
                == 0
        {
            leases_given_back_after = Some(killed_at.elapsed());
        }
        if claims_given_back_after.is_none() && !leased_row.row().is_claimed() {
            claims_given_back_after = Some(killed_at.elapsed());
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    helper.wait().expect("the killed helper is reaped");
    println!(
        "a dead helper's checkout leases were given back {leases_given_back_after:?} and its \
         claims {claims_given_back_after:?} after its kill"
    );
    assert!(
        leases_given_back_after.is_some(),
        "a dead helper's checkout leases must not pin their slots"
    );
    assert!(
        claims_given_back_after.is_some(),
        "a dead helper's claim must not pin its slot"
    );
    assert_eq!(
        leased_row.row().retire_for_a_rehand(1),
        GpuPoolSlotRehandTest::RetiredForTheRehand,
        "the slot the dead helper claimed is handed out again"
    );

    drop(publisher);
    service.stop();
}
