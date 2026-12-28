# Vendored iceoryx2 platform layer — `vendor/iceoryx2-pal-posix`

`iceoryx2-pal-posix` 0.10.0 from crates.io, with fixes to how it emulates POSIX file descriptors
and shared memory on Windows. `[patch.crates-io]` in the workspace manifest and in
`packages/tatolab-moq/Cargo.toml`, a workspace of its own, resolves every `iceoryx2` crate to it.
Linux and macOS build the same source as the published
crate.

## Provenance

The published crate, <https://crates.io/crates/iceoryx2-pal-posix/0.10.0>, without `Cargo.lock`,
`Cargo.toml.orig`, `BUILD.bazel` and `.cargo_vcs_info.json`. `LICENSE-APACHE`, `LICENSE-MIT` and
`NOTICE.md` are the `v0.10.0` tag's of <https://github.com/eclipse-iceoryx/iceoryx2>. Every file
has LF line endings, where the published crate has one with CRLF.

It is licensed `MIT OR Apache-2.0`: **do not add GPL headers to any file under it**.

## Patches carried

All in `src/windows/`:

1. `close` frees the descriptor of a unix datagram socket (`unistd.rs`,
   `win32_handle_translator.rs`). Every notifier opens one, and without this a process runs out of
   descriptors by opening and closing projects. iceoryx2 0.11.0 carries the same fix
   (eclipse-iceoryx/iceoryx2 issue 2177).
2. A process holds 8192 descriptors rather than 1024 (`MAX_SUPPORTED_FD_HANDLES`,
   `win32_handle_translator.rs`). Each piece of shared memory keeps one open, and a project of
   seventeen nodes holds about 660.
3. A process holds 8192 memory mappings rather than 1024 (`MAX_SUPPORTED_FILE_MAPPINGS`,
   `mman.rs`).
4. Reading the table of socket names copes with another process changing it
   (`win32_udp_port_to_uds_name.rs`). The published crate waits forever when an entry changes while
   it is read, holding every other thread that asks for a file's state, and panics when one is
   removed while the names are listed. iceoryx2 0.11.0 still does both.
5. Every process that opens the table of socket names before it is initialized initializes it, and
   only the entries nobody has yet (`win32_udp_port_to_uds_name.rs`). In the published crate the
   process that creates the table does alone, so one that opens it meanwhile reads entries that are
   all zeros, which panics where overflow is checked, and a name it sets is wiped.

## Update recipe

1. Copy the published crate of the version `iceoryx2` resolves to over the directory, leaving out
   the files named above and with LF line endings.
2. Apply the patches that version does not carry.
3. Run `cargo xtask check-vendored-trees` and record the hash it prints in
   `xtask/src/check_vendored_trees.rs`, in the same commit.

From iceoryx2 0.11.0, which carries the first patch and closes the descriptor of shared memory once
it is mapped, the fourth and fifth are still needed and the third may be.
