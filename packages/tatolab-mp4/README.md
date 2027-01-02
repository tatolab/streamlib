# tatolab-mp4

MP4 files of a show for [Tatolab](https://tatolab.com) projects, as an extension wheel: the file is
written in Rust inside, with one ordinary `@node` as the binding.

> **New to Tatolab? Install the Tatolab app first.** This package adds a node to a Tatolab
> project; the Tatolab runtime, which comes with the app, is what runs it. See
> [Install Tatolab](https://tatolab.com/docs/install) and the
> [Quickstart](https://tatolab.com/docs/quickstart).

In a Tatolab project:

```bash
uv add tatolab-mp4
```

```python
from tatolab.mp4 import Mp4TakeWriter
```

`Mp4TakeWriter` takes what an `H264Encoder` or an `H265Encoder` publishes on `encoded_video`. Turn
`write_take` on and it writes a take, turn it off and the take ends; each take is a new file, which
never overwrites one. A take starts at the last keyframe before `write_take` was turned on, holds
pictures and no sound, and shows each picture for as long as its stamps say.

The file is readable while it grows, so a crash or a power cut loses about the last second, and with
a slow disk what still waited for it. Once the take ends it is an ordinary MP4. The disk is written by a thread of its own: one that is full or too
slow shows on the node and never holds the project up.
