// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#include "pipewire_named_device_link_watch.h"

#include <stdlib.h>
#include <string.h>

#include <pipewire/keys.h>
#include <pipewire/link.h>
#include <pipewire/node.h>
#include <pipewire/type.h>
#include <spa/utils/dict.h>
#include <spa/utils/string.h>

// Nothing in this file may call a `pw_*` or `spa_*` symbol directly. Everything libpipewire
// exports is reached through `entry_points`; the registry calls are `static inline` and compile
// in. `nm -u` on the object file naming any symbol beyond libc is the failure the arm exists to
// prevent, and `test_wheel_portability.py` is what catches it.

#define STREAMLIB_PIPEWIRE_REGISTRY_IDS_FIRST_CAPACITY 8

static bool add_registry_id(struct StreamLibPipeWireRegistryIds *registry_ids, uint32_t id)
{
    if (registry_ids->count == registry_ids->capacity) {
        size_t capacity = registry_ids->capacity == 0
                              ? STREAMLIB_PIPEWIRE_REGISTRY_IDS_FIRST_CAPACITY
                              : registry_ids->capacity * 2;
        uint32_t *ids = realloc(registry_ids->ids, capacity * sizeof(*ids));
        if (ids == NULL)
            return false;
        registry_ids->ids = ids;
        registry_ids->capacity = capacity;
    }
    registry_ids->ids[registry_ids->count++] = id;
    return true;
}

static bool remove_registry_id(struct StreamLibPipeWireRegistryIds *registry_ids, uint32_t id)
{
    for (size_t index = 0; index < registry_ids->count; index++) {
        if (registry_ids->ids[index] != id)
            continue;
        registry_ids->ids[index] = registry_ids->ids[--registry_ids->count];
        return true;
    }
    return false;
}

/// A client's own stream may carry any `node.name`, so only an `Audio/` node is a device.
static bool is_the_named_device(const struct StreamLibPipeWireNamedDeviceLinkWatch *watch,
                                const struct spa_dict *node_props)
{
    const char *media_class = spa_dict_lookup(node_props, PW_KEY_MEDIA_CLASS);
    const char *node_name = spa_dict_lookup(node_props, PW_KEY_NODE_NAME);
    return media_class != NULL && node_name != NULL && strncmp(media_class, "Audio/", 6) == 0 &&
           strcmp(node_name, watch->device_node_name) == 0;
}

static bool is_a_link_of_the_stream(const struct StreamLibPipeWireNamedDeviceLinkWatch *watch,
                                    const struct spa_dict *link_props)
{
    uint32_t stream_node_id = watch->entry_points->pw_stream_get_node_id(watch->stream);
    uint32_t linked_node_id;
    if (stream_node_id == SPA_ID_INVALID)
        return false;
    return (spa_atou32(spa_dict_lookup(link_props, PW_KEY_LINK_OUTPUT_NODE), &linked_node_id, 10) &&
            linked_node_id == stream_node_id) ||
           (spa_atou32(spa_dict_lookup(link_props, PW_KEY_LINK_INPUT_NODE), &linked_node_id, 10) &&
            linked_node_id == stream_node_id);
}

static void on_registry_global(void *data, uint32_t id, uint32_t permissions, const char *type,
                               uint32_t version, const struct spa_dict *props)
{
    struct StreamLibPipeWireNamedDeviceLinkWatch *watch = data;
    bool changed = false;
    (void)permissions;
    (void)version;
    if (type == NULL || props == NULL)
        return;
    if (strcmp(type, PW_TYPE_INTERFACE_Node) == 0)
        changed = is_the_named_device(watch, props) && add_registry_id(&watch->device_nodes, id);
    else if (strcmp(type, PW_TYPE_INTERFACE_Link) == 0)
        changed = is_a_link_of_the_stream(watch, props) && add_registry_id(&watch->stream_links, id);
    if (changed)
        watch->on_changed(watch->context);
}

static void on_registry_global_remove(void *data, uint32_t id)
{
    struct StreamLibPipeWireNamedDeviceLinkWatch *watch = data;
    if (remove_registry_id(&watch->device_nodes, id) ||
        remove_registry_id(&watch->stream_links, id))
        watch->on_changed(watch->context);
}

static const struct pw_registry_events registry_events = {
    PW_VERSION_REGISTRY_EVENTS,
    .global = on_registry_global,
    .global_remove = on_registry_global_remove,
};

int streamlib_pipewire_named_device_link_watch_start(
    struct StreamLibPipeWireNamedDeviceLinkWatch *watch,
    const struct StreamLibPipeWireEntryPoints *entry_points, struct pw_stream *stream,
    const char *device_node_name, StreamLibPipeWireNamedDeviceLinkWatchChanged on_changed,
    void *context)
{
    struct pw_core *core = entry_points->pw_stream_get_core(stream);
    if (core == NULL)
        return -1;
    watch->device_node_name = strdup(device_node_name);
    if (watch->device_node_name == NULL)
        return -1;
    watch->entry_points = entry_points;
    watch->stream = stream;
    watch->on_changed = on_changed;
    watch->context = context;
    watch->registry = pw_core_get_registry(core, PW_VERSION_REGISTRY, 0);
    if (watch->registry == NULL)
        return -1;
    pw_registry_add_listener(watch->registry, &watch->registry_listener, &registry_events, watch);
    return 0;
}

void streamlib_pipewire_named_device_link_watch_stop(
    struct StreamLibPipeWireNamedDeviceLinkWatch *watch)
{
    if (watch->registry != NULL) {
        spa_hook_remove(&watch->registry_listener);
        watch->entry_points->pw_proxy_destroy((struct pw_proxy *)watch->registry);
    }
    free(watch->device_node_name);
    free(watch->device_nodes.ids);
    free(watch->stream_links.ids);
    memset(watch, 0, sizeof(*watch));
}
