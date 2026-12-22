<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

Most of TAT-1101 landed with TAT-1090: every texture a frame program or pass list holds was already allocated device-local, with no export. This finishes the issue for the textures a node acquires itself.

- **The engine:** `acquire_texture` takes a new option, `stays_in_the_node` (off by default, so existing nodes don't change). On Linux, a flat texture acquired with it takes the same private allocation the pass lists use: device-local, no export, no timeline pair, and no surface-share entry. Mip chains, cubes, volumes and depth textures were already private.
- **CPU access:** the node's CPU still reads and writes the texture's pixels. On Linux the CPU doors go through the export staging buffer the engine copies to and from, and that staging resolves the texture in the engine's own cache, not through surface-share.
- **What is refused:** a node in another process given the texture's id is refused at check-out, and the option is refused with a node output pool, since a pool's textures are published.
- **macOS:** the option is accepted but changes nothing. The macOS CPU doors read and write through the texture's IOSurface, so it stays where it is.
- **Scene Render** sets the option on every one-off texture it acquires for itself: the shadow and card-shadow atlases, the lighting tables, stand-ins, uploaded data, card landings and the pick target. The SDK's OCIO table uploads set it too. Only Scene Render's output rings stay shareable.
- **A rename:** `allocate_a_texture_the_engine_holds_for_the_helper` is now `allocate_a_flat_texture_no_other_process_imports`, and the handle field `held_for_the_pass_lists_alone` is now `never_checked_in_with_surface_share`. Both now cover both kinds of texture.

## Effect

I counted image allocations in `virtual-set-1080p` on the RTX 3090, using a temporary log line that was removed after each run:

| | Shareable | Private | Total |
|---|---|---|---|
| Before (f62192569) | 29 | 73 | 102 |
| After (this change) | 12 | 90 | 102 |

- The 12 still shareable are Scene Render's 1080p outputs, which other nodes read.
- About 100 MB moved out of exportable memory, mostly the 4096² shadow atlas (64 MB) and three 16 MB textures.
- Frame timings are unchanged, from one run each: frame period median 16.49 ms against 16.57 ms, GPU time 6.59 ms against 6.57 ms, and no CPU wait on the GPU in either. This change spares the allocations a driver limits; it is not meant to make frames faster.

## How it was tested

- **New engine tests** (`a_texture_that_stays_in_the_node_tests.rs`):
  - A texture with the option has no surface-share entry, no exportable memory and no timeline pair, for both a sampled and a render-target usage.
  - The helper opens its staging through the escalate op, writes pixels in and reads them back intact.
  - The option is refused with a node output pool.
  - The existing "takes no export" test moved into this file, to keep the old one under 1000 lines.
- **A golden wire vector** for the new field.
- **A Scene Render test:** every flat colour texture the node acquires for itself has the option set.
- **The checks:**
  - fmt, both clippy runs, the 8 source gates and the structure lints: all pass.
  - CI profile on lavapipe: 5206 passed, 5 skipped.
  - Sync validation on lavapipe: 3590 passed, 4 skipped. Validation-error profile: 2 passed.
  - Sweep on the RTX 3090 with sync validation: 3590 passed, 4 skipped.
  - The 11 GPU runtime test files, including Scene Render's stepped pictures, OCIO and colour grade: all pass.
  - Python suites: Scene 378 passed, 27 skipped; wheel 375 passed, 1 skipped; core nodes 334 passed, 3 skipped. Scene's cargo tests, clippy and stubtest pass.
  - The skips are the same ones as on main.

Files:
- [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1101/pr/test-evidence.txt)
- [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1101/pr/sweeps-summary.txt)

## Notes for the owner

- **macOS is untested:** this box has no Mac. The macOS change is only the new parameter carried through, and the behaviour there is unchanged.
- **An engine-side node** given a private texture's id still finds it in the engine's texture cache, as before. Only nodes in other processes are refused.
- **When a list's answer comes:** a pass list that writes a private texture now gets its answer at submit, where on a device without an exportable timeline it used to wait. That is the same as TAT-1090's intermediates, and it relies on draws and staging copies sharing the one queue they use today.
- **Review:** `streamlib-review-pr` checked the behaviour against the code and found it holds. Its one blocker, a test file over 1000 lines, is fixed, and its two smaller points (a docstring's wording, and testing through the escalate op) are taken.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
