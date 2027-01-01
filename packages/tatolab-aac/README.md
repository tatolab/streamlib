# tatolab-aac

AAC encode for [Tatolab](https://tatolab.com) projects, as an extension wheel: the codec state in
Rust inside, one ordinary `@node` as the binding.

> **New to Tatolab? Install the Tatolab app first.** This package adds a node to a Tatolab
> project; the Tatolab runtime, which comes with the app, is what runs it. See
> [Install Tatolab](https://tatolab.com/docs/install) and the
> [Quickstart](https://tatolab.com/docs/quickstart).

In a Tatolab project:

```bash
uv add tatolab-aac
```

```python
from tatolab.aac import AacEncoder
```

`AacEncoder` takes Channels blocks on `audio`, which declares a window of 1024 samples at 48 kHz
in `f32` and follows the source's channel count (one to six), and writes one Packets message per
AAC-LC access unit on `encoded_audio`, codec `aac`, bare: no ADTS header. The port's stream facts
carry `mp4a.40.2`, the channel count and the `AudioSpecificConfig`. `bitrate_bps` is its one
setting.
