<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

The docstrings for `acquire_texture`'s `stays_in_the_node` option said a node in another process is refused the texture. That holds on Linux only: on macOS the option is accepted, and the texture stays over its IOSurface like any other, so another process can still open it. All three docstrings now say the refusal is Linux's and keep the wording on CPU access:

- `sdk/tatolab-sdk/tatolab/sdk/_gpu_protocols.py`
- `sdk/streamlib-python-wheel/src/python_node_context/gpu_context/gpu_context_full_access.rs`
- `sdk/streamlib-python-wheel/src/python_node_context/gpu_context/gpu_context_limited_access.rs`

CodeRabbit raised this on the TAT-1101 pull request.

## How it was tested

Comments only. `cargo fmt --check` passes on the wheel, and the title passes `scripts/check-conventional-pr-title.sh`.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
