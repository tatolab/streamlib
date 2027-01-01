// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only
//
// Whether a stream opened on a named device is still linked, and whether that device is still in
// the session, read from the registry on the stream's own connection.
//
// A PipeWire stream is told only what its session manager chooses to tell it. A link destroyed
// under the stream leaves it in the state it was in, waiting, so the links are watched here.

#ifndef STREAMLIB_PIPEWIRE_NAMED_DEVICE_LINK_WATCH_H
#define STREAMLIB_PIPEWIRE_NAMED_DEVICE_LINK_WATCH_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include <pipewire/core.h>
#include <pipewire/stream.h>
#include <spa/utils/hook.h>

#include "pipewire_entry_points.h"

/// The registry ids of one kind of global the watch follows.
struct StreamLibPipeWireRegistryIds {
    uint32_t *ids;
    size_t count;
    size_t capacity;
};

/// Called on the thread loop, with its lock held, each time what the watch reports changes.
typedef void (*StreamLibPipeWireNamedDeviceLinkWatchChanged)(void *context);

/// Everything here is touched only with the stream's thread loop locked.
struct StreamLibPipeWireNamedDeviceLinkWatch {
    const struct StreamLibPipeWireEntryPoints *entry_points;
    struct pw_stream *stream;
    struct pw_registry *registry;
    struct spa_hook registry_listener;
    /// The device's `node.name`.
    char *device_node_name;
    struct StreamLibPipeWireRegistryIds device_nodes;
    struct StreamLibPipeWireRegistryIds stream_links;
    StreamLibPipeWireNamedDeviceLinkWatchChanged on_changed;
    void *context;
};

/// Start watching `stream`, already connected, and the device whose `node.name` is
/// `device_node_name`. `watch` is zeroed by the caller and stays where it is until stopped.
/// Returns 0 once watching, and non-zero when the connection would not hand over its registry.
int streamlib_pipewire_named_device_link_watch_start(
    struct StreamLibPipeWireNamedDeviceLinkWatch *watch,
    const struct StreamLibPipeWireEntryPoints *entry_points, struct pw_stream *stream,
    const char *device_node_name, StreamLibPipeWireNamedDeviceLinkWatchChanged on_changed,
    void *context);

/// Stop watching and free what the watch holds, before the stream is disconnected. Safe on a
/// zeroed watch, and on one whose start failed.
void streamlib_pipewire_named_device_link_watch_stop(
    struct StreamLibPipeWireNamedDeviceLinkWatch *watch);

static inline bool streamlib_pipewire_named_device_is_in_the_session(
    const struct StreamLibPipeWireNamedDeviceLinkWatch *watch)
{
    return watch->device_nodes.count > 0;
}

static inline bool streamlib_pipewire_watched_stream_is_linked(
    const struct StreamLibPipeWireNamedDeviceLinkWatch *watch)
{
    return watch->stream_links.count > 0;
}

#endif /* STREAMLIB_PIPEWIRE_NAMED_DEVICE_LINK_WATCH_H */
