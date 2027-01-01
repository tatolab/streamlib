#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
#
# Virtual audio device fixture for E2E tests. Sister to virtual_camera.sh:
# where that one gives the rig a camera with no camera, this one gives it an
# audio device with no sound card, no jack, and nobody logged in.
#
# Usage:
#   ./virtual_audio_device.sh check   — is a session reachable and are the tools here
#   ./virtual_audio_device.sh start   — create the null sink, print its name
#   ./virtual_audio_device.sh unlink  — destroy every link to or from it, leaving it in the session
#   ./virtual_audio_device.sh stop    — destroy it
#
# STREAMLIB_FIXTURE_AUDIO_SINK_NAME names the sink, so tests running at once each have their own.
#
# Requires: a running PipeWire session (pw-cli, pw-play, pw-record).
#
# A null sink is used rather than a virtual source because its monitor is a
# capture endpoint the session already routes: whatever is played into the sink
# is readable from the monitor, which is the loopback the fixture needs.
#
# macOS has no null sink, so `check` and `start` report it unavailable there
# and `stop` has nothing to destroy. The loopback fixture makes its own Core
# Audio tap on macOS instead (verify_audio_loopback.sh).
set -uo pipefail

if [ "$(uname -s)" = Darwin ]; then
    case "${1:-}" in
        check|start|unlink)
            echo "UNAVAILABLE: macOS has no null sink"
            exit 1
            ;;
        stop)
            echo "not running"
            exit 0
            ;;
        *)
            echo "Usage: $0 {check|start|unlink|stop}" >&2
            exit 1
            ;;
    esac
fi

NODE_NAME="${STREAMLIB_FIXTURE_AUDIO_SINK_NAME:-streamlib-fixture-audio-sink}"

# Prints the sink's node id, or nothing when the session lists no such sink; fails when the
# session's nodes could not be listed, so a cleanup never takes a failed listing for an absent
# sink.
node_id_of_the_fixture_sink() {
    local nodes
    nodes="$(timeout 10 pw-cli ls Node 2>/dev/null)" || return 1
    printf '%s\n' "$nodes" \
        | awk -v name="\"$NODE_NAME\"" '
            /^[[:space:]]*id / { id = $2; sub(/,$/, "", id) }
            $0 ~ "node.name = " name { print id; exit }
        '
}

# Prints the id of each link whose output or input node is the given one; fails when the session's
# links could not be listed.
link_ids_of_node() {
    local links
    links="$(timeout 10 pw-cli ls Link 2>/dev/null)" || return 1
    printf '%s\n' "$links" \
        | awk -v node="\"$1\"" '
            /^[[:space:]]*id / { id = $2; sub(/,$/, "", id) }
            /link\.(output|input)\.node = / && $NF == node { print id }
        '
}

case "${1:-}" in
    check)
        for tool in pw-cli pw-play pw-record; do
            if ! command -v "$tool" &>/dev/null; then
                echo "UNAVAILABLE: $tool not found"
                exit 1
            fi
        done
        if ! timeout 10 pw-cli info 0 &>/dev/null; then
            echo "UNAVAILABLE: no PipeWire session is reachable"
            exit 1
        fi
        echo "AVAILABLE: PipeWire session reachable"
        exit 0
        ;;
    start)
        if [ -n "$(node_id_of_the_fixture_sink)" ]; then
            echo "$NODE_NAME"
            exit 0
        fi
        # `object.linger` keeps the node alive after the creating pw-cli exits;
        # without it the sink dies with the command that made it.
        timeout 10 pw-cli create-node adapter "{ factory.name=support.null-audio-sink \
            node.name=$NODE_NAME node.description=\"StreamLib Fixture Audio Sink\" \
            media.class=Audio/Sink object.linger=true audio.position=[FL FR] }" >/dev/null 2>&1
        for _ in $(seq 20); do
            if [ -n "$(node_id_of_the_fixture_sink)" ]; then
                echo "$NODE_NAME"
                exit 0
            fi
            sleep 0.25
        done
        # The node was created before this wait began, so giving up without
        # destroying it would leave one behind in the user's live session —
        # and `object.linger` means it outlives every process here.
        "$0" stop >/dev/null 2>&1
        echo "ERROR: the null sink did not appear in the graph" >&2
        exit 1
        ;;
    unlink)
        id="$(node_id_of_the_fixture_sink)"
        if [ -z "$id" ] || ! links="$(link_ids_of_node "$id")" || [ -z "$links" ]; then
            echo "ERROR: $NODE_NAME has no link to destroy" >&2
            exit 1
        fi
        for link in $links; do
            timeout 10 pw-cli destroy "$link" >/dev/null 2>&1
        done
        echo "unlinked"
        exit 0
        ;;
    stop)
        if ! id="$(node_id_of_the_fixture_sink)"; then
            echo "ERROR: the session's nodes could not be listed, so $NODE_NAME may still be there" >&2
            exit 1
        fi
        if [ -z "$id" ]; then
            echo "not running"
            exit 0
        fi
        timeout 10 pw-cli destroy "$id" >/dev/null 2>&1
        # Confirmed rather than assumed: a sink left behind can be promoted to
        # the session default and silence the machine, so a cleanup that failed
        # has to say so rather than report success.
        if ! id="$(node_id_of_the_fixture_sink)"; then
            echo "ERROR: the session's nodes could not be listed after destroy, so $NODE_NAME may still be there" >&2
            exit 1
        fi
        if [ -n "$id" ]; then
            echo "ERROR: $NODE_NAME survived destroy and is still in the graph" >&2
            exit 1
        fi
        echo "stopped"
        exit 0
        ;;
    *)
        echo "Usage: $0 {check|start|unlink|stop}" >&2
        exit 1
        ;;
esac
