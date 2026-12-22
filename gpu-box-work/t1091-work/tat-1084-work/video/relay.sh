#!/usr/bin/env bash
# relay.sh PORT : the fixture moq-relay on 127.0.0.1:PORT, configured under the video dir.
V=~/worktrees/t1091-work/tat-1084-work/video
cat > $V/relay.toml <<CONF
drain_timeout = "0s"
[listen]
bind = "127.0.0.1:$1"
[listen.tls]
generate = ["localhost"]
[web.http]
listen = "127.0.0.1:$1"
[connect]
bind = "127.0.0.1:0"
[auth]
public = ["**"]
CONF
exec ~/worktrees/streamlib/tat-1083/target/fixture-relay/bin/moq-relay $V/relay.toml
