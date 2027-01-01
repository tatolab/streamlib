# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A WHIP publisher whose endpoint and token come from the runtime's environment.

The WHIP URL is a credential, so it is never written into the graph document,
which the project's history keeps. Each node's process inherits `tatolabd`'s
environment, so the variables are set where the runtime starts.
"""

import os
from collections.abc import Callable

from tatolab.sdk import RuntimeContextFullAccess, RuntimeContextLimitedAccess, computed, node
from tatolab.webrtc import PublishedTracks, WhipFigures, WhipSessionPublishing

WHIP_URL_ENVIRONMENT_VARIABLE = "STREAMLIB_WHIP_URL"
WHIP_BEARER_TOKEN_ENVIRONMENT_VARIABLE = "STREAMLIB_WHIP_BEARER_TOKEN"


def whip_session_publishing_to_the_runtime_environments_endpoint(
    figures: WhipFigures,
) -> WhipSessionPublishing:
    """A session publishing to `url`, with its `bearer_token` when one is set, from `tatolabd`'s environment,
    showing what it sends in `figures`."""
    whip_url = os.environ.get(WHIP_URL_ENVIRONMENT_VARIABLE)
    if not whip_url:
        raise ValueError(
            f"{WHIP_URL_ENVIRONMENT_VARIABLE} is unset in the runtime's environment. "
            f"It is the WHIP endpoint to publish to — for Cloudflare Stream, the "
            f"`.../webRTC/publish` URL its dashboard shows for a live input — and a "
            f"credential: set it where tatolabd starts, never in the graph document."
        )
    # Cloudflare Stream authenticates by the key in the URL's path and needs no
    # token; an endpoint that wants RFC 9725's `Authorization: Bearer` takes one.
    bearer_token = os.environ.get(WHIP_BEARER_TOKEN_ENVIRONMENT_VARIABLE) or None
    return WhipSessionPublishing(whip_url, bearer_token, figures)


@node.meta(
    description="Publishes encoded video and audio to the WHIP endpoint the runtime's environment names",
)
@node(paced_by_real_time=True)
def WhipPublisherToTheRuntimeEnvironmentsEndpoint(
    *, tracks: PublishedTracks, ctx: RuntimeContextFullAccess
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """A `WhipPublisher` session at `STREAMLIB_WHIP_URL`, sent `STREAMLIB_WHIP_BEARER_TOKEN`, with no setting."""
    inbound_links = tracks.inbound_link_names()
    figures = WhipFigures(ctx.open_module_host_table())

    def publishing_set_up() -> WhipSessionPublishing:
        publishing = whip_session_publishing_to_the_runtime_environments_endpoint(figures)
        publishing.set_up(inbound_links)
        return publishing

    publishing = computed(publishing_set_up)

    def publish_the_next_message(ctx: RuntimeContextLimitedAccess) -> None:
        del ctx
        publishing.get().publish_the_next_message(tracks)

    return publish_the_next_message
