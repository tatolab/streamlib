# tatolab-rive

A Rive animation as a video source, built the way a third party builds one: a
standalone maturin wheel that depends on `tatolab-sdk`, `pyo3`,
`tatolab-module-sdk` and the consumer RHI, and on no engine crate.

It runs on Linux, on Windows and on macOS, where its Vulkan draws through MoltenVK.

## Build it

`build.rs` fetches rive-runtime at a pinned revision and builds it with
rive-runtime's own `build/build_rive.sh`, together with the C++ bridge in
`native/`. It needs `git`, `ninja`, `clang`, `make`, `python3`,
`glslangValidator` and `spirv-opt` on `PATH`. On Linux it also needs `nm`,
`objcopy` and libuuid's headers (`uuid-dev`) for premake. On macOS it also
needs Xcode's Metal Toolchain (`xcodebuild -downloadComponent MetalToolchain`),
as rive-runtime's build compiles its Metal shaders on a Mac. On Windows it also
needs Git for Windows, whose `bash` runs that script, `llvm-ar`, `llvm-nm` and
`llvm-objcopy` beside LLVM's `clang`, and Visual Studio's C++ tools with a
Windows SDK, whose `fxc` compiles rive-runtime's Direct3D shaders; in a deeply
nested checkout, set `CARGO_TARGET_DIR` to a short directory, as Windows' path
limit stops the build. Set `TATOLAB_RIVE_RUNTIME_DIRECTORY` to build against a
checkout of your own.

## Run it

`examples/rive-lower-third` is a camera with the lower third composited over it
by `tatolab-compositor`'s `AlphaOverCompositor`, seen in a viewer. With this
machine's runtime running and a camera attached, put a lower third at
`examples/rive-lower-third/lower_third.riv` (or set `rivesource`'s `riv_path`,
relative to the project or absolute), and set `lowerthirdtitleticker`'s
`property_path` and `entrance_trigger_paths` in its graph document to match its
view model and state machine, then:

```bash
cd examples/rive-lower-third
tatolab dev
```

The compositor's `video` is seen in Tato Studio's viewer, and the source's thread logs its frame rate every 600 frames.

## Check it

```bash
cargo fmt --all --check && cargo test --locked --lib && cargo clippy --locked --lib --all-targets -- -D warnings
uv venv --python 3.12 .venv && VIRTUAL_ENV=.venv uv pip install ../../sdk/tatolab-sdk mypy
VIRTUAL_ENV=.venv uvx maturin@1.9.6 develop
.venv/bin/python -m mypy.stubtest tatolab.rive._rive_native && uvx pyright@1.1.411
```

rive-runtime and the C++ projects it builds are under their own licenses; see
`THIRD-PARTY-NOTICES.md`.
