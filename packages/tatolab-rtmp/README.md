# tatolab-rtmp

RTMP publish for [Tatolab](https://tatolab.com) projects, as an extension wheel: the connection in
Rust inside, one ordinary `@node` as the binding.

> **New to Tatolab? Install the Tatolab app first.** This package adds a node to a Tatolab
> project; the Tatolab runtime, which comes with the app, is what runs it. See
> [Install Tatolab](https://tatolab.com/docs/install) and the
> [Quickstart](https://tatolab.com/docs/quickstart).

In a Tatolab project:

```bash
uv add tatolab-rtmp tatolab-aac
```

```python
from tatolab.aac import AacEncoder
from tatolab.rtmp import RtmpPublisher
```

`RtmpPublisher` takes the H.264 access units `H264Encoder` publishes and the AAC access units
`AacEncoder` publishes, both on `tracks`, and sends them live to `server_url` under `stream_key`,
the two values TikTok, YouTube or Twitch gives for a live stream. It speaks `rtmp://` and
`rtmps://`, and dials again when the connection drops.

A stream key lets anyone who has it stream to the account. One typed into `stream_key` is saved
in the project; to keep it out, wire `stream_key` from a node that reads it from somewhere else.
No log line or error carries it.
